//! Shared acknowledged-delivery and accounting-timing primitives for managed Fleet resource drivers.

use std::{
	future::Future,
	num::NonZeroUsize,
	pin::Pin,
	sync::Arc,
	task::{Context, Poll},
	time::Duration,
};
use tokio::sync::oneshot;

/// Shared driver state hooks used by acknowledged delivery guards.
pub(in crate::fleet) trait ResourceDriverShared {
	type Error;

	fn close(&self);
	fn driver_closed_error() -> Arc<Self::Error>;
	fn accept_initial(&self) -> Result<(), Arc<Self::Error>>;
}

/// Tracks whether a queued delivery or receiver has been explicitly acknowledged.
pub(in crate::fleet) enum DeliveryAcknowledgement {
	Awaiting,
	Accepted,
}

enum InitialDeliveryState<R, E> {
	Queued(Result<R, Arc<E>>),
	Accepted,
}

type InitialDeliveryOutcome<D, R> = Result<R, Arc<<D as ResourceDriverShared>::Error>>;

/// Queued start outcome that closes its shared driver if dropped before acknowledgment.
pub(in crate::fleet) struct InitialDelivery<D: ResourceDriverShared, R> {
	state: InitialDeliveryState<R, D::Error>,
	shared: Arc<D>,
}

impl<D: ResourceDriverShared, R> InitialDelivery<D, R> {
	pub(in crate::fleet) fn new(value: Result<R, Arc<D::Error>>, shared: Arc<D>) -> Self {
		Self {
			state: InitialDeliveryState::Queued(value),
			shared,
		}
	}

	fn accept(
		&mut self,
		is_acquired: impl FnOnce(&R) -> bool,
	) -> Result<InitialDeliveryOutcome<D, R>, Arc<D::Error>> {
		if let InitialDeliveryState::Queued(Ok(value)) = &self.state
			&& is_acquired(value)
		{
			self.shared.accept_initial()?;
		}
		match std::mem::replace(&mut self.state, InitialDeliveryState::Accepted) {
			InitialDeliveryState::Queued(value) => Ok(value),
			InitialDeliveryState::Accepted => {
				unreachable!("initial delivery is accepted exactly once")
			}
		}
	}
}

impl<D: ResourceDriverShared, R> Drop for InitialDelivery<D, R> {
	fn drop(&mut self) {
		if matches!(self.state, InitialDeliveryState::Queued(_)) {
			self.shared.close();
		}
	}
}

/// Pending receiver for an initial acquisition result; closes its driver if dropped unacknowledged.
pub(in crate::fleet) struct PendingDelivery<D: ResourceDriverShared, R> {
	receiver: oneshot::Receiver<InitialDelivery<D, R>>,
	shared: Arc<D>,
	acknowledgement: DeliveryAcknowledgement,
}

impl<D: ResourceDriverShared, R> PendingDelivery<D, R> {
	pub(in crate::fleet) fn new(
		receiver: oneshot::Receiver<InitialDelivery<D, R>>,
		shared: Arc<D>,
	) -> Self {
		Self {
			receiver,
			shared,
			acknowledgement: DeliveryAcknowledgement::Awaiting,
		}
	}

	pub(in crate::fleet) async fn receive(
		mut self,
		is_acquired: impl FnOnce(&R) -> bool,
	) -> Result<R, Arc<D::Error>> {
		let mut delivery = (&mut self.receiver)
			.await
			.map_err(|_| D::driver_closed_error())?;
		let value = delivery.accept(is_acquired)?;
		self.acknowledgement = DeliveryAcknowledgement::Accepted;
		value
	}
}

impl<D: ResourceDriverShared, R> Drop for PendingDelivery<D, R> {
	fn drop(&mut self) {
		if matches!(self.acknowledgement, DeliveryAcknowledgement::Awaiting) {
			self.shared.close();
		}
	}
}

/// Queued caller-admission token that closes its shared driver if dropped before acknowledgment.
pub(in crate::fleet) struct CallerDelivery<D: ResourceDriverShared> {
	shared: Arc<D>,
	acknowledgement: DeliveryAcknowledgement,
}

