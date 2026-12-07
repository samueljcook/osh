//! Closed cause recursion classifies primary native throttler failures without extra allocations.

use super::PgThrottlerErrorKind as Kind;
use crate::db::DatabaseError;
use crate::fleet::throttler::engine::{
	NativeThrottlerCancellationReason as Reason, NativeThrottlerError as Native,
	NativeThrottlerPointError as Point,
};
use crate::runtime::local_admission::RuntimeAdmissionError;
use crate::runtime::throttler::NativeRuntimeThrottlerHandleError as ConstructionError;

pub(super) fn construction_kind(error: &ConstructionError) -> Kind {
	match error {
		ConstructionError::ScopeCode(_) | ConstructionError::WrongFamily { .. } => Kind::Scope,
		ConstructionError::Throttler(error) => native_kind(error),
	}
}

pub(super) fn native_kind(error: &Native) -> Kind {
	match error {
		Native::Record { source, .. } => native_kind(source),
		Native::PhysicalSettlementFailed {
			operation_error, ..
		}
		| Native::RollbackFailed {
			operation_error, ..
		} => native_kind(operation_error),
		Native::DiagnosticRetention {
			operation_error, ..
		} => native_kind(operation_error),
		Native::Preparation(_)
		| Native::PreparationCleanup { .. }
		| Native::PointPreparationCleanup { .. } => Kind::Scope,
		Native::Admission(_) | Native::Protocol(_) => Kind::Admission,
		Native::Local(
			RuntimeAdmissionError::Stopped { .. } | RuntimeAdmissionError::LifetimeFinished,
		)
		| Native::AcquisitionCancelled {
			reason: Reason::RuntimeStopped,
		} => Kind::RuntimeStopped,
		Native::InvalidProbeHeartbeatPolicy => Kind::InvalidProbeHeartbeat,
		Native::InvalidRateLimitCost => Kind::InvalidRateLimitCost,
		Native::InvalidTiming => Kind::InvalidTiming,
		Native::ProtectedTimeout => Kind::Timeout,
		Native::GroupRejected(_) | Native::Group(_) | Native::Mutation(_) | Native::Storage(_) => {
			Kind::State
		}
		Native::Database(_) => Kind::Database,
		Native::Local(_)
		| Native::AcquisitionCancelled {
			reason: Reason::ClientClosed,
		}
		| Native::DeliveryRejected
		| Native::DriverClosed
		| Native::ProbeExtensionLost
		| Native::OperationState
		| Native::EndingPending => Kind::Internal,
	}
}

pub(super) fn point_kind(error: &Point) -> Kind {
	match error {
		Point::Record { source, .. } => point_kind(source),
		Point::RollbackFailed {
			operation_error, ..
		} => point_kind(operation_error),
		Point::Scope(_) => Kind::Scope,
		Point::Admission(_) | Point::Protocol(_) => Kind::Admission,
		Point::CircuitAbsent | Point::State(_) | Point::Storage(_) => Kind::State,
		Point::Database(_) => Kind::Database,
	}
}

pub(super) fn native_database_error(error: &Native) -> Option<&DatabaseError> {
	match error {
		Native::Record { source, .. } => native_database_error(source),
		Native::Admission(e) => e.database_error(),
		Native::Group(e)
		| Native::PreparationCleanup {
			cleanup_error: e, ..
		} => e.database_error(),
		Native::Storage(e)
		| Native::PointPreparationCleanup {
			cleanup_error: e, ..
		} => e.database_error(),
		Native::Database(e) => Some(e),
		Native::PhysicalSettlementFailed {
			operation_error,
			settlement_error,
		} => native_database_error(operation_error)
			.or_else(|| native_database_error(settlement_error)),
		Native::DiagnosticRetention {
			operation_error, ..
		} => native_database_error(operation_error),
		Native::RollbackFailed {
			operation_error,
			rollback_error,
		} => native_database_error(operation_error).or(Some(rollback_error)),
		_ => None,
	}
}

pub(super) fn point_database_error(error: &Point) -> Option<&DatabaseError> {
	match error {
		Point::Record { source, .. } => point_database_error(source),
		Point::Admission(e) => e.database_error(),
		Point::Storage(e) => e.database_error(),
		Point::Database(e) => Some(e),
		Point::RollbackFailed {
			operation_error,
			rollback_error,
		} => point_database_error(operation_error).or(Some(rollback_error)),
		Point::CircuitAbsent | Point::Scope(_) | Point::State(_) | Point::Protocol(_) => None,
	}
}
