//! Exact retained Once placement and admitted native completion observation.

use std::{fmt, sync::Arc};

use crate::db::{Database, run_transaction_read};
use crate::records::RecordIdentity;
use crate::records::postgres::PgPointStorage;
use crate::runtime::admission::bindings::PgInstallationAdmissionBinding;
use crate::runtime::admission::{NativeOperationError, PgNativeAdmission};
use primitives_rs::bytes::append_length_prefixed;
use primitives_rs::encoding::binary_to_text::ByteEncoding;

use super::state::{NativeOnceCompletion, OnceCompletionComponent};
use crate::fleet::OnceKey;
use crate::fleet::lease::{CoordinationKeyError, LeaseKey, NativeLeaseBindings, PgNativeLease};
use crate::fleet::scalar::{FleetScalarCode, NativeFleetScalarResource};

pub(crate) mod error;
pub(crate) mod managed;
use error::{NativeOnceCause, NativeOnceConstructionCause};
pub(crate) use error::{NativeOnceConstructionError, NativeOnceError};

pub(crate) struct NativeOnceFields {
	pub(crate) key: OnceKey,
	pub(crate) code: Arc<FleetScalarCode>,
	pub(crate) leases: Arc<NativeLeaseBindings>,
	pub(crate) admission: Arc<PgNativeAdmission>,
}

/// Retains actual code and immutable placement without owning a runtime or private claim.
pub(crate) struct PgNativeOnce {
	key: OnceKey,
	code: Arc<FleetScalarCode>,
	storage: PgPointStorage,
	identity: RecordIdentity,
	lease: PgNativeLease,
	admission: Arc<PgNativeAdmission>,
}

impl PgNativeOnce {
	pub(crate) fn new(fields: NativeOnceFields) -> Result<Self, NativeOnceConstructionError> {
		let reject = |error| NativeOnceConstructionError::new(error);
		if !Arc::ptr_eq(&fields.admission, &fields.leases.admission) {
			return Err(reject(NativeOnceConstructionCause::AdmissionAssociation));
		}
		let installation = fields.admission.installation_binding();
		let native = match installation.as_ref() {
			PgInstallationAdmissionBinding::Fresh { native }
			| PgInstallationAdmissionBinding::Imported { native, .. } => native,
		};
		let placement = native.fleet_scalar();
		if !fields
			.leases
			.storage
			.shares_container(native.leases().storage())
			|| &fields.leases.namespace != native.leases().namespace()
		{
			return Err(reject(NativeOnceConstructionCause::LeasePlacementMismatch));
		}
		if placement.storage().shares_container(&fields.leases.storage)
			&& placement.once_completion() == &fields.leases.namespace
		{
			return Err(reject(NativeOnceConstructionCause::OverlappingPlacement));
		}
		let identity = RecordIdentity::new(
			placement.once_completion().clone(),
			NativeFleetScalarResource::Once(&fields.key).record_key(),
		);
		let fresh_key = fresh_mutex_key(placement.storage(), &identity)
			.map_err(|error| reject(NativeOnceConstructionCause::MutexKey(error)))?;
		let lease = match installation.as_ref() {
			PgInstallationAdmissionBinding::Imported {
				source,
				source_gate,
				..
			} => {
				if source_gate.state()
					== crate::runtime::admission::bindings::SourceGateState::NativeFresh
				{
					PgNativeLease::new(fields.leases, fresh_key)
				} else {
					let imported_key = crate::fleet::namespace_keys::build_once_mutex_lease_key(
						source.fleet_root(),
						&fields.key,
					)
					.map_err(|error| reject(NativeOnceConstructionCause::MutexKey(error)))?;
					PgNativeLease::new_transitioning(fields.leases, imported_key, Some(fresh_key))
				}
			}
			PgInstallationAdmissionBinding::Fresh { .. } => {
				PgNativeLease::new(fields.leases, fresh_key)
			}
		};
		Ok(Self {
			storage: placement.storage().clone(),
			identity,
			lease,
			key: fields.key,
			code: fields.code,
			admission: fields.admission,
		})
	}

