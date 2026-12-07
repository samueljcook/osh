//! Explicit retry policy for exact accounting attempts; pending physical proof is not a failure count.

use super::{Duration, HolderId, ThrottlerSettings, ThrottlerTimingError};
use crate::fleet::resource_driver::ResourceAccountingTiming;
use std::num::NonZeroUsize;

/// Explicit retry cadence and failure budgets for managed Throttler accounting.
pub(crate) struct ThrottlerDriverTimingFields {
	/// The positive cadence between pending physical proof attempts.
	pub physical_proof_retry_interval: Duration,
	/// The positive cadence between exact cleanup attempts.
	pub cleanup_retry_interval: Duration,
	/// The consecutive exact-cleanup failure budget.
	pub max_consecutive_cleanup_failures: NonZeroUsize,
	/// The positive cadence between exact task-outcome reconciliation attempts.
	pub outcome_retry_interval: Duration,
	/// The consecutive task-outcome reconciliation failure budget.
	pub max_consecutive_outcome_failures: NonZeroUsize,
}
/// Parsed accounting retry policy; pending physical proof does not consume a failure budget.
#[derive(Clone, Copy)]
pub(crate) struct ThrottlerDriverTiming {
	inner: ResourceAccountingTiming,
}
impl ThrottlerDriverTiming {
	/// Checks positive retry intervals and retains the explicit nonzero budgets.
	pub fn new(fields: ThrottlerDriverTimingFields) -> Result<Self, ThrottlerTimingError> {
		let inner = ResourceAccountingTiming::new(
			fields.physical_proof_retry_interval,
			fields.cleanup_retry_interval,
			fields.max_consecutive_cleanup_failures,
			fields.outcome_retry_interval,
			fields.max_consecutive_outcome_failures,
		)
		.ok_or(ThrottlerTimingError)?;
		Ok(Self { inner })
	}

	pub(super) fn physical_proof_retry_interval(&self) -> Duration {
		self.inner.physical_proof_retry_interval
	}
	pub(super) fn cleanup_retry_interval(&self) -> Duration {
		self.inner.cleanup_retry_interval
	}
	pub(super) fn max_consecutive_cleanup_failures(&self) -> NonZeroUsize {
		self.inner.max_consecutive_cleanup_failures
	}
	pub(super) fn outcome_retry_interval(&self) -> Duration {
		self.inner.reconciliation_retry_interval
	}
	pub(super) fn max_consecutive_outcome_failures(&self) -> NonZeroUsize {
		self.inner.max_consecutive_reconciliation_failures
	}
}

/// Business cadence is explicit and checked against the actual handle profile.
#[derive(Clone, Copy)]
pub(crate) struct NativeThrottlerProbeHeartbeatPolicyFields {
	pub(crate) interval: Duration,
	pub(crate) max_consecutive_failures: NonZeroUsize,
}
pub(crate) struct NativeThrottlerStartOptionsFields {
	pub(crate) rate_limit_cost: std::num::NonZeroU32,
	pub(crate) holder: Option<HolderId>,
	pub(crate) probe_heartbeat: Option<NativeThrottlerProbeHeartbeatPolicyFields>,
}
#[derive(Clone, Copy)]
pub(super) struct NativeThrottlerProbeHeartbeatPolicy {
	pub(super) interval: Duration,
	pub(super) max_consecutive_failures: NonZeroUsize,
}
/// Parsed profile association is not acquisition or extension authority.
pub(crate) struct NativeThrottlerStartOptions {
	pub(super) rate_limit_cost: std::num::NonZeroU32,
	pub(super) holder: Option<HolderId>,
	pub(super) settings: ThrottlerSettings,
	pub(super) probe_heartbeat: Option<NativeThrottlerProbeHeartbeatPolicy>,
}
