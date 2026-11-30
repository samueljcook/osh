//! Actual immutable backend mapping and transaction-observed source routing.
//!
//! Imported transactions pin the source gate before native control. Routing is selected
//! only after the control reader and exact recorded backend registration are checked.

use std::sync::{
	Arc,
	atomic::{AtomicU8, Ordering},
};

use crate::contract::BoundStateSchema;
use crate::fleet::CounterKey;
use crate::installation::control_state::InstallationControlState;
use crate::records::RecordNamespace;
use crate::upgrade::work::UpgradeSourceOrigin;

use crate::db::{DatabaseError, SchemaError, TransactionFailure, Tx};
use crate::installation::control_storage::PgControlStorage;
use crate::installation::creation::{
	ImportedPhase, NativeInstallationError, PgBackendRegistration, PgBackendRegistrationCodecError,
	PgNativeStorageBindings, verify_descriptor_imported_registration_decoded,
	verify_fresh_registration, verify_fresh_registration_decoded,
};
use crate::installation::v10::source_gate::NativeSourceGatePhase;
use crate::installation::v10::{PgV10SourceDescriptor, PgV10SourceRole, V10SourceBindingError};
use crate::records::postgres::PgPointStorage;
use crate::records::postgres::v10::relocating_point::{
	PgRelocatingPointStorage, RelocatingPointBinding,
};

mod fleet_scalar;

/// Monotonic lifecycle state of an imported installation's v10 source gate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SourceGateState {
	/// Source tables and gate remain active or writers are retired while source data still moves.
	Unretired,
	/// Source data is retired; the v10 gate phase is permanently `Retired` and need not be pinned.
	DataRetired,
	/// The installation finalized into `NativeFresh` and v10 tables are dropped.
	NativeFresh,
}

impl SourceGateState {
	const fn as_u8(self) -> u8 {
		match self {
			Self::Unretired => 0,
			Self::DataRetired => 1,
			Self::NativeFresh => 2,
		}
	}

	fn from_u8(value: u8) -> Self {
		match value {
			0 => Self::Unretired,
			1 => Self::DataRetired,
			2 => Self::NativeFresh,
			_ => unreachable!("SourceGateCache stores only valid SourceGateState discriminants"),
		}
	}
}

/// Shared monotonic cache of the v10 source gate lifecycle for one imported installation binding.
pub(crate) struct SourceGateCache {
	state: AtomicU8,
}

impl SourceGateCache {
	pub(crate) fn for_observed_phase(phase: ImportedPhase) -> Self {
		let initial = match phase {
			ImportedPhase::Coexisting | ImportedPhase::SourceWritersRetired => {
				SourceGateState::Unretired
			}
			ImportedPhase::SourceDataRetired => SourceGateState::DataRetired,
		};
		Self {
			state: AtomicU8::new(initial.as_u8()),
		}
	}

	pub(crate) fn state(&self) -> SourceGateState {
		SourceGateState::from_u8(self.state.load(Ordering::Acquire))
	}

	pub(crate) fn advance_to(&self, next: SourceGateState) {
		self.state.fetch_max(next.as_u8(), Ordering::AcqRel);
	}
}

/// Immutable associations shared by ordinary admission and administrative participation.
pub(crate) enum PgInstallationAdmissionBinding {
	Fresh {
		native: Arc<PgNativeStorageBindings>,
	},
	Imported {
		native: Arc<PgNativeStorageBindings>,
		source: Arc<PgV10SourceDescriptor>,
		source_gate: SourceGateCache,
	},
}

pub(crate) use crate::installation::control_state::InstallationStorageRoute;

/// Parsed diagnostics from one supplied control observation, without transaction authority.
pub(crate) struct InstallationControlRegistration {
	route: InstallationStorageRoute,
	backend: PgBackendRegistration,
}

impl InstallationControlRegistration {
	pub(crate) fn route(&self) -> InstallationStorageRoute {
		self.route
	}
	pub(crate) fn into_parts(self) -> (InstallationStorageRoute, PgBackendRegistration) {
		(self.route, self.backend)
	}
}

impl PgInstallationAdmissionBinding {
	pub(crate) fn imported(
		native: Arc<PgNativeStorageBindings>,
		source: Arc<PgV10SourceDescriptor>,
		observed_phase: ImportedPhase,
	) -> Self {
		Self::Imported {
			native,
			source,
			source_gate: SourceGateCache::for_observed_phase(observed_phase),
		}
	}

