//! Unique queued ownership and caller-owned work; diagnostics provide no task permission.

use super::driver::{DriverShared, NativeThrottlerObserver};
use super::{Arc, NativeThrottlerDenial, NativeThrottlerError, ThrottlerTaskOutcome};
use crate::fleet::resource_driver::{
	CallerReceive, PendingDelivery, ResourceDriverShared, SupportedCallerFuture,
};
use crate::runtime::local_admission::throttler_work::RuntimeThrottlerCallerWorkPermit;
use std::future::Future;
use tokio::sync::oneshot;

pub(super) type InitialDelivery =
	crate::fleet::resource_driver::InitialDelivery<DriverShared, NativeThrottlerStartResult>;
pub(super) type CallerDelivery = crate::fleet::resource_driver::CallerDelivery<DriverShared>;

impl ResourceDriverShared for DriverShared {
	type Error = NativeThrottlerError;

	fn close(&self) {
		DriverShared::close(self);
	}

	fn driver_closed_error() -> Arc<Self::Error> {
		Arc::new(NativeThrottlerError::DriverClosed)
	}

	fn accept_initial(&self) -> Result<(), Arc<Self::Error>> {
		DriverShared::accept_initial(self)
	}
}

pub(crate) enum NativeThrottlerStartResult {
	Acquired(NativeThrottlerClient),
	Denied(NativeThrottlerDenial),
}

/// Receiving a queued acquisition is an ownership action, not a successful send acknowledgment.
pub(crate) struct NativeThrottlerPendingDelivery(
	PendingDelivery<DriverShared, NativeThrottlerStartResult>,
);

impl NativeThrottlerPendingDelivery {
	pub(super) fn new(
		receiver: oneshot::Receiver<InitialDelivery>,
		shared: Arc<DriverShared>,
	) -> Self {
		Self(PendingDelivery::new(receiver, shared))
	}

	pub(crate) async fn receive(
		self,
	) -> Result<NativeThrottlerStartResult, Arc<NativeThrottlerError>> {
		self.0
			.receive(|result| matches!(result, NativeThrottlerStartResult::Acquired(_)))
			.await
	}
}

pub(crate) struct NativeThrottlerClient {
	pub(super) shared: Arc<DriverShared>,
}
impl NativeThrottlerClient {
	pub(super) fn new(shared: Arc<DriverShared>) -> Self {
		Self { shared }
	}
	pub(crate) fn observer(&self) -> NativeThrottlerObserver {
		NativeThrottlerObserver(Arc::clone(&self.shared))
	}
	/// The callback is invoked once only after actual caller admission and fresh local
	/// confirmation.
	pub(crate) async fn run_task<TaskFn, F, T, E>(
		self,
		task_fn: TaskFn,
	) -> Result<NativeThrottlerTaskResult<T, E>, Arc<NativeThrottlerError>>
	where
		TaskFn: FnOnce(NativeThrottlerObserver) -> F,
		F: Future<Output = Result<T, E>>,
	{
		let (sender, receiver) = oneshot::channel();
		self.shared.request_caller(sender)?;
		let permit = CallerReceive::new(receiver, Arc::clone(&self.shared))
			.receive_and_accept(|| self.shared.accept_caller())
			.await?;
		let observer = self.observer();
		// Install the established cancellation outcome before invoking application code.
		let task = CallerTask {
			shared: Arc::clone(&self.shared),
			_permit: permit,
			outcome: ThrottlerTaskOutcome::Failed,
		};
		let future = task_fn(observer.clone());
		let mut work = SupportedCallerFuture {
			future: Box::pin(future),
			task,
		};
		let output = (&mut work).await;
		// The observation precedes the task's drop, which starts closing the owner.
		let local = observer.snapshot();
		let SupportedCallerFuture { future, mut task } = work;
		task.outcome = if output.is_ok() {
			ThrottlerTaskOutcome::Succeeded
		} else {
			ThrottlerTaskOutcome::Failed
		};
		drop(future);
		drop(task);
		Ok(NativeThrottlerTaskResult {
			task: output,
			local,
			observer,
		})
	}
}
impl Drop for NativeThrottlerClient {
	fn drop(&mut self) {
		self.shared.close();
	}
}

/// Application output does not certify local reservation survival or database accounting.
pub(crate) struct NativeThrottlerTaskResult<T, E> {
	pub(crate) task: Result<T, E>,
	pub(crate) local: super::driver::NativeThrottlerLocalObservation,
	pub(crate) observer: NativeThrottlerObserver,
}
struct CallerTask {
	shared: Arc<DriverShared>,
	_permit: RuntimeThrottlerCallerWorkPermit,
	outcome: ThrottlerTaskOutcome,
}
impl Drop for CallerTask {
	fn drop(&mut self) {
		self.shared.finish_caller(self.outcome);
	}
}
