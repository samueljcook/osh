//! Atomic supported full-target completion under one fresh exclusive participant inspection.

use crate::upgrade::observation::{
	NativeUpgradeObservedControl, NativeUpgradeObservedControlFields,
};
use crate::upgrade::participants::ParticipantInspectionFields;
use crate::upgrade::wait::{
	deadline_after_positive_wait, require_before_deadline, require_valid_wait, tokio_instant,
};
use primitives_rs::time::Deadline;

use std::{sync::Arc, time::Duration};

use crate::db::transaction::run_registered_transaction_write;
use crate::db::{DatabaseError, SchemaError, TransactionFailure, WriteTx};
use crate::fleet::counter::state::CounterReaderRetirementError;
use crate::fleet::lease::v10::rekey::V10LeaseRekeyError;
use crate::installation::component_ledger::NativeComponentLedgerError;
use crate::installation::creation::{NativeInstallationError, native_fresh_finalized_registration};
use crate::installation::v10::source_gate::{NativeSourceRetirementError, PinnedV10SourceGate};
use crate::runtime::admission::bindings::{
	InstallationStorageRoute, PgInstallationAdmissionBinding,
};
use crate::runtime::admission::upgrade::NativeUpgradeInvocation;
use crate::runtime::targets::ResolvedNativeRuntimeTarget;
use crate::scope::ScopeIdentity;
use crate::upgrade::policy::UpgradeCompatibilityError;
use crate::upgrade::policy::assessment::{
	ParticipantPolicyAssessment, ParticipantPolicyAssessmentFields,
};
use crate::upgrade::policy::control_replacement::EffectiveControlReplacement;
use crate::upgrade::work::target_completion::{
	TargetCompletionBackendChange, TargetCompletionWorkFields,
};
use crate::upgrade::work::{
	PgUpgradeStatus, SourceGoal, UpgradeSourceOrigin, UpgradeWork, UpgradeWorkError,
};

use super::{
	NativeUpgradeParticipantsError, ParticipantInspectionBudget, ParticipantInspectionCoverage,
	ParticipantInspectionSummary, PgNativeUpgradeParticipants,
};

mod preparation;
use preparation::{TargetComponentPreparationFields, prepare_components};

pub(in crate::upgrade) struct TargetCompletionRequest<'a> {
	pub(crate) invocation: NativeUpgradeInvocation<'a>,
	pub(crate) resolved: &'a ResolvedNativeRuntimeTarget,
	pub(crate) participant_budget: ParticipantInspectionBudget,
	pub(crate) source_lock_wait_timeout: Duration,
	pub(crate) completion_wait_timeout: Duration,
}

