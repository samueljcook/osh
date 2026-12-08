//! Validated fixed retry interval for waiting Semaphore and Throttler acquisitions.

use std::error::Error;
use std::fmt;
use std::time::Duration;

/// A validated positive fixed delay between waiting acquisition attempts for
/// [`PgSemaphore`](crate::fleet::PgSemaphore) and [`PgThrottler`](crate::fleet::PgThrottler).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PgAcquireRetryInterval {
	duration: Duration,
}

impl PgAcquireRetryInterval {
	/// Validates that `duration` is positive and within the local monotonic clock domain.
	pub fn new(duration: Duration) -> Result<Self, PgAcquireRetryIntervalError> {
		if duration.is_zero() {
			return Err(PgAcquireRetryIntervalError(
				AcquireRetryIntervalCause::IsZero,
			));
		}
		if primitives_rs::time::Deadline::new_after(duration).is_err() {
			return Err(PgAcquireRetryIntervalError(
				AcquireRetryIntervalCause::LocalClockDomain,
			));
		}
		Ok(Self { duration })
	}

	/// The validated retry interval as a [`Duration`].
	pub const fn as_duration(self) -> Duration {
		self.duration
	}
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AcquireRetryIntervalCause {
	IsZero,
	LocalClockDomain,
}

/// An invalid [`PgAcquireRetryInterval`].
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct PgAcquireRetryIntervalError(AcquireRetryIntervalCause);

impl fmt::Display for PgAcquireRetryIntervalError {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self.0 {
			AcquireRetryIntervalCause::IsZero => {
				formatter.write_str("acquire retry interval must be positive")
			}
			AcquireRetryIntervalCause::LocalClockDomain => formatter
				.write_str("acquire retry interval exceeds the local monotonic clock domain"),
		}
	}
}

impl fmt::Debug for PgAcquireRetryIntervalError {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(formatter, "PgAcquireRetryIntervalError: {self}")
	}
}

impl Error for PgAcquireRetryIntervalError {}
