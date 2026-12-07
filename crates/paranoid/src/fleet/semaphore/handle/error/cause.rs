//! Closed native cause recursion preserves operation precedence over independent failures.

use super::PgSemaphoreErrorKind as Kind;
use crate::db::DatabaseError;
use crate::fleet::semaphore::engine::{
	NativeSemaphoreCancellationReason as Reason, NativeSemaphoreError as Native,
};
use crate::fleet::semaphore::state::SemaphoreStateError;
use crate::runtime::local_admission::RuntimeAdmissionError;

fn primary(error: &Native) -> &Native {
	match error {
		Native::Record { source, .. } => primary(source),
		Native::PreparationCleanup {
			preparation_error, ..
		} => primary(preparation_error),
		Native::PhysicalSettlementFailed {
			operation_error, ..
		}
		| Native::RollbackFailed {
			operation_error, ..
		} => primary(operation_error),
		Native::DiagnosticRetention {
			operation_error, ..
		} => primary(operation_error),
		_ => error,
	}
}

pub(super) fn kind(error: &Native) -> Kind {
	if crate::db::TransactionFailure::involves_database_failure(error) {
		return Kind::Database;
	}
	match primary(error) {
		Native::Local(
			RuntimeAdmissionError::Stopped { .. } | RuntimeAdmissionError::LifetimeFinished,
		)
		| Native::AcquisitionCancelled {
			reason: Reason::RuntimeStopped(_),
		} => Kind::RuntimeStopped,
		Native::InvalidTiming => Kind::InvalidTiming,
		Native::ProtectedTimeout => Kind::Timeout,
		Native::RegisteredAdmission(_) | Native::Admission(_) | Native::Protocol(_) => {
			Kind::Admission
		}
		Native::Scope(_) => Kind::Scope,
		Native::State(SemaphoreStateError::SettingsMismatch) => Kind::SettingsMismatch,
		Native::State(_) | Native::Storage(_) => Kind::State,
		Native::Database(_) => Kind::Database,
		Native::Local(_)
		| Native::AcquisitionCancelled {
			reason: Reason::ClientClosed,
		}
		| Native::DeliveryRejected
		| Native::DriverClosed
		| Native::OperationState
		| Native::EndingPending => Kind::Internal,
		Native::Record { .. }
		| Native::PreparationCleanup { .. }
		| Native::PhysicalSettlementFailed { .. }
		| Native::DiagnosticRetention { .. }
		| Native::RollbackFailed { .. } => {
			unreachable!("primary cause recursion removes only aggregate contexts")
		}
	}
}

pub(super) fn database_error(error: &Native) -> Option<&DatabaseError> {
	match error {
		Native::RegisteredAdmission(e) => e.database_error(),
		Native::Admission(e) => e.database_error(),
		Native::Storage(e) => e.database_error(),
		Native::Database(e) => Some(e),
		Native::Record { source, .. } => database_error(source),
		Native::PreparationCleanup {
			preparation_error,
			cleanup_error,
		} => database_error(preparation_error).or_else(|| cleanup_error.database_error()),
		Native::PhysicalSettlementFailed {
			operation_error,
			settlement_error,
		} => database_error(operation_error).or_else(|| database_error(settlement_error)),
		Native::DiagnosticRetention {
			operation_error, ..
		} => database_error(operation_error),
		Native::RollbackFailed {
			operation_error,
			rollback_error,
		} => database_error(operation_error).or(Some(rollback_error)),
		_ => None,
	}
}