/// Both outcomes require known owned COMMIT and attribute no earlier uncertain completion.
#[derive(Debug)]
pub(in crate::upgrade) enum TargetCompletionResult {
	Completed {
		work: UpgradeWork,
		observed: NativeUpgradeObservedControl,
	},
	AlreadyCompleted {
		work: UpgradeWork,
		observed: NativeUpgradeObservedControl,
	},
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum TargetCompletionError {
	#[error("target completion resolved code differs from its installation")]
	ResolvedCodeAssociationMismatch,
	#[error("target completion source lock wait must be positive and fit the local clock")]
	InvalidSourceLockWaitTimeout,
	#[error("target completion source lock wait elapsed before any write")]
	SourceLockWaitElapsed,
	#[error("target completion physical v10 protocol check failed")]
	SourceSchema(#[source] SchemaError),
	#[error("target completion protected wait must be positive and fit the local clock")]
	InvalidCompletionWaitTimeout,
	#[error("target completion protected work exceeded its configured wait")]
	CompletionWaitElapsed,
	#[error("target completion source goal is not satisfied by the installed route")]
	SourceGoalNotSatisfied {
		goal: SourceGoal,
		route: InstallationStorageRoute,
	},
	#[error("target completion requires source-data retirement for this component change")]
	DataRetirementRequired { component: String },
	#[error("target completion component addition requires a named supported procedure")]
	ComponentAdditionRequiresProcedure { component: String },
	#[error("target completion component change requires a named supported procedure")]
	ComponentChangeRequiresProcedure { component: String },
	#[error("target completion Counter reader narrowing failed")]
	Counter(#[source] Box<CounterReaderRetirementError>),
	#[error("target completion requires the targeted scope policy to be final")]
	ScopeNotFinal { scope: ScopeIdentity },
	#[error("completed Work does not match the effective full target")]
	CompletedStateMismatch,
	#[error("target completion requires a complete compatible participant inspection")]
	ParticipantInspection {
		summary: Box<ParticipantInspectionSummary>,
	},
	#[error("target completion v10 schema ledger copy to native storage failed")]
	SchemaLedgerCopy(#[source] Box<NativeComponentLedgerError>),
	#[error("target completion v10 lease rekeying to native-fresh keys failed")]
	LeaseRekey(#[source] Box<V10LeaseRekeyError>),
	#[error("target completion native-fresh backend registration preparation failed")]
	Backend(#[source] Box<NativeInstallationError>),
	#[error("target completion v10 table removal failed before committing native-fresh control")]
	V10TableDrop(#[source] SchemaError),
}
impl TargetCompletionError {
	pub(crate) fn database_error(&self) -> Option<&DatabaseError> {
		match self {
			Self::SourceSchema(error) | Self::V10TableDrop(error) => error.database_error(),
			Self::SchemaLedgerCopy(error) => error.database_error(),
			Self::LeaseRekey(error) => error.database_error(),
			Self::Backend(error) => error.database_error(),
			_ => None,
		}
	}
	pub(crate) fn involves_database_failure(&self) -> bool {
		match self {
			Self::SourceSchema(error) | Self::V10TableDrop(error) => {
				error.involves_database_failure()
			}
			Self::SchemaLedgerCopy(error) => error.involves_database_failure(),
			Self::LeaseRekey(error) => error.involves_database_failure(),
			Self::Backend(error) => error.involves_database_failure(),
			_ => false,
		}
	}
	pub(crate) fn commit_outcome_is_unknown(&self) -> bool {
		match self {
			Self::SourceSchema(error) | Self::V10TableDrop(error) => {
				error.commit_outcome_is_unknown()
			}
			Self::SchemaLedgerCopy(error) => error.commit_outcome_is_unknown(),
			Self::LeaseRekey(error) => error.commit_outcome_is_unknown(),
			Self::Backend(error) => error.commit_outcome_is_unknown(),
			_ => false,
		}
	}
}
impl From<TargetCompletionError> for NativeUpgradeParticipantsError {
	fn from(source: TargetCompletionError) -> Self {
		Self::TargetCompletion(Box::new(source))
	}
}

impl PgNativeUpgradeParticipants {
	pub(in crate::upgrade) async fn complete_target(
		&self,
		mut request: TargetCompletionRequest<'_>,
	) -> Result<TargetCompletionResult, NativeUpgradeParticipantsError> {
		request.invocation.require_bindings(
			&self.config.installation_binding,
			&self.config.control_storage,
			&self.config.administration,
		)?;
		if !Arc::ptr_eq(
			request.resolved.code().installation(),
			&self.config.installation_binding,
		) || !Arc::ptr_eq(
			request.resolved.code().administration(),
			&self.config.administration,
		) {
			return Err(TargetCompletionError::ResolvedCodeAssociationMismatch.into());
		}
		if !request
			.invocation
			.target()
			.matches_target(request.resolved.target())
			|| !request
				.invocation
				.target()
				.matches_candidate(request.resolved.candidate())
		{
			return Err(UpgradeWorkError::TargetMismatch.into());
		}
		require_valid_wait(
			request.source_lock_wait_timeout,
			TargetCompletionError::InvalidSourceLockWaitTimeout,
		)?;
		require_valid_wait(
			request.completion_wait_timeout,
			TargetCompletionError::InvalidCompletionWaitTimeout,
		)?;
		let registration = request.invocation.prepare_transaction()?;
		let result = run_registered_transaction_write(
			&self.config.control_pool,
			"db.native_upgrade_participants.complete_target",
			registration,
			async |tx| {
				request.invocation.require_transaction(tx)?;
				let mut completion = tx.track_state_mutation();
				let deadline = deadline_after_positive_wait(
					request.completion_wait_timeout,
					TargetCompletionError::InvalidCompletionWaitTimeout,
				)?;
				let interruption = tx.statement_interruption_marker();
				let outcome = tokio::time::timeout_at(
					tokio_instant(deadline),
					self.complete_target_in_transaction(tx, &request, deadline),
				)
				.await
				.map_err(|_| {
					interruption.mark_interrupted();
					TargetCompletionError::CompletionWaitElapsed
				})??;
				require_before_deadline(deadline, TargetCompletionError::CompletionWaitElapsed)?;
				completion.complete();
				Ok::<_, NativeUpgradeParticipantsError>(outcome)
			},
		)
		.await?;
		let route = match &result {
			TargetCompletionResult::Completed { observed, .. }
			| TargetCompletionResult::AlreadyCompleted { observed, .. } => observed.route(),
		};
		if route == InstallationStorageRoute::NativeFresh {
			self.config.installation_binding.record_native_fresh();
		}
		Ok(result)
	}

	async fn complete_target_in_transaction(
		&self,
		tx: &mut WriteTx<'_>,
		request: &TargetCompletionRequest<'_>,
		deadline: Deadline,
	) -> Result<TargetCompletionResult, NativeUpgradeParticipantsError> {
		require_before_deadline(deadline, TargetCompletionError::CompletionWaitElapsed)?;
		let finalizes_v10 = request.invocation.target().source_goal() == SourceGoal::DataRetired;
		let (pinned_gate, source_phase, mut physical) = if finalizes_v10 {
			let PgInstallationAdmissionBinding::Imported { source, .. } =
				self.config.installation_binding.as_ref()
			else {
				return Err(NativeUpgradeParticipantsError::ImportedInstallationRequired);
			};
			// Acquire the exclusive v10 protocol lock under a savepoint before exclusive native
			// control to keep canonical source-before-control lock order without racing against a
			// concurrent finalization that already dropped the v10 tables.
			let pinned_gate: Option<PinnedV10SourceGate<'_>> = source
				.gate()
				.pin_exclusive_for_retirement_if_present::<NativeUpgradeParticipantsError>(
					tx,
					request.source_lock_wait_timeout,
				)
				.await
				.map_err(|error| match error {
					NativeSourceRetirementError::InvalidSourceLockWaitTimeout => {
						TargetCompletionError::InvalidSourceLockWaitTimeout.into()
					}
					NativeSourceRetirementError::SourceLockWaitElapsed => {
						TargetCompletionError::SourceLockWaitElapsed.into()
					}
					NativeSourceRetirementError::Schema(error) => {
						TargetCompletionError::SourceSchema(error).into()
					}
					NativeSourceRetirementError::Database(error) => {
						NativeUpgradeParticipantsError::Database(error)
					}
					NativeSourceRetirementError::Protocol(error) => {
						NativeUpgradeParticipantsError::Protocol(error)
					}
					NativeSourceRetirementError::Controller(error) => error,
					NativeSourceRetirementError::RollbackFailed { rollback_error, .. } => {
						NativeUpgradeParticipantsError::Database(rollback_error)
					}
				})?;
			let control_pin_until = deadline_after_positive_wait(
				self.config.control_pin_wait_timeout,
				NativeUpgradeParticipantsError::InvalidControlPinWaitTimeout,
			)?;
			let control_interruption = tx.statement_interruption_marker();
			let physical = tokio::time::timeout_at(
				tokio_instant(control_pin_until),
				self.config
					.control_storage
					.lock_exclusive_for_participant_work(tx, self.config.conflict_attempts),
			)
			.await
			.map_err(|_| {
				control_interruption.mark_interrupted();
				NativeUpgradeParticipantsError::ControlPinWaitElapsed
			})??;
			let phase = pinned_gate.as_ref().map(PinnedV10SourceGate::phase);
			(pinned_gate, phase, physical)
		} else {
			let pin_until = deadline_after_positive_wait(
				self.config.control_pin_wait_timeout,
				NativeUpgradeParticipantsError::InvalidControlPinWaitTimeout,
			)?;
			let interruption = tx.statement_interruption_marker();
			let (source_phase, physical) =
				tokio::time::timeout_at(tokio_instant(pin_until), async {
					let phase = self
						.config
						.installation_binding
						.pin_source_if_present(tx)
						.await?;
					let physical = self
						.config
						.control_storage
						.lock_exclusive_for_participant_work(tx, self.config.conflict_attempts)
						.await?;
					Ok::<_, NativeUpgradeParticipantsError>((phase, physical))
				})
				.await
				.map_err(|_| {
					interruption.mark_interrupted();
					NativeUpgradeParticipantsError::ControlPinWaitElapsed
				})??;
			(None, source_phase, physical)
		};
		let (decoded, route, parsed_backend) =
			self.decode_control_with_registration(physical.snapshot(), source_phase)?;
		let origin = match route {
			InstallationStorageRoute::NativeFresh => UpgradeSourceOrigin::Fresh,
			_ => UpgradeSourceOrigin::Imported,
		};
		let current = decoded.into_state();
		let candidate = request.resolved.candidate();
		candidate.require_control_target(
			&current,
			&self.config.administration.declaration(),
			self.config.administration.participant_schema(),
			self.config.administration.control_component(),
		)?;
		self.config
			.installation_binding
			.check_scope_policies(current.scope_policies())?;
		if finalizes_v10
			&& route == InstallationStorageRoute::NativeFresh
			&& current.pending_upgrade().is_none()
		{
			let target = request.invocation.target();
			if !control_matches_final_target(&current, target) {
				return Err(TargetCompletionError::CompletedStateMismatch.into());
			}
			physical
				.authenticate_upgrade(&current, &request.invocation)
				.await?;
			physical.keep().await?;
			if let Some(gate) = pinned_gate {
				gate.complete_without_activation();
			}
			require_before_deadline(deadline, TargetCompletionError::CompletionWaitElapsed)?;
			let work =
				UpgradeWork::completed_v10_finalization(target.clone(), current.generation())?;
			return Ok(TargetCompletionResult::AlreadyCompleted {
				observed: NativeUpgradeObservedControl::new(NativeUpgradeObservedControlFields {
					control: current,
					route,
					backend: parsed_backend,
				}),
				work,
			});
		}
		let mut work = UpgradeWork::decode_json(
			current
				.pending_upgrade()
				.ok_or(NativeUpgradeParticipantsError::WorkAbsent)?,
		)?;
		if !work.target().matches_target(request.invocation.target())
			|| !work.target().matches_target(request.resolved.target())
		{
			return Err(UpgradeWorkError::WorkNotCurrent.into());
		}
		let expected = work.checkpoint_context();
		work.require_checkpoint_context(&current, candidate, origin, &expected)?;
		if work.status() == PgUpgradeStatus::Cancelled {
			return Err(UpgradeWorkError::TerminalWork.into());
		}
		require_source_goal(work.target().source_goal(), route)?;
		work.require_source_checkpoint_invariants(
			current.component_policies(),
			current.scope_policies(),
		)?;
		work.require_document_checkpoint_invariants(current.scope_policies())?;
		work.require_document_verification_invariants(current.scope_policies())?;
		work.require_payload_checkpoint_invariants(current.scope_policies())?;
		work.require_consumed_target_progress()
			.map_err(UpgradeWorkError::from)?;
		if let Some(scopes) = work.target().request().scope_replacements() {
			for target in scopes.policies() {
				if !current
					.scope_policies()
					.lookup(target.identity())
					.is_ok_and(|policy| policy.matches_policy(target))
				{
					return Err(TargetCompletionError::ScopeNotFinal {
						scope: target.identity().clone(),
					}
					.into());
				}
			}
		}
		self.require_control_writer(&current)?;
		let components = prepare_components(TargetComponentPreparationFields {
			current: &current,
			target: work.target(),
			code: request.resolved.code(),
			route,
		})?;
		physical
			.authenticate_upgrade(&current, &request.invocation)
			.await?;
		require_before_deadline(deadline, TargetCompletionError::CompletionWaitElapsed)?;
		if work.status() == PgUpgradeStatus::Completed {
			if current.component_policies().len() != components.len()
				|| !current.component_policies().iter().all(|policy| {
					components
						.iter()
						.any(|target| policy.matches_policy(target))
				}) {
				return Err(TargetCompletionError::CompletedStateMismatch.into());
			}
			physical.keep().await?;
			if let Some(gate) = pinned_gate {
				gate.complete_without_activation();
			}
			require_before_deadline(deadline, TargetCompletionError::CompletionWaitElapsed)?;
			return Ok(TargetCompletionResult::AlreadyCompleted {
				observed: NativeUpgradeObservedControl::new(NativeUpgradeObservedControlFields {
					control: current,
					route,
					backend: parsed_backend,
				}),
				work,
			});
		}
		let generations = work.complete_target(TargetCompletionWorkFields {
			control: &current,
			candidate,
			origin,
			expected: &expected,
			components: &components,
			scopes: current.scope_policies(),
			backend_change: if finalizes_v10 {
				TargetCompletionBackendChange::FinalizedToNativeFresh
			} else {
				TargetCompletionBackendChange::Unchanged
			},
		})?;
		let declaration = self.config.administration.declaration();
		let mut assessment = ParticipantPolicyAssessment::new(ParticipantPolicyAssessmentFields {
			administration: &declaration,
			installation_id: current.installation_id(),
			components: &components,
			scopes: current.scope_policies(),
			participant: self.config.administration.participant_schema(),
			control: self.config.administration.control_component(),
		})?;
		if finalizes_v10 {
			assessment = assessment.require_native_origin_transition();
		}
		require_before_deadline(deadline, TargetCompletionError::CompletionWaitElapsed)?;
		let inspection = physical
			.inspect_participants(ParticipantInspectionFields {
				inspector: self,
				current: &current,
				proposed: &assessment,
				budget: request.participant_budget,
			})
			.await?;
		require_before_deadline(deadline, TargetCompletionError::CompletionWaitElapsed)?;
		if inspection.coverage != ParticipantInspectionCoverage::Complete
			|| !inspection.deferred.is_empty()
		{
			return Err(TargetCompletionError::ParticipantInspection {
				summary: Box::new(inspection),
			}
			.into());
		}
		if finalizes_v10 {
			let PgInstallationAdmissionBinding::Imported { native, source, .. } =
				self.config.installation_binding.as_ref()
			else {
				return Err(NativeUpgradeParticipantsError::ImportedInstallationRequired);
			};
			let Some(pinned_gate) = pinned_gate else {
				return Err(
					crate::runtime::admission::bindings::InstallationAdmissionBindingError::SourceObservationAbsent
						.into(),
				);
			};
			physical
				.copy_v10_schema_ledger_rows_to_native(
					&current,
					native,
					source,
					self.config.conflict_attempts,
				)
				.await?;
			require_before_deadline(deadline, TargetCompletionError::CompletionWaitElapsed)?;
			physical
				.rekey_v10_leases_to_native(native, source, self.config.conflict_attempts)
				.await?;
			require_before_deadline(deadline, TargetCompletionError::CompletionWaitElapsed)?;
			let administration = declaration.bind(
				current
					.component(declaration.identifier())
					.ok_or(NativeUpgradeParticipantsError::AdministrativePolicyAbsent)?,
			)?;
			let backend =
				administration.bind_schema(self.config.administration.backend_schema().schema())?;
			let finalized = native_fresh_finalized_registration(
				&current,
				native,
				source,
				&backend,
				parsed_backend,
			)
			.map_err(|error| TargetCompletionError::Backend(Box::new(error)))?;
			let (finalized_raw, finalized_backend) = finalized.into_parts();
			let mut replacement = EffectiveControlReplacement::new(current);
			let fields = replacement.fields_mut();
			fields.component_policies = components;
			fields.generation = generations.next;
			fields.backend_registration = finalized_raw;
			fields.pending_upgrade = None;
			let updated = replacement
				.finish()
				.map_err(UpgradeCompatibilityError::from)?;
			require_before_deadline(deadline, TargetCompletionError::CompletionWaitElapsed)?;
			let now = physical.observe_time().await?;
			let encoded = self.encode_current_control(&updated, now)?;
			require_before_deadline(deadline, TargetCompletionError::CompletionWaitElapsed)?;
			physical.drop_v10_tables(source).await?;
			require_before_deadline(deadline, TargetCompletionError::CompletionWaitElapsed)?;
			physical.write(encoded).await?;
			pinned_gate.complete_without_activation();
			require_before_deadline(deadline, TargetCompletionError::CompletionWaitElapsed)?;
			return Ok(TargetCompletionResult::Completed {
				observed: NativeUpgradeObservedControl::new(NativeUpgradeObservedControlFields {
					control: updated,
					route: InstallationStorageRoute::NativeFresh,
					backend: finalized_backend,
				}),
				work,
			});
		}
		let mut replacement = EffectiveControlReplacement::new(current);
		let fields = replacement.fields_mut();
		fields.component_policies = components;
		fields.generation = generations.next;
		fields.pending_upgrade = Some(work.encode_json()?);
		let updated = replacement
			.finish()
			.map_err(UpgradeCompatibilityError::from)?;
		require_before_deadline(deadline, TargetCompletionError::CompletionWaitElapsed)?;
		let now = physical.observe_time().await?;
		let encoded = self.encode_current_control(&updated, now)?;
		require_before_deadline(deadline, TargetCompletionError::CompletionWaitElapsed)?;
		physical.write(encoded).await?;
		require_before_deadline(deadline, TargetCompletionError::CompletionWaitElapsed)?;
		Ok(TargetCompletionResult::Completed {
			observed: NativeUpgradeObservedControl::new(NativeUpgradeObservedControlFields {
				control: updated,
				route,
				backend: parsed_backend,
			}),
			work,
		})
	}
}

pub(in crate::upgrade) fn control_matches_final_target(
	control: &crate::installation::control_state::InstallationControlState,
	target: &crate::upgrade::work::CompleteUpgradeTarget,
) -> bool {
	let target_policies = target.request().policies();
	let components_match = control.component_policies().len() == target_policies.len()
		&& control.component_policies().iter().all(|policy| {
			target_policies
				.iter()
				.any(|expected| policy.matches_policy(expected))
		});
	let scopes_match = target.request().scope_replacements().is_none_or(|scopes| {
		scopes.policies().iter().all(|expected| {
			control
				.scope_policies()
				.lookup(expected.identity())
				.is_ok_and(|installed| installed.matches_policy(expected))
		})
	});
	components_match && scopes_match
}

fn require_source_goal(
	goal: SourceGoal,
	route: InstallationStorageRoute,
) -> Result<(), TargetCompletionError> {
	let satisfied = match goal {
		SourceGoal::Unchanged => true,
		SourceGoal::WritersRetired => matches!(
			route,
			InstallationStorageRoute::SourceRelocation | InstallationStorageRoute::NativeImported
		),
		SourceGoal::DataRetired => route == InstallationStorageRoute::NativeImported,
	};
	if satisfied {
		Ok(())
	} else {
		Err(TargetCompletionError::SourceGoalNotSatisfied { goal, route })
	}
}
