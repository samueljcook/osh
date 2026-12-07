//! Operator plans preserve exact dedupe occupancy under the existing whole-set snapshot.

use super::{
	BoundQueueGroup, JobId, JobLifecycle, PlanBuilder, PreparedQueueGroupOutcome, QueueGroupError,
	QueueGroupPreparation, QueueGroupSnapshot, QueueSourceRole, at_record, older_than, preparation,
};
use crate::queue::state::{
	QueueJobOperatorAction, QueueJobOperatorOutcome, QueueJobOperatorPreparation,
};

impl BoundQueueGroup<'_, '_, '_> {
	/// Deletes a completed or failed job that finished more than `retention_micros` before the
	/// snapshot's database time. Any other job is unchanged.
	pub(in crate::queue) fn prepare_delete_finished_job(
		&self,
		snapshot: &QueueGroupSnapshot<'_>,
		id: JobId,
		retention_micros: i64,
	) -> Result<QueueGroupPreparation, QueueGroupError> {
		preparation((|| {
			let Some((before, origin)) = self.read_job(snapshot, id)? else {
				return Ok(QueueGroupPreparation::Unchanged);
			};
			let finished_at = match before.job().lifecycle {
				JobLifecycle::Completed { finished_at } | JobLifecycle::Failed { finished_at } => {
					finished_at
				}
				JobLifecycle::Pending | JobLifecycle::Running(_) => {
					return Ok(QueueGroupPreparation::Unchanged);
				}
			};
			if !older_than(finished_at, snapshot.observed_at, retention_micros) {
				return Ok(QueueGroupPreparation::Unchanged);
			}
			let missing = self.missing_job_delete_identities(snapshot, &before)?;
			if !missing.is_empty() {
				return Ok(QueueGroupPreparation::RequiresReacquisition(missing));
			}
			let mut plan = PlanBuilder::new();
			self.reconcile_dedupe(snapshot, Some((&before, origin)), None, &mut plan)?;
			self.plan_job_delete(snapshot, &before, &mut plan)?;
			plan.remove_source(self.job_identity(id), origin, QueueSourceRole::Job);
			plan.finish(snapshot, PreparedQueueGroupOutcome::JobDeleted)
		})())
	}

	/// Prepares native deletions for completed or failed jobs in `ids` that finished more than
	/// `retention_micros` before `snapshot.observed_at`.
	pub(in crate::queue) fn prepare_delete_finished_jobs_batch(
		&self,
		snapshot: &QueueGroupSnapshot<'_>,
		ids: &[JobId],
		retention_micros: i64,
	) -> Result<
		(
			Vec<(
				crate::records::RecordIdentity,
				crate::records::RecordMutation,
			)>,
			u32,
		),
		QueueGroupError,
	> {
		let mut plan = PlanBuilder::new();
		let mut deleted = 0_u32;
		for &id in ids {
			let Some((before, origin)) = self.read_job(snapshot, id)? else {
				continue;
			};
			let finished_at = match before.job().lifecycle {
				JobLifecycle::Completed { finished_at } | JobLifecycle::Failed { finished_at } => {
					finished_at
				}
				JobLifecycle::Pending | JobLifecycle::Running(_) => continue,
			};
			if !older_than(finished_at, snapshot.observed_at, retention_micros) {
				continue;
			}
			self.reconcile_dedupe(snapshot, Some((&before, origin)), None, &mut plan)?;
			self.plan_job_delete(snapshot, &before, &mut plan)?;
			deleted += 1;
		}
		Ok((plan.into_actions(), deleted))
	}

	pub(in crate::queue) fn prepare_job_operator_action(
		&self,
		snapshot: &QueueGroupSnapshot<'_>,
		id: JobId,
		action: QueueJobOperatorAction,
	) -> Result<QueueGroupPreparation, QueueGroupError> {
		preparation((|| {
			let mut plan = PlanBuilder::new();
			let Some((before, origin)) = self.read_job(snapshot, id)? else {
				return plan.finish(
					snapshot,
					PreparedQueueGroupOutcome::JobOperator(QueueJobOperatorOutcome::NotFound),
				);
			};
			let prepared = self
				.job_binding(id)?
				.prepare_operator_action(before.clone(), action, snapshot.observed_at)
				.map_err(|error| at_record(self.job_identity(id), error))?;
			match prepared {
				QueueJobOperatorPreparation::StateMismatch(outcome) => {
					return plan.finish(snapshot, PreparedQueueGroupOutcome::JobOperator(outcome));
				}
				QueueJobOperatorPreparation::Delete => {
					let missing = self.missing_job_delete_identities(snapshot, &before)?;
					if !missing.is_empty() {
						return Ok(QueueGroupPreparation::RequiresReacquisition(missing));
					}
					self.reconcile_dedupe(snapshot, Some((&before, origin)), None, &mut plan)?;
					self.plan_job_delete(snapshot, &before, &mut plan)?;
				}
				QueueJobOperatorPreparation::Write(after) => {
					self.reconcile_dedupe(
						snapshot,
						Some((&before, origin)),
						Some(&after),
						&mut plan,
					)?;
					self.plan_job_write(snapshot, &after, &mut plan)?;
				}
			}
			plan.remove_source(self.job_identity(id), origin, QueueSourceRole::Job);
			plan.finish(
				snapshot,
				PreparedQueueGroupOutcome::JobOperator(QueueJobOperatorOutcome::Applied),
			)
		})())
	}
}
