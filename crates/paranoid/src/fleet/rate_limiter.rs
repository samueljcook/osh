//! Expiring per-key token buckets with a persistent configuration per group.

use crate::db::WriteDatabase;
use crate::fleet::RateLimit;
use crate::kv::{AtomicMutation, PgRawFields, RecordKey, Ttl};
use crate::runtime::PgRuntime;
use crate::scope::ScopeIdentity;
use primitives_rs::crypto::algorithms::blake3;
use primitives_rs::rate_limit::token_bucket;
use std::{
	num::{NonZeroU32, NonZeroU64},
	sync::Arc,
	time::Duration,
};

const KEY_PREFIX: &[u8] = b"prl\x02";
const KEY_KIND_CONFIG: u8 = 0x00;
const KEY_KIND_BUCKET: u8 = 0x01;
const KEY_HASH_CONTEXT: &str = "paranoid/keyed-rate-limit/v1";
const RECORD_FORMAT: u8 = 1;
const GROUP_RECORD_LEN: usize = 33;
const BUCKET_RECORD_LEN: usize = 57;

/// A group of independently keyed buckets that all use the same persistent rate configuration.
pub struct PgRateLimiterFields {
	/// The runtime that owns the declared Raw scope.
	pub runtime: Arc<PgRuntime>,
	/// A Raw scope reserved for rate-limit records, with reader and writer roles.
	pub scope: ScopeIdentity,
	/// The stable group name, from one through 128 bytes. Different groups have independent budgets.
	pub group: String,
	/// The configuration generation. A higher generation atomically replaces the stored rate.
	/// Handles from an older generation reject further charges. Equal generations require equal rates.
	pub generation: NonZeroU64,
	/// The capacity and refill rate that every instance must use for this group.
	pub rate: RateLimit,
}

/// An atomic token charge for one key.
pub struct PgRateLimitInput<'a> {
	/// The identity to limit. The maximum length is 2,048 bytes; an empty identity is allowed.
	pub key: &'a [u8],
	/// The number of tokens to consume, which must not exceed the configured capacity.
	pub cost: NonZeroU32,
}

/// A rate-limit result, calculated using the database clock while the bucket is locked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PgRateLimitResult {
	/// The bucket consumed the requested credit.
	Allowed,
	/// The bucket lacks credit. The wait assumes no other consumption or database-clock adjustment.
	RetryAfter(Duration),
}

/// Independent rate budgets with bounded idle retention.
///
/// One permanent record retains each group's configuration. Individual bucket records expire
/// once their credit would be full, so forgotten keys do not require permanent storage.
/// Callers must run bounded expired-record cleanup on the reserved Raw scope. Configuration
/// records do not expire. Opening a higher configuration generation replaces the shared rate.
/// Each charge checks that generation. Existing buckets retain available whole tokens up to
/// the new capacity; conversion discards less than one fractional token and starts refill at
/// the new rate. Already-issued allowances are not revoked by a configuration change.
///
/// Operations on a pool commit their charge before returning. Operations in a caller's
/// transaction commit with that transaction; callers must commit before acting on an allowance.
/// A failed or cancelled application operation does not refund committed credit. The limiter
/// stores no concurrency slots, circuit state, or task ownership.
#[derive(Clone)]
pub struct PgRateLimiter {
	runtime: Arc<PgRuntime>,
	scope: ScopeIdentity,
	config_key: RecordKey,
	bucket_key_prefix: Vec<u8>,
	config: token_bucket::Config,
	generation: NonZeroU64,
}