	pub(crate) fn record_data_retired(&self) {
		if let Self::Imported { source_gate, .. } = self {
			source_gate.advance_to(SourceGateState::DataRetired);
		}
	}

	pub(crate) fn record_native_fresh(&self) {
		if let Self::Imported { source_gate, .. } = self {
			source_gate.advance_to(SourceGateState::NativeFresh);
		}
	}

	pub(crate) fn current_upgrade_origin(&self) -> UpgradeSourceOrigin {
		match self {
			Self::Fresh { .. } => UpgradeSourceOrigin::Fresh,
			Self::Imported { source_gate, .. } => match source_gate.state() {
				SourceGateState::NativeFresh => UpgradeSourceOrigin::Fresh,
				SourceGateState::Unretired | SourceGateState::DataRetired => {
					UpgradeSourceOrigin::Imported
				}
			},
		}
	}

	pub(crate) fn queue_storage(&self) -> &crate::installation::creation::PgNativeQueueStorage {
		let native = match self {
			Self::Fresh { native } | Self::Imported { native, .. } => native,
		};
		native.queue()
	}

	pub(crate) fn check_scope_policies(
		&self,
		policies: &crate::scope::ScopePolicySet,
	) -> Result<(), InstallationAdmissionBindingError> {
		let native = match self {
			Self::Fresh { native } | Self::Imported { native, .. } => native,
		};
		Ok(native.check_scope_policies(policies)?)
	}

	/// Resolves immutable native placement without granting an application scope role.
	pub(crate) fn app_storage(
		&self,
		scope: &crate::scope::ScopeIdentity,
	) -> Result<PgPointStorage, InstallationAdmissionBindingError> {
		let native = match self {
			Self::Fresh { native } | Self::Imported { native, .. } => native,
		};
		Ok(native.app_storage(scope)?.clone())
	}

	pub(crate) fn verify_lease_source_storage(
		&self,
		adapter: &crate::fleet::lease::v10::source_store::PgLeaseSourceStorage,
		namespace: &RecordNamespace,
	) -> Result<(), InstallationAdmissionBindingError> {
		let Self::Imported { native, source, .. } = self else {
			return Err(InstallationAdmissionBindingError::SourceMappingMismatch { role: "lease" });
		};
		if adapter.claim_table() != source.table(PgV10SourceRole::FleetClaims)
			|| adapter.fencing_counter_table() != source.table(PgV10SourceRole::FleetFencing)
			|| !adapter
				.native_storage()
				.shares_container(native.leases().storage())
			|| adapter.namespace() != native.leases().namespace()
			|| namespace != native.leases().namespace()
		{
			return Err(InstallationAdmissionBindingError::SourceMappingMismatch { role: "lease" });
		}
		Ok(())
	}

	/// Checks an adapter against actual imported role associations without granting admission.
	pub(crate) fn verify_raw_source_storage(
		&self,
		adapter: &PgRelocatingPointStorage,
		namespace: &RecordNamespace,
	) -> Result<(), InstallationAdmissionBindingError> {
		let Self::Imported { native, source, .. } = self else {
			return Err(InstallationAdmissionBindingError::SourceMappingMismatch {
				role: "raw KV",
			});
		};
		if adapter.source_table() != source.table(PgV10SourceRole::RawKv)
			|| !adapter
				.native_storage()
				.shares_container(native.raw_kv().storage())
			|| namespace != native.raw_kv().namespace()
		{
			return Err(InstallationAdmissionBindingError::SourceMappingMismatch {
				role: "raw KV",
			});
		}
		Ok(())
	}

	/// Derives a source key only for an operation that needs the installed source representation.
	pub(crate) fn counter_source_binding(
		&self,
		identity: &crate::records::RecordIdentity,
	) -> Result<RelocatingPointBinding, InstallationAdmissionBindingError> {
		let Self::Imported { native, source, .. } = self else {
			return Err(InstallationAdmissionBindingError::SourceMappingMismatch {
				role: "Counter",
			});
		};
		let text = std::str::from_utf8(identity.key().as_bytes())
			.map_err(|_| InstallationAdmissionBindingError::SourceCounterKeyInvalid)?;
		let key = CounterKey::new(text).map_err(V10SourceBindingError::Key)?;
		if identity.namespace() != native.counters().namespace() {
			return Err(InstallationAdmissionBindingError::SourceMappingMismatch {
				role: "Counter",
			});
		}
		Ok(RelocatingPointBinding::new(
			source.counter_source_key(&key)?,
			identity.clone(),
		))
	}

