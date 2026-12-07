//! Only a settled no-grant start permits another attempt within one absolute deadline. Each
//! retry delay is jittered and doubles up to the waiting policy's maximum. After each denial,
//! the fetch reads the entry again so that a value that another holder stored ends the wait.

use crate::fleet::RandomnessError;
use crate::fleet::lease::PgNativeLease;
use crate::fleet::lease::owned_driver::acquire::{
	NativeLeaseAcquireWithCheckFields, NativeLeaseCheckedAcquireError,
	NativeLeaseCheckedAcquisition,
};
use crate::fleet::lease::owned_driver::options::{
	NativeLeaseAcquisitionChoice, NativeLeaseOwnerOptions, NativeLeaseWaitingPolicy,
};
use crate::fleet::lease::owned_driver::{
	NativeLeaseDriverError, NativeOwnedLeaseClient, close::NativeLeaseCloseObserver,
};
use std::{fmt, future::Future, sync::Arc};
use tokio::time::Instant;

pub(super) struct CacheAcquireFields<'a, ReadFresh> {
	pub(super) lease: &'a PgNativeLease,
	pub(super) options: &'a NativeLeaseOwnerOptions,
	pub(super) deadline: Instant,
	pub(super) waiting: NativeLeaseWaitingPolicy,
	pub(super) read_fresh: ReadFresh,
}
pub(super) enum CacheAcquisition<V> {
	Acquired(NativeOwnedLeaseClient),
	/// Another holder stored a fresh value while this fetch waited.
	Fresh {
		value: V,
		observer: NativeLeaseCloseObserver,
	},
}
pub(super) enum CacheAcquireError<E> {
	Acquire(CacheAcquireFailure),
	Read {
		source: E,
		observer: NativeLeaseCloseObserver,
	},
}
#[derive(Debug)]
pub(crate) enum NativeCacheAcquireCauseError {
	Deadline,
	LocalClockDomain,
	Randomness(RandomnessError),
	Lease(Arc<NativeLeaseDriverError>),
}
pub(super) struct CacheAcquireFailure {
	pub(super) source: NativeCacheAcquireCauseError,
	pub(super) observer: Option<NativeLeaseCloseObserver>,
}
// The future of a fetch is `Send` whenever the read's future is, because `read_fresh` is a
// closure that returns a future and not an async closure: rustc cannot prove that the futures of
// an async closure that captures references are `Send` for every lifetime.
pub(super) async fn acquire<V, E, ReadFresh, ReadFuture>(
	fields: CacheAcquireFields<'_, ReadFresh>,
) -> Result<CacheAcquisition<V>, CacheAcquireError<E>>
where
	ReadFresh: FnMut() -> ReadFuture,
	ReadFuture: Future<Output = Result<Option<V>, E>>,
{
	match fields
		.lease
		.acquire_owned_with_check(NativeLeaseAcquireWithCheckFields {
			options: fields.options,
			acquisition: NativeLeaseAcquisitionChoice::Waiting(fields.waiting),
			deadline: Some(fields.deadline),
			after_denial: fields.read_fresh,
		})
		.await
	{
		Ok(NativeLeaseCheckedAcquisition::Acquired(client)) => {
			Ok(CacheAcquisition::Acquired(client))
		}
		Ok(NativeLeaseCheckedAcquisition::ShortCircuited { value, observer }) => {
			Ok(CacheAcquisition::Fresh { value, observer })
		}
		Ok(NativeLeaseCheckedAcquisition::Denied(_)) => {
			unreachable!("cache acquisition always uses Waiting")
		}
		Err(NativeLeaseCheckedAcquireError::AfterDenial { source, observer }) => {
			Err(CacheAcquireError::Read { source, observer })
		}
		Err(NativeLeaseCheckedAcquireError::Deadline { observer }) => {
			Err(CacheAcquireError::Acquire(CacheAcquireFailure {
				source: NativeCacheAcquireCauseError::Deadline,
				observer,
			}))
		}
		Err(NativeLeaseCheckedAcquireError::Start { source, observer }) => {
			Err(CacheAcquireError::Acquire(CacheAcquireFailure {
				source: NativeCacheAcquireCauseError::Lease(source),
				observer,
			}))
		}
		Err(NativeLeaseCheckedAcquireError::Randomness { source, observer }) => {
			Err(CacheAcquireError::Acquire(CacheAcquireFailure {
				source: NativeCacheAcquireCauseError::Randomness(source),
				observer,
			}))
		}
		Err(NativeLeaseCheckedAcquireError::LocalClockDomain { observer }) => {
			Err(CacheAcquireError::Acquire(CacheAcquireFailure {
				source: NativeCacheAcquireCauseError::LocalClockDomain,
				observer,
			}))
		}
	}
}
impl fmt::Display for NativeCacheAcquireCauseError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str("Cache computation Lease acquisition did not deliver authority")
	}
}
impl std::error::Error for NativeCacheAcquireCauseError {
	fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
		match self {
			Self::Lease(source) => Some(source.as_ref()),
			Self::Randomness(source) => Some(source),
			Self::Deadline | Self::LocalClockDomain => None,
		}
	}
}