impl<D: ResourceDriverShared> CallerDelivery<D> {
	pub(in crate::fleet) fn new(shared: Arc<D>) -> Self {
		Self {
			shared,
			acknowledgement: DeliveryAcknowledgement::Awaiting,
		}
	}

	fn mark_accepted(&mut self) {
		self.acknowledgement = DeliveryAcknowledgement::Accepted;
	}
}

impl<D: ResourceDriverShared> Drop for CallerDelivery<D> {
	fn drop(&mut self) {
		if matches!(self.acknowledgement, DeliveryAcknowledgement::Awaiting) {
			self.shared.close();
		}
	}
}

/// Receiver awaiting caller admission; closes its driver if dropped before acknowledgment.
pub(in crate::fleet) struct CallerReceive<D: ResourceDriverShared> {
	receiver: oneshot::Receiver<Result<CallerDelivery<D>, Arc<D::Error>>>,
	shared: Arc<D>,
	acknowledgement: DeliveryAcknowledgement,
}

impl<D: ResourceDriverShared> CallerReceive<D> {
	pub(in crate::fleet) fn new(
		receiver: oneshot::Receiver<Result<CallerDelivery<D>, Arc<D::Error>>>,
		shared: Arc<D>,
	) -> Self {
		Self {
			receiver,
			shared,
			acknowledgement: DeliveryAcknowledgement::Awaiting,
		}
	}

	pub(in crate::fleet) async fn receive_and_accept<T>(
		mut self,
		accept: impl FnOnce() -> Result<T, Arc<D::Error>>,
	) -> Result<T, Arc<D::Error>> {
		let mut delivery = (&mut self.receiver)
			.await
			.map_err(|_| D::driver_closed_error())??;
		let accepted = accept()?;
		delivery.mark_accepted();
		self.acknowledgement = DeliveryAcknowledgement::Accepted;
		Ok(accepted)
	}
}

impl<D: ResourceDriverShared> Drop for CallerReceive<D> {
	fn drop(&mut self) {
		if matches!(self.acknowledgement, DeliveryAcknowledgement::Awaiting) {
			self.shared.close();
		}
	}
}

/// Drops the caller future before dropping its owning task guard on cancellation or completion.
pub(in crate::fleet) struct SupportedCallerFuture<F, T> {
	pub(in crate::fleet) future: Pin<Box<F>>,
	pub(in crate::fleet) task: T,
}

impl<F: Future, T: Unpin> Future for SupportedCallerFuture<F, T> {
	type Output = F::Output;

	fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
		self.get_mut().future.as_mut().poll(cx)
	}
}

/// Validated retry cadences and consecutive-failure budgets for managed resource accounting.
#[derive(Clone, Copy)]
pub(in crate::fleet) struct ResourceAccountingTiming {
	pub(in crate::fleet) physical_proof_retry_interval: Duration,
	pub(in crate::fleet) cleanup_retry_interval: Duration,
	pub(in crate::fleet) max_consecutive_cleanup_failures: NonZeroUsize,
	pub(in crate::fleet) reconciliation_retry_interval: Duration,
	pub(in crate::fleet) max_consecutive_reconciliation_failures: NonZeroUsize,
}

impl ResourceAccountingTiming {
	pub(in crate::fleet) fn new(
		physical_proof_retry_interval: Duration,
		cleanup_retry_interval: Duration,
		max_consecutive_cleanup_failures: NonZeroUsize,
		reconciliation_retry_interval: Duration,
		max_consecutive_reconciliation_failures: NonZeroUsize,
	) -> Option<Self> {
		if physical_proof_retry_interval.is_zero()
			|| cleanup_retry_interval.is_zero()
			|| reconciliation_retry_interval.is_zero()
		{
			return None;
		}
		Some(Self {
			physical_proof_retry_interval,
			cleanup_retry_interval,
			max_consecutive_cleanup_failures,
			reconciliation_retry_interval,
			max_consecutive_reconciliation_failures,
		})
	}
}
