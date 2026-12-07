//! Only actual settled no-grant acquisition permits a completion-aware retry.

use std::sync::Arc;

use super::error::{NativeOnceManagedCause as Cause, NativeOnceManagedError};
use super::options::NativeOnceManagedOptions;
use super::result::NativeOnceReleaseAccounting;
use crate::db::WritePool;
use crate::fleet::lease::owned_driver::acquire::{
	NativeLeaseAcquireWithCheckFields, NativeLeaseCheckedAcquireError,
	NativeLeaseCheckedAcquisition,
};
use crate::fleet::lease::owned_driver::{NativeOwnedLeaseClient, close::NativeLeaseCloseObserver};
use crate::fleet::once::engine::PgNativeOnce;
use crate::fleet::once::state::NativeOnceCompletion;

pub(super) struct NativeOnceAcquireFields<'a> {
	pub(super) once: &'a Arc<PgNativeOnce>,
	pub(super) pool: &'a WritePool,
	pub(super) options: &'a NativeOnceManagedOptions,
}
pub(super) enum NativeOnceAcquisition {
	Acquired(NativeOwnedLeaseClient),
	AlreadyDone { completion: NativeOnceCompletion },
	AlreadyRunning,
}
pub(super) async fn acquire(
	fields: NativeOnceAcquireFields<'_>,
) -> Result<NativeOnceAcquisition, NativeOnceManagedError> {
	let fail = NativeOnceManagedError::new;
	if let Some(completion) = fields
		.once
		.fetch_completion(fields.pool)
		.await
		.map_err(|error| fail(Cause::Read(error)))?
	{
		return Ok(NativeOnceAcquisition::AlreadyDone { completion });
	}
	let (once, pool) = (fields.once, fields.pool);
	match once
		.lease()
		.acquire_owned_with_check(NativeLeaseAcquireWithCheckFields {
			options: &fields.options.lease,
			acquisition: fields.options.acquisition,
			deadline: None,
			after_denial: move || once.fetch_completion(pool),
		})
		.await
	{
		Ok(NativeLeaseCheckedAcquisition::Acquired(client)) => {
			Ok(NativeOnceAcquisition::Acquired(client))
		}
		Ok(NativeLeaseCheckedAcquisition::ShortCircuited {
			value: completion,
			observer,
		}) => {
			NativeOnceReleaseAccounting::observe(observer, &fields.options.close_wait).await;
			Ok(NativeOnceAcquisition::AlreadyDone { completion })
		}
		Ok(NativeLeaseCheckedAcquisition::Denied(observer)) => {
			NativeOnceReleaseAccounting::observe(observer, &fields.options.close_wait).await;
			Ok(NativeOnceAcquisition::AlreadyRunning)
		}
		Err(NativeLeaseCheckedAcquireError::Start { source, observer }) => {
			observe_optional(observer, fields.options).await;
			Err(fail(Cause::Acquire(source)))
		}
		Err(NativeLeaseCheckedAcquireError::AfterDenial { source, observer }) => {
			NativeOnceReleaseAccounting::observe(observer, &fields.options.close_wait).await;
			Err(fail(Cause::Read(source)))
		}
		Err(NativeLeaseCheckedAcquireError::Randomness { source, observer }) => {
			observe_optional(observer, fields.options).await;
			Err(fail(Cause::Randomness(source)))
		}
		Err(NativeLeaseCheckedAcquireError::LocalClockDomain { observer }) => {
			observe_optional(observer, fields.options).await;
			Err(fail(Cause::LocalClockDomain))
		}
		Err(NativeLeaseCheckedAcquireError::Deadline { .. }) => {
			unreachable!("once acquisition supplies no deadline")
		}
	}
}
async fn observe_optional(
	observer: Option<NativeLeaseCloseObserver>,
	options: &NativeOnceManagedOptions,
) {
	if let Some(observer) = observer {
		NativeOnceReleaseAccounting::observe(observer, &options.close_wait).await;
	}
}
