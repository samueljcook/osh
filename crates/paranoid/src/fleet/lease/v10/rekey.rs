//! Atomic rekeying of v10-prefixed `PgMutex`, `PgCron`, and `PgOnce` lease records into their
//! `NativeFresh` lease keys during `Imported -> NativeFresh` finalization.

use std::collections::BTreeSet;
use std::num::NonZeroU32;

use crate::db::{DatabaseError, WriteTx};
use crate::fleet::lease::{CoordinationKeyError, LEASE_KEY_SEPARATOR, LeaseKey};
use crate::fleet::once::engine::native_fresh_once_lease_key;
use crate::fleet::{
	FLEET_CRON_KEY_PART, FLEET_MUTEX_KEY_PART, FLEET_ONCE_KEY_PART, FLEET_ONCE_MUTEX_KEY_PART,
	KeyError, OnceKey, RootKey,
};
use crate::installation::creation::PgNativeStorageBindings;
use crate::installation::v10::PgV10SourceDescriptor;
use crate::records::postgres::StateStorageError;
use crate::records::postgres::scan::RecordPageError;
use crate::records::{
	EncodedRecord, NamespacePageRequest, PointRecordLock, RecordIdentity, RecordKey, StoredRecord,
};

const REKEY_PAGE_LIMIT: NonZeroU32 = NonZeroU32::new(500).expect("positive page limit");

