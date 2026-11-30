//! Pure participant compatibility with explicit effective or proposed policies.
//!
//! A proposed policy is distinct from transaction-observed control. These checks establish
//! no admission, stage ownership, source exclusion, data coverage or promotion authority.

use crate::participant::{
	PARTICIPATION_COMPONENT, PARTICIPATION_NATIVE_ORIGIN_TRANSITION_SEMANTIC,
};

use super::{
	AdministrativePolicyRequirements, ComponentDeclaration, ComponentPolicy,
	InstallationControlComponent, InstallationUpgradeParticipantDisposition, ParticipantSchema,
	ParticipantState, ParticipationSemantics, ScopePolicySet, SortableId, StateTimestampMicros,
	UpgradeCompatibilityError,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OriginTransitionRequirement {
	Unchanged,
	NativeFresh,
}

pub(in crate::upgrade) struct ParticipantPolicyAssessmentFields<'a, 'd> {
	pub(crate) administration: &'a ComponentDeclaration<'d, ParticipationSemantics>,
	pub(crate) installation_id: SortableId,
	pub(crate) components: &'a [ComponentPolicy],
	pub(crate) scopes: &'a ScopePolicySet,
	pub(crate) participant: &'a ParticipantSchema,
	pub(crate) control: &'a InstallationControlComponent,
}

pub(in crate::upgrade) struct ParticipantPolicyAssessment<'a> {
	installation_id: SortableId,
	components: &'a [ComponentPolicy],
	scopes: &'a ScopePolicySet,
	administration: AdministrativePolicyRequirements,
	origin_transition: OriginTransitionRequirement,
}

impl<'a> ParticipantPolicyAssessment<'a> {
	pub(crate) fn new(
		fields: ParticipantPolicyAssessmentFields<'a, '_>,
	) -> Result<Self, UpgradeCompatibilityError> {
		let declaration = fields.administration;
		let policy = fields
			.components
			.iter()
			.find(|policy| policy.component_identifier() == declaration.identifier())
			.ok_or(UpgradeCompatibilityError::AdministrativePolicyAbsent)?;
		let bound = declaration.bind(policy)?;
		let administration = AdministrativePolicyRequirements::from_bound(
			&bound,
			fields.participant,
			fields.control,
		)?;
		Ok(Self {
			installation_id: fields.installation_id,
			components: fields.components,
			scopes: fields.scopes,
			administration,
			origin_transition: OriginTransitionRequirement::Unchanged,
		})
	}

	/// Requires every live participant to advertise support for transitioning an imported
	/// installation's backend registration to native-fresh storage without restarting.
	pub(in crate::upgrade) fn require_native_origin_transition(mut self) -> Self {
		self.origin_transition = OriginTransitionRequirement::NativeFresh;
		self
	}

