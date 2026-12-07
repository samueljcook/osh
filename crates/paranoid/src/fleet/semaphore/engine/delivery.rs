//! Unique acknowledged delivery and caller-owned effects with independent release accounting.

use super::driver::{DriverShared, NativeSemaphoreAccountingObservation, NativeSemaphoreObserver};
use super::{Arc, NativeSemaphoreError};
use crate::fleet::SemaphoreClaimSnapshot;
use crate::fleet::resource_driver::{
	CallerReceive, PendingDelivery, ResourceDriverShared, SupportedCallerFuture,
};
use crate::runtime::local_admission::semaphore_work::RuntimeSemaphoreCallerWorkPermit;
use std::future::Future;
use tokio::sync::oneshot;

pub(super) type InitialDelivery =
	crate::fleet::resource_driver::InitialDelivery<DriverShared, NativeSemaphoreStartResult>;
pub(super) type CallerDelivery = crate::fleet::resource_driver::CallerDelivery<DriverShared>;

impl ResourceDriverShared for DriverShared {
	type Error = NativeSemaphoreError;

	fn close(&self) {
		DriverShared::close(self);
	}

	fn driver_closed_error() -> Arc<Self::Error> {
		Arc::new(NativeSemaphoreError::DriverClosed)
	}

	fn accept_initial(&self) -> Result<(), Arc<Self::Error>> {
		DriverShared::accept_initial(self)
	}
}

pub(crate) enum NativeSemaphoreStartResult {
	Acquired(NativeSemaphoreClient),
	Unavailable,
}

/// Both receiver and queued response retain closure until actual acknowledgment.
pub(crate) struct NativeSemaphorePendingDelivery(
	PendingDelivery<DriverShared, NativeSemaphoreStartResult>,
);

impl NativeSemaphorePendingDelivery {
	pub(super) fn new(
		receiver: oneshot::Receiver<InitialDelivery>,
		shared: Arc<DriverShared>,
	) -> Self {
		Self(PendingDelivery::new(receiver, shared))
	}

	pub(crate) async fn receive(
		self,
	) -> Result<NativeSemaphoreStartResult, Arc<NativeSemaphoreError>> {
		self.0
			.receive(|result| matches!(result, NativeSemaphoreStartResult::Acquired(_)))
			.await
	}
}

/// The unique client contains no claim, capability or free cleanup target.
pub(crate) struct NativeSemaphoreClient {
	shared: Arc<DriverShared>,
}
impl NativeSemaphoreClient {
	pub(super) fn new(shared: Arc<DriverShared>) -> Self {
		Self { shared }
	}
	pub(crate) fn observer(&self) -> NativeSemaphoreObserver {
		NativeSemaphoreObserver(Arc::clone(&self.shared))
	}
	/// Invokes one callback after actual caller admission without spawning or restricting its
	/// future.
	pub(crate) async fn run_task<TaskFn, F, T, E>(
		self,
		task_fn: TaskFn,
	) -> Result<NativeSemaphoreTaskResult<T, E>, Arc<NativeSemaphoreError>>
	where
		TaskFn: FnOnce(NativeSemaphoreCallerCtx) -> F,
		F: Future<Output = Result<T, E>>,
	{
		let (sender, receiver) = oneshot::channel();
		self.shared.request_caller(sender)?;
		let (permit, claim) = CallerReceive::new(receiver, Arc::clone(&self.shared))
			.receive_and_accept(|| self.shared.accept_caller())
			.await?;
		let observer = self.observer();
		let task = CallerTask {
			shared: Arc::clone(&self.shared),
			_permit: permit,
		};
		let future = task_fn(NativeSemaphoreCallerCtx {
			claim,
			observer: observer.clone(),
		});
		let mut work = SupportedCallerFuture {
			future: Box::pin(future),
			task,
		};
		let output = (&mut work).await;
		let SupportedCallerFuture { future, task } = work;
		drop(future);
		let local = observer.snapshot();
		drop(task);
		let accounting = observer.wait_accounting().await;
		Ok(NativeSemaphoreTaskResult {
			task: output,
			local,
			accounting,
		})
	}
}
impl Drop for NativeSemaphoreClient {
	fn drop(&mut self) {
		self.shared.close();
	}
}
/// These fields describe local confirmation and do not authorize release or prove reset exclusion.
pub(crate) struct NativeSemaphoreCallerCtx {
	pub(crate) claim: SemaphoreClaimSnapshot,
	pub(crate) observer: NativeSemaphoreObserver,
}
pub(crate) struct NativeSemaphoreTaskResult<T, E> {
	pub(crate) task: Result<T, E>,
	pub(crate) local: super::driver::NativeSemaphoreLocalObservation,
	pub(crate) accounting: NativeSemaphoreAccountingObservation,
}
struct CallerTask {
	shared: Arc<DriverShared>,
	_permit: RuntimeSemaphoreCallerWorkPermit,
}
impl Drop for CallerTask {
	fn drop(&mut self) {
		self.shared.finish_caller();
	}
}