#[derive(Debug, thiserror::Error)]
pub(crate) enum V10LeaseRekeyKeyError {
	#[error("v10 {kind} lease key cannot be represented as a native-fresh lease key")]
	TargetKeyInvalid {
		kind: &'static str,
		#[source]
		source: CoordinationKeyError,
	},
	#[error("v10 once lease key is not a valid OnceKey")]
	InvalidOnceKey(#[source] KeyError),
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum V10LeaseRekeyError {
	#[error("reading native lease records for v10 finalization rekeying failed")]
	Page(#[from] RecordPageError),
	#[error("updating native lease records during v10 finalization rekeying failed")]
	Storage(#[from] StateStorageError),
	#[error("v10 lease key cannot be rekeyed into a native-fresh lease key")]
	Key(#[from] V10LeaseRekeyKeyError),
	#[error("multiple v10 lease records map to the same native-fresh lease key")]
	DuplicateTargetKey,
	#[error("native-fresh destination lease key already exists in native lease storage")]
	DestinationKeyAlreadyExists,
}

impl V10LeaseRekeyError {
	pub(crate) fn database_error(&self) -> Option<&DatabaseError> {
		match self {
			Self::Page(RecordPageError::Database(error)) => Some(error),
			Self::Page(RecordPageError::Record(error)) => error.database_error(),
			Self::Storage(error) => error.database_error(),
			Self::Page(
				RecordPageError::Bounds(_)
				| RecordPageError::InvalidObservationShape
				| RecordPageError::InconsistentClock
				| RecordPageError::InvalidVerificationRange
				| RecordPageError::UpperBoundViolation,
			)
			| Self::Key(_)
			| Self::DuplicateTargetKey
			| Self::DestinationKeyAlreadyExists => None,
		}
	}

	pub(crate) fn involves_database_failure(&self) -> bool {
		self.database_error().is_some()
	}

	pub(crate) fn commit_outcome_is_unknown(&self) -> bool {
		self.database_error()
			.is_some_and(DatabaseError::commit_outcome_is_unknown)
	}
}

/// Computes the `NativeFresh` destination lease key for one persisted native lease record key, or
/// returns `Ok(None)` when the record does not belong to `PgMutex`, `PgCron`, or `PgOnce` under
/// `fleet_root`.
pub(crate) fn plan_v10_lease_rekey_key(
	fleet_root: &RootKey,
	native: &PgNativeStorageBindings,
	raw_key: &[u8],
) -> Result<Option<LeaseKey>, V10LeaseRekeyKeyError> {
	let Ok(text) = std::str::from_utf8(raw_key) else {
		return Ok(None);
	};
	let Some(without_trailing) = text.strip_suffix(LEASE_KEY_SEPARATOR) else {
		return Ok(None);
	};
	let mut parts = without_trailing.split(LEASE_KEY_SEPARATOR);
	let Some(root) = parts.next() else {
		return Ok(None);
	};
	if root != fleet_root.as_str() {
		return Ok(None);
	}
	match (parts.next(), parts.next(), parts.next(), parts.next()) {
		(Some(kind), Some(key), None, None) if kind == FLEET_MUTEX_KEY_PART => {
			let target = LeaseKey::from_parts([
				crate::contract::constants::NATIVE_MUTEX_LEASE_KEY_PREFIX,
				key,
			])
			.map_err(|source| V10LeaseRekeyKeyError::TargetKeyInvalid {
				kind: "mutex",
				source,
			})?;
			Ok(Some(target))
		}
		(Some(kind), Some(key), None, None) if kind == FLEET_CRON_KEY_PART => {
			let target = LeaseKey::from_parts([
				crate::contract::constants::NATIVE_CRON_LEASE_KEY_PREFIX,
				key,
			])
			.map_err(|source| V10LeaseRekeyKeyError::TargetKeyInvalid {
				kind: "cron",
				source,
			})?;
			Ok(Some(target))
		}
		(Some(once_part), Some(mutex_part), Some(key), None)
			if once_part == FLEET_ONCE_KEY_PART && mutex_part == FLEET_ONCE_MUTEX_KEY_PART =>
		{
			let once_key = OnceKey::new(key).map_err(V10LeaseRekeyKeyError::InvalidOnceKey)?;
			let target = native_fresh_once_lease_key(native, &once_key).map_err(|source| {
				V10LeaseRekeyKeyError::TargetKeyInvalid {
					kind: "once",
					source,
				}
			})?;
			Ok(Some(target))
		}
		_ => Ok(None),
	}
}

struct PlannedLeaseRekey {
	source_identity: RecordIdentity,
	target_identity: RecordIdentity,
	record: StoredRecord,
}

/// Validates and atomically rekeys every v10-prefixed `PgMutex`, `PgCron`, and `PgOnce` lease
/// record in native lease storage into its `NativeFresh` key inside the exclusive finalization
/// transaction, preserving `last_fencing_token`, any live claim, and all record metadata.
pub(crate) async fn rekey_v10_leases_in_transaction(
	tx: &mut WriteTx<'_>,
	native: &PgNativeStorageBindings,
	source: &PgV10SourceDescriptor,
	conflict_attempts: NonZeroU32,
) -> Result<(), V10LeaseRekeyError> {
	let lease_binding = native.leases();
	let storage = lease_binding.storage();
	let namespace = lease_binding.namespace();
	let fleet_root = source.fleet_root();

	let mut planned = Vec::new();
	let mut target_keys = BTreeSet::new();
	let mut after_key = None;
	loop {
		let request = NamespacePageRequest::new(namespace.clone(), after_key, REKEY_PAGE_LIMIT);
		let page = storage.read_page(tx, &request).await?;
		let entries = page.entries();
		let Some(last) = entries.last() else {
			break;
		};
		let next_cursor = last.identity().key().clone();
		for entry in entries {
			let Some(target_lease_key) =
				plan_v10_lease_rekey_key(fleet_root, native, entry.identity().key().as_bytes())?
			else {
				continue;
			};
			let target_record_key = RecordKey::new(target_lease_key.as_str().as_bytes().to_vec());
			if !target_keys.insert(target_record_key.clone()) {
				return Err(V10LeaseRekeyError::DuplicateTargetKey);
			}
			planned.push(PlannedLeaseRekey {
				source_identity: entry.identity().clone(),
				target_identity: RecordIdentity::new(namespace.clone(), target_record_key),
				record: entry.record().clone(),
			});
		}
		if entries.len() < usize::try_from(REKEY_PAGE_LIMIT.get()).unwrap_or(usize::MAX) {
			break;
		}
		after_key = Some(next_cursor);
	}

	// Validate destination key absence before writing any rekeyed record.
	for item in &planned {
		let existing = storage.read(tx, &item.target_identity).await?;
		if existing.record().is_some() {
			return Err(V10LeaseRekeyError::DestinationKeyAlreadyExists);
		}
	}

	for item in planned {
		let target_lock = storage
			.lock(tx, &item.target_identity, conflict_attempts)
			.await?;
		if target_lock.snapshot().record().is_some() {
			target_lock.keep().await?;
			return Err(V10LeaseRekeyError::DestinationKeyAlreadyExists);
		}
		target_lock
			.write(EncodedRecord::from_stored(item.record))
			.await?;

		let source_lock = storage
			.lock(tx, &item.source_identity, conflict_attempts)
			.await?;
		source_lock.delete_value().await?;
	}

	Ok(())
}
