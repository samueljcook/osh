//! Acquisition of an owned lease in one attempt or by waiting until the lease is acquired.

use std::convert::Infallible;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use tokio::time::{Instant, sleep_until};

use super::close::NativeLeaseCloseObserver;
use super::denial::NativeLeaseOwnedStart;
use super::options::{NativeLeaseAcquisitionChoice, NativeLeaseOwnerOptions};
use super::{NativeLeaseDriverError, NativeLeaseOwnedStartFields, NativeOwnedLeaseClient};
use crate::fleet::RandomnessError;
use crate::fleet::generate_jittered_acquire_retry_delay;
use crate::fleet::lease::PgNativeLease;

pub(crate) struct NativeLeaseAcquireFields<'a> {
	pub(crate) options: &'a NativeLeaseOwnerOptions,
	pub(crate) acquisition: NativeLeaseAcquisitionChoice,
}

pub(crate) struct NativeLeaseAcquireWithCheckFields<'a, AfterDenial> {
	pub(crate) options: &'a NativeLeaseOwnerOptions,
	pub(crate) acquisition: NativeLeaseAcquisitionChoice,
	pub(crate) deadline: Option<Instant>,
	pub(crate) after_denial: AfterDenial,
}

pub(crate) enum NativeLeaseAcquisition {
	Acquired(NativeOwnedLeaseClient),
	/// Another holder held the lease, and the choice was one attempt. The observer belongs to
	/// the denied attempt's driver.
	Denied(NativeLeaseCloseObserver),
}

pub(crate) enum NativeLeaseCheckedAcquisition<V> {
	Acquired(NativeOwnedLeaseClient),
	/// The post-denial check produced a terminal value and ended the wait.
	ShortCircuited {
		value: V,
		observer: NativeLeaseCloseObserver,
	},
	/// Another holder held the lease, and the choice was one attempt.
	Denied(NativeLeaseCloseObserver),
}

pub(crate) enum NativeLeaseAcquireError {
	Start {
		source: Arc<NativeLeaseDriverError>,
		observer: Option<NativeLeaseCloseObserver>,
	},
	Randomness(RandomnessError),
	LocalClockDomain,
}

pub(crate) enum NativeLeaseCheckedAcquireError<E> {
	Start {
		source: Arc<NativeLeaseDriverError>,
		observer: Option<NativeLeaseCloseObserver>,
	},
	AfterDenial {
		source: E,
		observer: NativeLeaseCloseObserver,
	},
	Deadline {
		observer: Option<NativeLeaseCloseObserver>,
	},
	Randomness {
		source: RandomnessError,
		observer: Option<NativeLeaseCloseObserver>,
	},
	LocalClockDomain {
		observer: Option<NativeLeaseCloseObserver>,
	},
}

impl PgNativeLease {
	/// Acquires the lease for owned work. A waiting choice retries after each settled denial
	/// with a jittered delay that doubles up to the policy's maximum.
	pub(crate) async fn acquire_owned(
		&self,
		fields: NativeLeaseAcquireFields<'_>,
	) -> Result<NativeLeaseAcquisition, NativeLeaseAcquireError> {
		match self
			.acquire_owned_with_check(NativeLeaseAcquireWithCheckFields {
				options: fields.options,
				acquisition: fields.acquisition,
				deadline: None,
				after_denial: || async { Ok::<Option<Infallible>, Infallible>(None) },
			})
			.await
		{
			Ok(NativeLeaseCheckedAcquisition::Acquired(client)) => {
				Ok(NativeLeaseAcquisition::Acquired(client))
			}
			Ok(NativeLeaseCheckedAcquisition::Denied(observer)) => {
				Ok(NativeLeaseAcquisition::Denied(observer))
			}
			Ok(NativeLeaseCheckedAcquisition::ShortCircuited { value, .. }) => match value {},
			Err(NativeLeaseCheckedAcquireError::Start { source, observer }) => {
				Err(NativeLeaseAcquireError::Start { source, observer })
			}
			Err(NativeLeaseCheckedAcquireError::Randomness { source, .. }) => {
				Err(NativeLeaseAcquireError::Randomness(source))
			}
			Err(NativeLeaseCheckedAcquireError::LocalClockDomain { .. }) => {
				Err(NativeLeaseAcquireError::LocalClockDomain)
			}
			Err(NativeLeaseCheckedAcquireError::AfterDenial { source, .. }) => match source {},
			Err(NativeLeaseCheckedAcquireError::Deadline { .. }) => {
				unreachable!("acquire_owned supplies no deadline")
			}
		}
	}

	/// Acquires the lease with an optional absolute deadline and a post-denial check.
	///
	/// Using a closure returning a future rather than an async closure keeps callers' futures
	/// `Send` whenever the check future is `Send`.
	pub(crate) async fn acquire_owned_with_check<V, E, AfterDenial, AfterDenialFuture>(
		&self,
		mut fields: NativeLeaseAcquireWithCheckFields<'_, AfterDenial>,
	) -> Result<NativeLeaseCheckedAcquisition<V>, NativeLeaseCheckedAcquireError<E>>
	where
		AfterDenial: FnMut() -> AfterDenialFuture,
		AfterDenialFuture: Future<Output = Result<Option<V>, E>>,
	{
		let mut last_denial = None;
		let mut retry_interval = match fields.acquisition {
			NativeLeaseAcquisitionChoice::TryOnce => Duration::ZERO,
			NativeLeaseAcquisitionChoice::Waiting(policy) => policy.acquire_retry_interval,
		};
		loop {
			if let Some(deadline) = fields.deadline
				&& Instant::now() >= deadline
			{
				return Err(NativeLeaseCheckedAcquireError::Deadline {
					observer: last_denial,
				});
			}
			let observer = match self
				.start_owned(NativeLeaseOwnedStartFields {
					options: fields.options.clone(),
					delivery_deadline: fields.deadline,
				})
				.await
			{
				Ok(NativeLeaseOwnedStart::Acquired(client)) => {
					return Ok(NativeLeaseCheckedAcquisition::Acquired(client));
				}
				Ok(NativeLeaseOwnedStart::Denied(denial)) => denial.close_observer(),
				Err(failure) => {
					return Err(NativeLeaseCheckedAcquireError::Start {
						source: failure.source,
						observer: failure.observer,
					});
				}
			};
			match (fields.after_denial)().await {
				Ok(Some(value)) => {
					return Ok(NativeLeaseCheckedAcquisition::ShortCircuited { value, observer });
				}
				Ok(None) => {}
				Err(source) => {
					return Err(NativeLeaseCheckedAcquireError::AfterDenial { source, observer });
				}
			}
			let NativeLeaseAcquisitionChoice::Waiting(policy) = fields.acquisition else {
				return Ok(NativeLeaseCheckedAcquisition::Denied(observer));
			};
			last_denial = Some(observer);
			let delay =
				generate_jittered_acquire_retry_delay(retry_interval).map_err(|source| {
					NativeLeaseCheckedAcquireError::Randomness {
						source,
						observer: last_denial.clone(),
					}
				})?;
			let retry_at = Instant::now().checked_add(delay).ok_or_else(|| {
				NativeLeaseCheckedAcquireError::LocalClockDomain {
					observer: last_denial.clone(),
				}
			})?;
			let wake_at = match fields.deadline {
				Some(deadline) => retry_at.min(deadline),
				None => retry_at,
			};
			sleep_until(wake_at).await;
			retry_interval = retry_interval
				.saturating_mul(2)
				.min(policy.max_acquire_retry_interval);
		}
	}
}