	pub(in crate::upgrade) fn assess(
		&self,
		participant: &ParticipantState,
		observed_at: StateTimestampMicros,
	) -> Result<InstallationUpgradeParticipantDisposition, UpgradeCompatibilityError> {
		if participant.installation_id() != self.installation_id {
			return Err(UpgradeCompatibilityError::ParticipantInstallationMismatch);
		}
		if !participant.is_live_at(observed_at) {
			return Ok(InstallationUpgradeParticipantDisposition::RequiresDurableFencing);
		}
		let capabilities = participant.capabilities();
		if capabilities
			.check_installed_policies(self.components)
			.and_then(|()| self.administration.require_participant_state(capabilities))
			.is_err()
		{
			return Ok(InstallationUpgradeParticipantDisposition::UnsupportedCore);
		}
		if self.origin_transition == OriginTransitionRequirement::NativeFresh
			&& !capabilities
				.advertised()
				.component(PARTICIPATION_COMPONENT)
				.is_some_and(|component| {
					component.supports_semantic(PARTICIPATION_NATIVE_ORIGIN_TRANSITION_SEMANTIC)
				}) {
			return Ok(InstallationUpgradeParticipantDisposition::UnsupportedCore);
		}
		if capabilities.check_scope_policies(self.scopes).is_err() {
			return Ok(InstallationUpgradeParticipantDisposition::UnsupportedScope);
		}
		Ok(InstallationUpgradeParticipantDisposition::Compatible)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::contract::{
		ComponentDeclaration, ComponentDeclarationFields, ComponentSettingsDeclaration,
		ComponentSettingsRequirement, SemanticContractDef,
	};
	use crate::installation::administration::{
		PgInitialAdministrationPolicyFields, PgNativeAdministration,
	};
	use crate::installation::creation::PgBackendRegistrationSchema;
	use crate::participant::catalog::{
		ParticipantCapabilities, ParticipantComponentSupport, ParticipantSupportCatalog,
		ParticipantSupportCatalogFields, ParticipantUseReference,
	};
	use crate::participant::{ParticipantAuthority, ParticipationDuration};
	use crate::records::{RecordIdentity, RecordKey, RecordNamespace};

	#[test]
	fn native_origin_transition_rejects_live_participants_without_the_semantic() {
		let installation_id = SortableId::generate().expect("installation id");
		let control_identity = RecordIdentity::new(
			RecordNamespace::new(b"control".to_vec()).expect("namespace"),
			RecordKey::new(b"state".to_vec()),
		);
		let participant_schema = ParticipantSchema::new();
		let control_component =
			InstallationControlComponent::new(control_identity, installation_id);
		let backend_schema = PgBackendRegistrationSchema::new();
		let admin_policy = PgNativeAdministration::initial_policy_from_schemas(
			PgInitialAdministrationPolicyFields {
				participant: &participant_schema,
				control: &control_component,
				backend: &backend_schema,
			},
		)
		.expect("admin policy");
		let mut admin_fields = participant_schema.declaration_fields(&control_component);
		admin_fields
			.fixed_schemas
			.push(backend_schema.schema().capabilities());
		let full_declaration = ComponentDeclaration::new(admin_fields).expect("declaration");

		let legacy_declaration = ComponentDeclaration::new(ComponentDeclarationFields {
			identifier: PARTICIPATION_COMPONENT,
			fixed_schemas: vec![
				participant_schema.schema().capabilities(),
				control_component.schema().capabilities(),
				backend_schema.schema().capabilities(),
			],
			settings: ComponentSettingsDeclaration::Parameterless,
			semantics: vec![SemanticContractDef {
				identifier: "paranoid.runtime-participation.v1",
				transitions: &(),
				settings: ComponentSettingsRequirement::Parameterless,
			}],
		})
		.expect("legacy declaration");

		let components = vec![admin_policy];
		let scopes = ScopePolicySet::new(Vec::new()).expect("empty scopes");
		let now = StateTimestampMicros::new(1_000);
		let duration = ParticipationDuration::from_micros(60_000_000).expect("duration");

		let build_participant = |support: ParticipantComponentSupport| {
			let authority = ParticipantAuthority::generate(installation_id).expect("authority");
			let capabilities = ParticipantCapabilities::new(
				ParticipantSupportCatalog::new(ParticipantSupportCatalogFields {
					components: vec![support],
					document_roles: Vec::new(),
					raw_roles: Vec::new(),
					primitive_scopes: Vec::new(),
					payload_roles: Vec::new(),
				})
				.expect("catalog"),
				vec![ParticipantUseReference::Component {
					identifier: PARTICIPATION_COMPONENT.to_owned(),
				}],
			)
			.expect("capabilities");
			ParticipantState::register(&authority, capabilities, duration, now).expect("register")
		};

		let legacy_participant = build_participant(ParticipantComponentSupport::from_declaration(
			&legacy_declaration,
		));
		let current_participant = build_participant(ParticipantComponentSupport::from_declaration(
			&full_declaration,
		));

		let ordinary = ParticipantPolicyAssessment::new(ParticipantPolicyAssessmentFields {
			administration: &full_declaration,
			installation_id,
			components: &components,
			scopes: &scopes,
			participant: &participant_schema,
			control: &control_component,
		})
		.expect("ordinary assessment");
		assert!(matches!(
			ordinary.assess(&legacy_participant, now).expect("assess"),
			InstallationUpgradeParticipantDisposition::Compatible
		));

		let origin_transition = ordinary.require_native_origin_transition();
		assert!(matches!(
			origin_transition
				.assess(&legacy_participant, now)
				.expect("assess legacy"),
			InstallationUpgradeParticipantDisposition::UnsupportedCore
		));
		assert!(matches!(
			origin_transition
				.assess(&current_participant, now)
				.expect("assess current"),
			InstallationUpgradeParticipantDisposition::Compatible
		));
	}
}
