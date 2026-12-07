//! Parsed control and backend state retained by an actual installation operation.
//!
//! These values describe an observed or prepared state. They grant no authority and remain
//! tentative until the enclosing registered transaction has a known successful ending.

use std::fmt;

use crate::contract::StateContractError;
use crate::installation::administration::{NativeAdministrationError, PgNativeAdministration};
use crate::installation::control_state::{
	DecodedInstallationControl, InstallationControlError, InstallationControlState,
};
use crate::installation::control_storage::PgControlStorage;
use crate::installation::creation::PgBackendRegistration;
use crate::installation::v10::source_gate::NativeSourceGatePhase;
use crate::records::PointRecordRead;
use crate::runtime::admission::bindings::{
	InstallationAdmissionBindingError, InstallationStorageRoute, PgInstallationAdmissionBinding,
};

pub(in crate::upgrade) struct DecodedControlObservation {
	pub(in crate::upgrade) decoded: DecodedInstallationControl,
	pub(in crate::upgrade) route: InstallationStorageRoute,
	pub(in crate::upgrade) backend: PgBackendRegistration,
}

pub(in crate::upgrade) enum ControlDecodeError {
	ControlAbsent,
	AdministrativePolicyAbsent,
	Control(InstallationControlError),
	Contract(StateContractError),
	Administration(NativeAdministrationError),
	InstallationBinding(InstallationAdmissionBindingError),
}

pub(in crate::upgrade) fn decode_control_observation(
	administration: &PgNativeAdministration,
	control_storage: &PgControlStorage,
	installation_binding: &PgInstallationAdmissionBinding,
	snapshot: &PointRecordRead,
	source_phase: Option<NativeSourceGatePhase>,
) -> Result<DecodedControlObservation, ControlDecodeError> {
	let decoded = administration
		.control_component()
		.decode_record(control_storage.identity(), snapshot)
		.map_err(ControlDecodeError::Control)?
		.ok_or(ControlDecodeError::ControlAbsent)?;
	let declaration = administration.declaration();
	let policy = decoded
		.state()
		.component(declaration.identifier())
		.ok_or(ControlDecodeError::AdministrativePolicyAbsent)?;
	let bound = declaration
		.bind(policy)
		.map_err(ControlDecodeError::Contract)?;
	administration
		.require_bound_policy(&bound)
		.map_err(ControlDecodeError::Administration)?;
	let schema = bound
		.bind_schema(administration.control_component().schema())
		.map_err(ControlDecodeError::Contract)?;
	administration
		.control_component()
		.require_bound_reader(&decoded, &schema)
		.map_err(ControlDecodeError::Control)?;
	let backend_schema = bound
		.bind_schema(administration.backend_schema().schema())
		.map_err(ControlDecodeError::Contract)?;
	let (route, backend) = installation_binding
		.verify_control_with_registration(decoded.state(), source_phase, &backend_schema)
		.map_err(ControlDecodeError::InstallationBinding)?
		.into_parts();
	Ok(DecodedControlObservation {
		decoded,
		route,
		backend,
	})
}

pub(in crate::upgrade) struct NativeUpgradeObservedControlFields {
	pub(crate) control: InstallationControlState,
	pub(crate) route: InstallationStorageRoute,
	pub(crate) backend: PgBackendRegistration,
}

pub(in crate::upgrade) struct NativeUpgradeObservedControl {
	control: InstallationControlState,
	route: InstallationStorageRoute,
	backend: PgBackendRegistration,
}

impl NativeUpgradeObservedControl {
	pub(crate) fn new(fields: NativeUpgradeObservedControlFields) -> Self {
		Self {
			control: fields.control,
			route: fields.route,
			backend: fields.backend,
		}
	}

	pub(crate) fn control(&self) -> &InstallationControlState {
		&self.control
	}

	pub(crate) fn route(&self) -> InstallationStorageRoute {
		self.route
	}

	pub(crate) fn backend(&self) -> &PgBackendRegistration {
		&self.backend
	}
}

impl fmt::Debug for NativeUpgradeObservedControl {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("NativeUpgradeObservedControl")
			.finish_non_exhaustive()
	}
}