	/// Uses the actual source Counter key derivation as well as both physical role associations.
	pub(crate) fn verify_counter_source_storage(
		&self,
		adapter: &PgRelocatingPointStorage,
		binding: &RelocatingPointBinding,
	) -> Result<(), InstallationAdmissionBindingError> {
		let Self::Imported { native, source, .. } = self else {
			return Err(InstallationAdmissionBindingError::SourceMappingMismatch {
				role: "Counter",
			});
		};
		if adapter.source_table() != source.table(PgV10SourceRole::FleetState)
			|| !adapter
				.native_storage()
				.shares_container(native.counters().storage())
		{
			return Err(InstallationAdmissionBindingError::SourceMappingMismatch {
				role: "Counter",
			});
		}
		let expected = self.counter_source_binding(binding.identity())?;
		if expected.identity() != binding.identity()
			|| expected.source_key() != binding.source_key()
		{
			return Err(InstallationAdmissionBindingError::SourceMappingMismatch {
				role: "Counter",
			});
		}
		Ok(())
	}

	pub(crate) fn matches_control_storage(&self, storage: &PgControlStorage) -> bool {
		let native = match self {
			Self::Fresh { native } | Self::Imported { native, .. } => native,
		};
		native.control().matches_storage(storage)
	}

	pub(crate) fn matches_participant_storage(
		&self,
		storage: &PgPointStorage,
		namespace: &RecordNamespace,
	) -> bool {
		let native = match self {
			Self::Fresh { native } | Self::Imported { native, .. } => native,
		};
		native.participants().storage().shares_container(storage)
			&& native.participants().namespace() == namespace
	}

	/// Pins the v10 source gate under a savepoint when the protocol relation still exists,
	/// returning `None` when the relation is absent without aborting the transaction.
	/// `verify_control_with_registration` rejects `None` unless `paranoid_control` carries a
	/// verified `NativeFresh` registration.
	pub(crate) async fn pin_source_if_present(
		&self,
		tx: &mut Tx<'_>,
	) -> Result<Option<NativeSourceGatePhase>, InstallationAdmissionBindingError> {
		match self {
			Self::Fresh { .. } => Ok(None),
			Self::Imported {
				source,
				source_gate,
				..
			} => match source_gate.state() {
				SourceGateState::Unretired => source
					.gate()
					.pin_shared_if_present(tx)
					.await
					.map_err(InstallationAdmissionBindingError::SourceGate),
				SourceGateState::DataRetired => Ok(Some(NativeSourceGatePhase::Retired)),
				SourceGateState::NativeFresh => Ok(None),
			},
		}
	}

	/// The caller must authenticate the observed control's exact retained reader first.
	/// This checks origin/mapping/phase before any participant or ordinary state access.
	pub(crate) fn verify_control(
		&self,
		control: &InstallationControlState,
		source_phase: Option<NativeSourceGatePhase>,
		backend: &BoundStateSchema<'_, PgBackendRegistration, PgBackendRegistrationCodecError>,
	) -> Result<InstallationStorageRoute, InstallationAdmissionBindingError> {
		Ok(self
			.verify_control_with_registration(control, source_phase, backend)?
			.route())
	}