/// Invalid rate-limit input, incompatible stored data, or a failed storage operation.
#[derive(Debug, thiserror::Error)]
pub enum PgRateLimiterError {
	/// A transaction could not begin or settle.
	#[error("keyed rate-limit transaction failed")]
	Database(#[source] crate::db::DatabaseError),
	/// The installation cannot admit this operation.
	#[error("keyed rate-limit protocol admission failed")]
	Protocol(#[source] crate::db::ProtocolError),
	/// The operation failed and its transaction also failed to roll back.
	#[error("keyed rate-limit operation and rollback failed")]
	RollbackFailed {
		/// The original operation failure.
		#[source]
		operation_error: Box<Self>,
		/// The subsequent rollback failure.
		rollback_error: crate::db::DatabaseError,
	},
	/// The group, rate, key, or cost is outside the supported range.
	#[error("invalid keyed rate-limit configuration or input")]
	InvalidInput,
	/// A group already has a different persistent configuration.
	#[error("keyed rate-limit group configuration does not match")]
	ConfigMismatch,
	/// Stored data is malformed or uses an unsupported representation.
	#[error("invalid or unsupported keyed rate-limit record")]
	InvalidRecord,
	/// A database operation failed. No allowance is returned after uncertain completion.
	#[error("keyed rate-limit storage operation failed")]
	Storage(#[source] Box<dyn std::error::Error + Send + Sync>),
}

crate::db::impl_transaction_failure!(PgRateLimiterError, Self::Storage(_));

impl PgRateLimiterError {
	/// The database error, when a database statement or the transaction's own control failed.
	pub fn database_error(&self) -> Option<&crate::db::DatabaseError> {
		match self {
			Self::Database(error) => Some(error),
			Self::RollbackFailed {
				operation_error,
				rollback_error,
			} => operation_error.database_error().or(Some(rollback_error)),
			Self::Storage(error) => {
				if let Some(point_error) =
					error.downcast_ref::<crate::kv::raw::engine::store::NativeRawKvError<Self>>()
				{
					return crate::kv::raw::handle::error::point_database_error(point_error);
				}
				if let Some(raw_error) = error.downcast_ref::<crate::kv::PgRawError<Self>>() {
					return raw_error.database_error();
				}
				let mut current: Option<&(dyn std::error::Error + 'static)> = Some(error.as_ref());
				while let Some(source) = current {
					if let Some(db_error) = source.downcast_ref::<crate::db::DatabaseError>() {
						return Some(db_error);
					}
					current = source.source();
				}
				None
			}
			Self::Protocol(_) | Self::InvalidInput | Self::ConfigMismatch | Self::InvalidRecord => {
				None
			}
		}
	}

	/// Whether a transaction's own `COMMIT` failed, which means that the rate-limit change
	/// may or may not have been stored.
	pub fn commit_outcome_is_unknown(&self) -> bool {
		self.database_error()
			.is_some_and(crate::db::DatabaseError::commit_outcome_is_unknown)
	}
}

#[derive(Debug, Eq, PartialEq)]
struct GroupRecord {
	generation: NonZeroU64,
	rate: RateRecord,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct RateRecord {
	capacity: u32,
	refill_tokens: u32,
	period_nanos: u128,
}

#[derive(Debug, Eq, PartialEq)]
struct BucketRecord {
	generation: NonZeroU64,
	rate: RateRecord,
	credit_units: u128,
	last_time_micros: u64,
}

enum RateLimitDecision {
	Awaiting,
	Prepared(PgRateLimitResult),
}

enum PreparedBucket {
	Unchanged(token_bucket::TokenBucket),
	Converted(token_bucket::TokenBucket),
}

impl PreparedBucket {
	fn bucket_mut(&mut self) -> &mut token_bucket::TokenBucket {
		match self {
			Self::Unchanged(bucket) | Self::Converted(bucket) => bucket,
		}
	}
}

impl PgRateLimiter {
	/// Opens a group and atomically creates or checks its persistent configuration.
	/// With a pool, the configuration commits before this method returns a handle.
	/// With a caller's transaction, that transaction must commit before the handle is used elsewhere.
	pub async fn open(
		database: impl WriteDatabase,
		fields: PgRateLimiterFields,
	) -> Result<Self, PgRateLimiterError> {
		if fields.group.is_empty() || fields.group.len() > 128 {
			return Err(PgRateLimiterError::InvalidInput);
		}
		let config = token_bucket::Config {
			capacity: NonZeroU32::new(fields.rate.capacity)
				.ok_or(PgRateLimiterError::InvalidInput)?,
			refill_tokens: NonZeroU32::new(fields.rate.tokens_per_interval)
				.ok_or(PgRateLimiterError::InvalidInput)?,
			refill_period: fields.rate.interval,
		};
		let mut bucket = token_bucket::TokenBucket::new(config, Duration::ZERO)
			.map_err(|_| PgRateLimiterError::InvalidInput)?;
		let drained = bucket.try_take(token_bucket::TakeInput {
			tokens: config.capacity,
			now: Duration::ZERO,
		});
		assert!(
			matches!(drained, token_bucket::Admission::Allowed),
			"draining a newly constructed token bucket by its capacity must succeed"
		);
		// TTL arithmetic uses signed microseconds. Reject rates that cannot retain a drained bucket.
		Ttl::expires_after(bucket.time_until_full().max(Duration::from_secs(1)))
			.map_err(|_| PgRateLimiterError::InvalidInput)?;
		let (config_key, bucket_key_prefix) = build_group_key_parts(&fields.group)?;
		let expected = GroupRecord {
			generation: fields.generation,
			rate: RateRecord::from_config(config),
		};
		let raw = fields
			.runtime
			.raw(PgRawFields {
				scope: fields.scope.clone(),
			})
			.map_err(storage_error)?;
		raw.mutate(database, &config_key, |current| {
			if let Some(bytes) = current.live_value() {
				let actual = GroupRecord::decode(bytes)?;
				if actual.generation > expected.generation
					|| actual.generation == expected.generation && actual.rate != expected.rate
				{
					return Err(PgRateLimiterError::ConfigMismatch);
				}
				if actual == expected {
					return Ok(AtomicMutation::KeepExisting);
				}
			}
			Ok(AtomicMutation::SetBytes {
				value: expected.encode().to_vec(),
				ttl: Ttl::NO_EXPIRATION,
			})
		})
		.await
		.map_err(mutation_error)?;
		Ok(Self {
			runtime: fields.runtime,
			scope: fields.scope,
			config_key,
			bucket_key_prefix,
			config,
			generation: fields.generation,
		})
	}

	/// Charges one key under a row lock. Rejected charges rewrite a bucket only when its
	/// configuration generation needs conversion. A stale handle rejects new charges.
	/// A backwards database-clock adjustment neither creates credit nor shortens its retention.
	pub async fn try_acquire(
		&self,
		database: impl WriteDatabase,
		input: PgRateLimitInput<'_>,
	) -> Result<PgRateLimitResult, PgRateLimiterError> {
		if input.key.len() > 2048 || input.cost > self.config.capacity {
			return Err(PgRateLimiterError::InvalidInput);
		}
		let key = build_bucket_key(&self.bucket_key_prefix, input.key);
		let raw = self
			.runtime
			.raw_scope(PgRawFields {
				scope: self.scope.clone(),
			})
			.map_err(storage_error)?;
		database
			.run_write(
				"db.rate_limit.acquire",
				PgRateLimiterError::Database,
				|_, operation_error, rollback_error| PgRateLimiterError::RollbackFailed {
					operation_error: Box::new(operation_error),
					rollback_error,
				},
				async |tx| {
					let mut decision = RateLimitDecision::Awaiting;
					raw.mutate_after_read(
						tx,
						&self.config_key,
						&key,
						|bytes| {
							let bytes = bytes.ok_or(PgRateLimiterError::InvalidRecord)?;
							let group = GroupRecord::decode(bytes)?;
							if group.generation != self.generation
								|| group.rate != RateRecord::from_config(self.config)
							{
								return Err(PgRateLimiterError::ConfigMismatch);
							}
							Ok(group)
						},
						|current, group| {
							// Bias the signed PostgreSQL timestamp into an unsigned monotonic coordinate.
							let now = Duration::from_micros(
								(i128::from(current.observed_at().as_i64()) - i128::from(i64::MIN))
									as u64,
							);
							let mut prepared = if let Some(bytes) = current.live_value() {
								let record = BucketRecord::decode(bytes)?;
								if record.generation > self.generation {
									return Err(PgRateLimiterError::ConfigMismatch);
								}
								if record.generation == self.generation && record.rate != group.rate
								{
									return Err(PgRateLimiterError::InvalidRecord);
								}
								let mut bucket = token_bucket::TokenBucket::from_snapshot(
									record.rate.config()?,
									token_bucket::Snapshot {
										credit_units: record.credit_units,
										last_time: Duration::from_micros(record.last_time_micros),
									},
								)
								.map_err(|_| PgRateLimiterError::InvalidRecord)?;
								if record.generation < self.generation && record.rate != group.rate
								{
									bucket.refill(now);
									let snapshot = bucket.snapshot();
									let available = (snapshot.credit_units
										/ record.rate.period_nanos)
										.min(u128::from(self.config.capacity.get()));
									bucket = token_bucket::TokenBucket::from_snapshot(
										self.config,
										token_bucket::Snapshot {
											credit_units: available
												* self.config.refill_period.as_nanos(),
											last_time: snapshot.last_time,
										},
									)
									.map_err(|_| PgRateLimiterError::InvalidRecord)?;
								}
								if record.generation < self.generation {
									PreparedBucket::Converted(bucket)
								} else {
									PreparedBucket::Unchanged(bucket)
								}
							} else {
								PreparedBucket::Unchanged(
									token_bucket::TokenBucket::new(self.config, now)
										.map_err(|_| PgRateLimiterError::InvalidInput)?,
								)
							};
							let bucket = prepared.bucket_mut();
							let result = bucket.try_take(token_bucket::TakeInput {
								tokens: input.cost,
								now,
							});
							let snapshot = bucket.snapshot();
							let clock_delay = snapshot.last_time.saturating_sub(now);
							let outcome = match result {
								token_bucket::Admission::Allowed => PgRateLimitResult::Allowed,
								token_bucket::Admission::RetryAfter(delay) => {
									PgRateLimitResult::RetryAfter(
										clock_delay
											.checked_add(delay)
											.ok_or(PgRateLimiterError::InvalidRecord)?,
									)
								}
								token_bucket::Admission::ExceedsCapacity => {
									return Err(PgRateLimiterError::InvalidInput);
								}
							};
							let mutation = match prepared {
								PreparedBucket::Unchanged(_)
									if result != token_bucket::Admission::Allowed =>
								{
									AtomicMutation::KeepExisting
								}
								PreparedBucket::Unchanged(bucket)
								| PreparedBucket::Converted(bucket) => {
									let ttl = clock_delay
										.checked_add(bucket.time_until_full())
										.ok_or(PgRateLimiterError::InvalidRecord)?;
									let ttl = Ttl::expires_after(ttl.max(Duration::from_secs(1)))
										.map_err(|_| PgRateLimiterError::InvalidRecord)?;
									let record = BucketRecord {
										generation: self.generation,
										rate: group.rate.clone(),
										credit_units: snapshot.credit_units,
										last_time_micros: snapshot
											.last_time
											.as_micros()
											.try_into()
											.map_err(|_| PgRateLimiterError::InvalidRecord)?,
									};
									AtomicMutation::SetBytes {
										value: record.encode().to_vec(),
										ttl,
									}
								}
							};
							decision = RateLimitDecision::Prepared(outcome);
							Ok(mutation)
						},
					)
					.await
					.map_err(native_mutation_error)?;
					match decision {
						RateLimitDecision::Prepared(outcome) => Ok(outcome),
						RateLimitDecision::Awaiting => {
							unreachable!("successful atomic mutation evaluated its callback")
						}
					}
				},
			)
			.await
	}
}

impl RateRecord {
	fn from_config(config: token_bucket::Config) -> Self {
		Self {
			capacity: config.capacity.get(),
			refill_tokens: config.refill_tokens.get(),
			period_nanos: config.refill_period.as_nanos(),
		}
	}
	fn config(&self) -> Result<token_bucket::Config, PgRateLimiterError> {
		if self.period_nanos == 0 {
			return Err(PgRateLimiterError::InvalidRecord);
		}
		let refill_period = primitives_rs::time::duration_from_nanos_u128(self.period_nanos)
			.map_err(|_| PgRateLimiterError::InvalidRecord)?;
		let config = token_bucket::Config {
			capacity: NonZeroU32::new(self.capacity).ok_or(PgRateLimiterError::InvalidRecord)?,
			refill_tokens: NonZeroU32::new(self.refill_tokens)
				.ok_or(PgRateLimiterError::InvalidRecord)?,
			refill_period,
		};
		token_bucket::TokenBucket::new(config, Duration::ZERO)
			.map_err(|_| PgRateLimiterError::InvalidRecord)?;
		Ok(config)
	}
}

impl GroupRecord {
	fn encode(&self) -> [u8; GROUP_RECORD_LEN] {
		let mut out = [0u8; GROUP_RECORD_LEN];
		out[0] = RECORD_FORMAT;
		out[1..9].copy_from_slice(&self.generation.get().to_be_bytes());
		out[9..13].copy_from_slice(&self.rate.capacity.to_be_bytes());
		out[13..17].copy_from_slice(&self.rate.refill_tokens.to_be_bytes());
		out[17..33].copy_from_slice(&self.rate.period_nanos.to_be_bytes());
		out
	}

	fn decode(bytes: &[u8]) -> Result<Self, PgRateLimiterError> {
		let raw: &[u8; GROUP_RECORD_LEN] = bytes
			.try_into()
			.map_err(|_| PgRateLimiterError::InvalidRecord)?;
		if raw[0] != RECORD_FORMAT {
			return Err(PgRateLimiterError::InvalidRecord);
		}
		let generation = NonZeroU64::new(u64::from_be_bytes(
			raw[1..9].try_into().expect("slice matches u64 length"),
		))
		.ok_or(PgRateLimiterError::InvalidRecord)?;
		let capacity = u32::from_be_bytes(raw[9..13].try_into().expect("slice matches u32 length"));
		let refill_tokens =
			u32::from_be_bytes(raw[13..17].try_into().expect("slice matches u32 length"));
		let period_nanos =
			u128::from_be_bytes(raw[17..33].try_into().expect("slice matches u128 length"));
		Ok(Self {
			generation,
			rate: RateRecord {
				capacity,
				refill_tokens,
				period_nanos,
			},
		})
	}
}

impl BucketRecord {
	fn encode(&self) -> [u8; BUCKET_RECORD_LEN] {
		let mut out = [0u8; BUCKET_RECORD_LEN];
		let header = GroupRecord {
			generation: self.generation,
			rate: self.rate.clone(),
		};
		out[..GROUP_RECORD_LEN].copy_from_slice(&header.encode());
		out[33..49].copy_from_slice(&self.credit_units.to_be_bytes());
		out[49..57].copy_from_slice(&self.last_time_micros.to_be_bytes());
		out
	}

	fn decode(bytes: &[u8]) -> Result<Self, PgRateLimiterError> {
		let raw: &[u8; BUCKET_RECORD_LEN] = bytes
			.try_into()
			.map_err(|_| PgRateLimiterError::InvalidRecord)?;
		let header = GroupRecord::decode(&raw[..GROUP_RECORD_LEN])?;
		let credit_units =
			u128::from_be_bytes(raw[33..49].try_into().expect("slice matches u128 length"));
		let last_time_micros =
			u64::from_be_bytes(raw[49..57].try_into().expect("slice matches u64 length"));
		Ok(Self {
			generation: header.generation,
			rate: header.rate,
			credit_units,
			last_time_micros,
		})
	}
}

fn build_group_key_parts(group: &str) -> Result<(RecordKey, Vec<u8>), PgRateLimiterError> {
	let group_bytes = group.as_bytes();
	let group_len =
		u8::try_from(group_bytes.len()).map_err(|_| PgRateLimiterError::InvalidInput)?;
	let base_len = KEY_PREFIX.len() + 1 + group_bytes.len() + 1;
	let mut config_bytes = Vec::with_capacity(base_len);
	config_bytes.extend_from_slice(KEY_PREFIX);
	config_bytes.push(group_len);
	config_bytes.extend_from_slice(group_bytes);
	config_bytes.push(KEY_KIND_CONFIG);

	let mut bucket_prefix = config_bytes.clone();
	*bucket_prefix
		.last_mut()
		.expect("bucket prefix includes kind byte") = KEY_KIND_BUCKET;

	Ok((RecordKey::new(config_bytes), bucket_prefix))
}

fn build_bucket_key(bucket_key_prefix: &[u8], key: &[u8]) -> RecordKey {
	let mut hasher = blake3::Hasher::new_derive_key(KEY_HASH_CONTEXT);
	hasher.update(key);
	let digest = hasher.finalize();
	let mut key_bytes = Vec::with_capacity(bucket_key_prefix.len() + digest.as_bytes().len());
	key_bytes.extend_from_slice(bucket_key_prefix);
	key_bytes.extend_from_slice(digest.as_bytes());
	RecordKey::new(key_bytes)
}

fn storage_error(error: impl std::error::Error + Send + Sync + 'static) -> PgRateLimiterError {
	PgRateLimiterError::Storage(Box::new(error))
}

fn mutation_error(error: crate::kv::PgRawError<PgRateLimiterError>) -> PgRateLimiterError {
	match error.into_point_error() {
		Ok(point_error) => native_mutation_error(point_error),
		Err(other) => storage_error(other),
	}
}

fn native_mutation_error(
	error: crate::kv::raw::engine::store::NativeRawKvError<PgRateLimiterError>,
) -> PgRateLimiterError {
	match error {
		crate::kv::raw::engine::store::NativeRawKvError::Database(error) => {
			PgRateLimiterError::Database(error)
		}
		crate::kv::raw::engine::store::NativeRawKvError::Protocol(error) => {
			PgRateLimiterError::Protocol(error)
		}
		crate::kv::raw::engine::store::NativeRawKvError::RollbackFailed {
			operation_error,
			rollback_error,
		} => PgRateLimiterError::RollbackFailed {
			operation_error: Box::new(native_mutation_error(*operation_error)),
			rollback_error,
		},
		crate::kv::raw::engine::store::NativeRawKvError::Mutation(
			crate::kv::raw::state::RecordMutationError::Callback(error),
		) => error,
		error => storage_error(error),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn binary_keys_are_compact_and_injective() {
		let (config_a, prefix_a) = build_group_key_parts("login:auth").unwrap();
		let (config_b, prefix_b) = build_group_key_parts("login").unwrap();
		assert_eq!(config_a.as_bytes().len(), 4 + 1 + 10 + 1);
		let bucket_a = build_bucket_key(&prefix_a, b"user-1");
		assert_eq!(bucket_a.as_bytes().len(), 4 + 1 + 10 + 1 + 32);
		assert_ne!(config_a, bucket_a);
		assert_ne!(config_a, config_b);
		assert_ne!(
			build_bucket_key(&prefix_a, b"user-1"),
			build_bucket_key(&prefix_a, b"user-2")
		);
		assert_ne!(
			build_bucket_key(&prefix_a, b"user-1"),
			build_bucket_key(&prefix_b, b"user-1")
		);
	}

	#[test]
	fn binary_records_round_trip_and_reject_corruption() {
		let group = GroupRecord {
			generation: NonZeroU64::new(7).unwrap(),
			rate: RateRecord {
				capacity: 25,
				refill_tokens: 5,
				period_nanos: 60_000_000_000,
			},
		};
		let group_bytes = group.encode();
		assert_eq!(group_bytes.len(), GROUP_RECORD_LEN);
		assert_eq!(GroupRecord::decode(&group_bytes).unwrap(), group);

		let mut wrong_format = group_bytes;
		wrong_format[0] = 2;
		assert!(matches!(
			GroupRecord::decode(&wrong_format),
			Err(PgRateLimiterError::InvalidRecord)
		));

		let mut zero_generation = group_bytes;
		zero_generation[1..9].fill(0);
		assert!(matches!(
			GroupRecord::decode(&zero_generation),
			Err(PgRateLimiterError::InvalidRecord)
		));

		let mut extended = group_bytes.to_vec();
		extended.push(0);
		assert!(matches!(
			GroupRecord::decode(&extended),
			Err(PgRateLimiterError::InvalidRecord)
		));

		let bucket = BucketRecord {
			generation: group.generation,
			rate: group.rate,
			credit_units: 123_456_789,
			last_time_micros: 987_654_321,
		};
		let bucket_bytes = bucket.encode();
		assert_eq!(bucket_bytes.len(), BUCKET_RECORD_LEN);
		assert_eq!(BucketRecord::decode(&bucket_bytes).unwrap(), bucket);
		assert!(matches!(
			BucketRecord::decode(&bucket_bytes[..BUCKET_RECORD_LEN - 1]),
			Err(PgRateLimiterError::InvalidRecord)
		));
	}

	#[test]
	fn native_mutation_error_preserves_database_protocol_and_rollback_errors() {
		use crate::db::DatabaseError;
		use crate::kv::raw::engine::store::{NativeRawKvError, RawKvStorageError};
		use crate::records::postgres::StateStorageError;

		let commit_error = DatabaseError::transaction_for_tests();
		let mapped = native_mutation_error(NativeRawKvError::Database(commit_error));
		assert!(matches!(mapped, PgRateLimiterError::Database(_)));
		assert!(mapped.database_error().is_some());
		assert!(mapped.commit_outcome_is_unknown());

		let stmt_error = DatabaseError::query_for_tests(None);
		let storage_mapped = native_mutation_error(NativeRawKvError::Storage(
			RawKvStorageError::Native(StateStorageError::Database(stmt_error)),
		));
		assert!(storage_mapped.database_error().is_some());
		assert!(!storage_mapped.commit_outcome_is_unknown());

		let rollback_error = DatabaseError::query_for_tests(None);
		let rb_mapped = native_mutation_error(NativeRawKvError::RollbackFailed {
			operation_error: Box::new(NativeRawKvError::Mutation(
				crate::kv::raw::state::RecordMutationError::Callback(
					PgRateLimiterError::ConfigMismatch,
				),
			)),
			rollback_error,
		});
		assert!(matches!(
			rb_mapped,
			PgRateLimiterError::RollbackFailed {
				ref operation_error,
				..
			} if matches!(**operation_error, PgRateLimiterError::ConfigMismatch)
		));
		assert!(rb_mapped.database_error().is_some());
	}
}