	pub(crate) fn key(&self) -> &OnceKey {
		&self.key
	}
	pub(crate) fn completion_storage(&self) -> &PgPointStorage {
		&self.storage
	}
	pub(crate) fn completion_identity(&self) -> &RecordIdentity {
		&self.identity
	}
	pub(crate) fn lease(&self) -> &PgNativeLease {
		&self.lease
	}
	pub(crate) fn component(&self) -> &Arc<OnceCompletionComponent> {
		&self.code.once
	}
	pub(crate) fn admission(&self) -> &Arc<PgNativeAdmission> {
		&self.admission
	}

	/// Observes permanent completion; it does not acquire exclusion or authorize execution.
	pub(crate) async fn fetch_completion(
		&self,
		database: impl Database,
	) -> Result<Option<NativeOnceCompletion>, NativeOnceError> {
		run_transaction_read(
			database,
			crate::contract::constants::FLEET_NATIVE_ONCE_FETCH_COMPLETION_LABEL,
			async |tx| {
				self.admission
					.execute_read_with_contracts(tx, async |contracts, tx| {
						contracts
							.require_native_storage()
							.map_err(NativeOperationError::Admission)?;
						let declaration = self.code.once.declaration();
						let component = contracts
							.bind(&declaration)
							.map_err(NativeOperationError::Admission)?;
						let schema = self.code.once.bind_schema(&component).map_err(|error| {
							NativeOperationError::Operation(NativeOnceError::new(
								NativeOnceCause::State(error),
							))
						})?;
						let snapshot =
							self.storage
								.read(tx, &self.identity)
								.await
								.map_err(|error| {
									NativeOperationError::Operation(NativeOnceError::new(
										NativeOnceCause::Storage(error),
									))
								})?;
						snapshot
							.record()
							.map(|record| {
								if !record.index_fields().is_empty() {
									return Err(NativeOnceError::new(
										NativeOnceCause::UnexpectedIndexes,
									));
								}
								schema.decode_record(record).map_err(|error| {
									NativeOnceError::new(NativeOnceCause::State(error))
								})
							})
							.transpose()
							.map_err(NativeOperationError::Operation)
					})
					.await
					.map_err(NativeOnceError::from_operation)
			},
		)
		.await
		.map_err(|error| error.with_context_if_absent(&self.key, &self.identity))
	}
}

pub(crate) fn native_fresh_once_lease_key(
	native: &crate::installation::creation::PgNativeStorageBindings,
	once_key: &OnceKey,
) -> Result<LeaseKey, CoordinationKeyError> {
	let placement = native.fleet_scalar();
	let identity = RecordIdentity::new(
		placement.once_completion().clone(),
		NativeFleetScalarResource::Once(once_key).record_key(),
	);
	fresh_mutex_key(placement.storage(), &identity)
}

fn fresh_mutex_key(
	storage: &PgPointStorage,
	identity: &RecordIdentity,
) -> Result<LeaseKey, CoordinationKeyError> {
	let mut bytes = Vec::new();
	append_length_prefixed(
		&mut bytes,
		crate::contract::constants::FLEET_ONCE_MUTEX_DOMAIN,
	);
	append_length_prefixed(&mut bytes, storage.table().schema().as_str().as_bytes());
	append_length_prefixed(&mut bytes, storage.table().table().as_str().as_bytes());
	append_length_prefixed(&mut bytes, identity.namespace().as_bytes());
	append_length_prefixed(&mut bytes, identity.key().as_bytes());
	once_lease_key(&bytes)
}

/// The lease key of a Once on a fresh installation: the label and the hex of the Once's framed
/// identity. When that key exceeds the lease key limit, the key holds the digest of the framed
/// identity.
fn once_lease_key(framed_identity: &[u8]) -> Result<LeaseKey, CoordinationKeyError> {
	let encoded = ByteEncoding::HexLower.encode(framed_identity);
	LeaseKey::from_parts_or_digest(
		[
			crate::contract::constants::NATIVE_ONCE_LEASE_KEY_PREFIX,
			encoded.as_str(),
		],
		crate::contract::constants::NATIVE_ONCE_DIGEST_LEASE_KEY_PREFIX,
		|| framed_identity,
	)
}

impl fmt::Debug for PgNativeOnce {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str("PgNativeOnce { .. }")
	}
}