	/// Retains the actual bound backend decode after the same origin, mapping and phase checks.
	pub(crate) fn verify_control_with_registration(
		&self,
		control: &InstallationControlState,
		source_phase: Option<NativeSourceGatePhase>,
		backend: &BoundStateSchema<'_, PgBackendRegistration, PgBackendRegistrationCodecError>,
	) -> Result<InstallationControlRegistration, InstallationAdmissionBindingError> {
		match self {
			Self::Fresh { native } => {
				if source_phase.is_some() {
					return Err(InstallationAdmissionBindingError::UnexpectedSourceObservation);
				}
				let backend = verify_fresh_registration(control, native, backend)?;
				Ok(InstallationControlRegistration {
					route: InstallationStorageRoute::NativeFresh,
					backend,
				})
			}
			Self::Imported {
				native,
				source,
				source_gate,
			} => {
				let registration = native
					.backend_schema()
					.decode_bound_document(control.backend_registration(), backend)
					.map_err(NativeInstallationError::from)?;
				if registration.is_native_fresh() {
					let backend = verify_fresh_registration_decoded(control, native, registration)?;
					source_gate.advance_to(SourceGateState::NativeFresh);
					return Ok(InstallationControlRegistration {
						route: InstallationStorageRoute::NativeFresh,
						backend,
					});
				}
				if source_gate.state() == SourceGateState::NativeFresh {
					return Err(InstallationAdmissionBindingError::Registration(
						NativeInstallationError::WrongOrigin,
					));
				}
				let source_phase = source_phase
					.ok_or(InstallationAdmissionBindingError::SourceObservationAbsent)?;
				let (backend, phase) = verify_descriptor_imported_registration_decoded(
					control,
					native,
					source,
					source_phase,
					registration,
				)?;
				let route = match phase {
					ImportedPhase::Coexisting => InstallationStorageRoute::SourceCoexistence,
					ImportedPhase::SourceWritersRetired => {
						InstallationStorageRoute::SourceRelocation
					}
					ImportedPhase::SourceDataRetired => {
						source_gate.advance_to(SourceGateState::DataRetired);
						InstallationStorageRoute::NativeImported
					}
				};
				Ok(InstallationControlRegistration { route, backend })
			}
		}
	}
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum InstallationAdmissionBindingError {
	#[error("source {role} adapter or key mapping differs from installation association")]
	SourceMappingMismatch { role: &'static str },
	#[error("source Counter logical key is not valid UTF-8")]
	SourceCounterKeyInvalid,
	#[error("source Fleet key does not match the recorded root and supported key shapes")]
	FleetSourceKey(#[source] Box<crate::fleet::v10::source_state_keys::FleetSourceKeyError>),
	#[error("source logical key cannot be derived from installation mapping")]
	SourceKeyMapping(#[from] V10SourceBindingError),
	#[error("imported installation source gate could not be pinned")]
	SourceGate(#[source] SchemaError),
	#[error("installation backend registration does not match runtime mapping")]
	Registration(#[from] NativeInstallationError),
	#[error("imported installation has no source-gate observation")]
	SourceObservationAbsent,
	#[error("fresh installation received a source-gate observation")]
	UnexpectedSourceObservation,
}

impl InstallationAdmissionBindingError {
	pub(crate) fn database_error(&self) -> Option<&DatabaseError> {
		match self {
			Self::SourceGate(error) => error.database_error(),
			Self::Registration(error) => error.database_error(),
			Self::SourceObservationAbsent
			| Self::SourceMappingMismatch { .. }
			| Self::SourceCounterKeyInvalid
			| Self::FleetSourceKey(_)
			| Self::SourceKeyMapping(_)
			| Self::UnexpectedSourceObservation => None,
		}
	}

	pub(crate) fn involves_database_failure(&self) -> bool {
		match self {
			Self::SourceGate(error) => error.involves_database_failure(),
			Self::Registration(error) => error.involves_database_failure(),
			Self::SourceObservationAbsent
			| Self::UnexpectedSourceObservation
			| Self::SourceMappingMismatch { .. }
			| Self::SourceCounterKeyInvalid
			| Self::FleetSourceKey(_)
			| Self::SourceKeyMapping(_) => false,
		}
	}

	pub(crate) fn commit_outcome_is_unknown(&self) -> bool {
		match self {
			Self::SourceGate(error) => error.commit_outcome_is_unknown(),
			Self::Registration(error) => error.commit_outcome_is_unknown(),
			Self::SourceObservationAbsent
			| Self::UnexpectedSourceObservation
			| Self::SourceMappingMismatch { .. }
			| Self::SourceCounterKeyInvalid
			| Self::FleetSourceKey(_)
			| Self::SourceKeyMapping(_) => false,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn source_gate_cache_advances_monotonically() {
		let cache = SourceGateCache::for_observed_phase(ImportedPhase::Coexisting);
		assert_eq!(cache.state(), SourceGateState::Unretired);

		cache.advance_to(SourceGateState::DataRetired);
		assert_eq!(cache.state(), SourceGateState::DataRetired);

		cache.advance_to(SourceGateState::Unretired);
		assert_eq!(cache.state(), SourceGateState::DataRetired);

		cache.advance_to(SourceGateState::NativeFresh);
		assert_eq!(cache.state(), SourceGateState::NativeFresh);

		cache.advance_to(SourceGateState::DataRetired);
		assert_eq!(cache.state(), SourceGateState::NativeFresh);

		let retired = SourceGateCache::for_observed_phase(ImportedPhase::SourceDataRetired);
		assert_eq!(retired.state(), SourceGateState::DataRetired);
	}
}
