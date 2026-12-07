//! Fixed private attempt boundaries and pure whole-set progress shared by storage owners.
//!
//! Each owner acquires its mutation token before the first boundary await and completes it
//! only after its entire operation is known restored or applied and released.

use std::collections::BTreeSet;
use std::num::{NonZeroU32, NonZeroUsize};

use super::{
	DatabaseError, DatabaseOperationKind, StateStorageError, WriteTx, owned_portable_query,
};
use crate::records::InvalidGroupMutationError;

use crate::contract::constants::{
	DB_STATE_STORAGE_GROUP_ATTEMPT_CREATE_LABEL, DB_STATE_STORAGE_GROUP_ATTEMPT_RELEASE_LABEL,
	DB_STATE_STORAGE_GROUP_ATTEMPT_RESTORE_AND_RELEASE_LABEL,
	RECORD_GROUP_ATTEMPT_CREATE_SAVEPOINT_SQL as CREATE_ATTEMPT_SQL,
	RECORD_GROUP_ATTEMPT_RELEASE_SAVEPOINT_SQL as RELEASE_ATTEMPT_SQL,
	RECORD_GROUP_ATTEMPT_RESTORE_SAVEPOINT_SQL as RESTORE_ATTEMPT_SQL,
};

/// Explicit materialization and acquisition budgets; database waits remain interruptible.
#[derive(Clone, Copy)]
pub struct PgRecordGroupAttemptBudget {
	pub conflict_attempts: NonZeroU32,
	pub identity_count: NonZeroUsize,
	pub whole_set_attempts: NonZeroU32,
}

#[derive(Debug, thiserror::Error)]
pub enum GroupAttemptRejectionError {
	#[error("native group identity count exceeds the configured budget")]
	IdentityBudgetExhausted,
	#[error("native group whole-set acquisition exceeds the configured budget")]
	AttemptBudgetExhausted,
	#[error("native group reacquisition requires at least one new identity")]
	NoNewIdentity,
}

#[derive(Clone, Copy, Debug)]
pub enum GroupAttemptBoundaryPhase {
	Create,
	RestoreAndRelease,
	Release,
}
impl GroupAttemptBoundaryPhase {
	fn statement(self) -> &'static str {
		match self {
			Self::Create => CREATE_ATTEMPT_SQL,
			Self::RestoreAndRelease => RESTORE_ATTEMPT_SQL,
			Self::Release => RELEASE_ATTEMPT_SQL,
		}
	}
	fn operation(self) -> &'static str {
		match self {
			Self::Create => DB_STATE_STORAGE_GROUP_ATTEMPT_CREATE_LABEL,
			Self::RestoreAndRelease => DB_STATE_STORAGE_GROUP_ATTEMPT_RESTORE_AND_RELEASE_LABEL,
			Self::Release => DB_STATE_STORAGE_GROUP_ATTEMPT_RELEASE_LABEL,
		}
	}
}

#[derive(Debug, thiserror::Error)]
pub enum GroupAttemptError {
	#[error("native group storage work failed")]
	Storage(#[from] StateStorageError),
	#[error("native group attempt boundary failed during {phase:?}")]
	Boundary {
		phase: GroupAttemptBoundaryPhase,
		#[source]
		error: DatabaseError,
	},
	#[error("native group plan was rejected and attempt restoration failed")]
	RejectionCleanup {
		rejection_error: InvalidGroupMutationError,
		#[source]
		cleanup_error: Box<Self>,
	},
	#[error("native group reacquisition was rejected and attempt restoration failed")]
	ReacquisitionCleanup {
		rejection_error: GroupAttemptRejectionError,
		#[source]
		cleanup_error: Box<Self>,
	},
}

impl GroupAttemptError {
	pub fn database_error(&self) -> Option<&DatabaseError> {
		match self {
			Self::Storage(error) => error.database_error(),
			Self::Boundary { error, .. } => Some(error),
			Self::RejectionCleanup {
				cleanup_error: cleanup,
				..
			}
			| Self::ReacquisitionCleanup {
				cleanup_error: cleanup,
				..
			} => cleanup.database_error(),
		}
	}
	pub fn involves_database_failure(&self) -> bool {
		self.database_error().is_some()
	}
	pub fn commit_outcome_is_unknown(&self) -> bool {
		self.database_error()
			.is_some_and(DatabaseError::commit_outcome_is_unknown)
	}
}

pub async fn execute_boundary(
	tx: &mut WriteTx<'_>,
	phase: GroupAttemptBoundaryPhase,
) -> Result<(), GroupAttemptError> {
	let operation = phase.operation();
	let statement = phase.statement();
	tx.record_database_operation(DatabaseOperationKind::Execute, operation, Some(statement));
	owned_portable_query(statement)
		.execute(tx.inner.as_mut())
		.await
		.map(|_| ())
		.map_err(|error| GroupAttemptError::Boundary {
			phase,
			error: error.with_operation_label(operation),
		})
}

/// This state counts complete acquisitions, including the initial discovery set.
pub struct RecordAttemptProgress<I> {
	budget: PgRecordGroupAttemptBudget,
	attempts: u32,
	identities: BTreeSet<I>,
}
impl<I: Ord> RecordAttemptProgress<I> {
	pub fn new(
		identities: BTreeSet<I>,
		budget: PgRecordGroupAttemptBudget,
	) -> Result<Self, GroupAttemptRejectionError> {
		if identities.len() > budget.identity_count.get() {
			return Err(GroupAttemptRejectionError::IdentityBudgetExhausted);
		}
		Ok(Self {
			budget,
			attempts: 1,
			identities,
		})
	}
	pub fn identities(&self) -> &BTreeSet<I> {
		&self.identities
	}
	pub fn conflict_attempts(&self) -> NonZeroU32 {
		self.budget.conflict_attempts
	}

	/// The pure rejection is fixed before restoration and retained if cleanup fails.
	pub async fn restore_and_advance(
		&mut self,
		tx: &mut WriteTx<'_>,
		required: BTreeSet<I>,
	) -> Result<Result<(), GroupAttemptRejectionError>, GroupAttemptError> {
		let old_count = self.identities.len();
		self.identities.extend(required);
		let rejection = if self.identities.len() == old_count {
			Some(GroupAttemptRejectionError::NoNewIdentity)
		} else if self.identities.len() > self.budget.identity_count.get() {
			Some(GroupAttemptRejectionError::IdentityBudgetExhausted)
		} else if self.attempts >= self.budget.whole_set_attempts.get() {
			Some(GroupAttemptRejectionError::AttemptBudgetExhausted)
		} else {
			None
		};
		if let Err(cleanup) =
			execute_boundary(tx, GroupAttemptBoundaryPhase::RestoreAndRelease).await
		{
			return Err(match rejection {
				Some(rejection) => GroupAttemptError::ReacquisitionCleanup {
					rejection_error: rejection,
					cleanup_error: Box::new(cleanup),
				},
				None => cleanup,
			});
		}
		if let Some(rejection) = rejection {
			return Ok(Err(rejection));
		}
		self.attempts += 1;
		execute_boundary(tx, GroupAttemptBoundaryPhase::Create).await?;
		Ok(Ok(()))
	}
}
