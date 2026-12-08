//! Ordinary Once caller effects remain local through exact completion and close accounting.

mod acquire;
pub(crate) mod error;
pub(crate) mod options;
pub(crate) mod result;
pub(super) mod start;

use std::sync::Arc;
use tokio::time::Instant;

use super::PgNativeOnce;
use crate::db::WritePool;
use crate::fleet::lease::owned_driver::{
	NativeOwnedLeaseClient,
	cache_publication::NativeLeaseCallerScope,
	loss::{NativeLeaseAuthorityObservation, NativeLeaseCallerCtx},
	once_completion::NativeLeaseOnceCompletionFields,
};
use error::NativeOnceManagedError;
use options::NativeOnceManagedOptions;
use result::{
	NativeOnceCompletionNotRequested, NativeOnceManagedCompletion, NativeOnceManagedRan,
	NativeOnceManagedResult, NativeOnceReleaseAccounting,
};
use start::{NativeOnceStartFields, NativeOnceStarted, start, start_until_stopped};

pub(crate) struct NativeOnceManagedFields<'a, TaskFn> {
	pub(crate) pool: &'a WritePool,
	pub(crate) options: &'a NativeOnceManagedOptions,
	pub(crate) task_fn: TaskFn,
}
impl PgNativeOnce {
	/// An error means that the task function did not run; task output never becomes a library
	/// error.
	pub(crate) async fn run_task<T, E, TaskFn>(
		self: &Arc<Self>,
		fields: NativeOnceManagedFields<'_, TaskFn>,
	) -> Result<NativeOnceManagedResult<T, E>, NativeOnceManagedError>
	where
		TaskFn: AsyncFnOnce(NativeLeaseCallerCtx) -> Result<T, E>,
	{
		let started = start(NativeOnceStartFields {
			once: self,
			pool: fields.pool,
			options: fields.options,
		})
		.await?;
		self.finish_started(started, fields.options, fields.task_fn)
			.await
	}

	/// Runs `task_fn` after acquisition, or stops cleanly if `stop_signal` resolves before the
	/// lease is acquired.
	pub(crate) async fn run_task_until_stopped<T, E, StopSignal, TaskFn>(
		self: &Arc<Self>,
		fields: NativeOnceManagedFields<'_, TaskFn>,
		stop_signal: StopSignal,
	) -> Result<NativeOnceManagedResult<T, E>, NativeOnceManagedError>
	where
		StopSignal: Future<Output = ()>,
		TaskFn: AsyncFnOnce(NativeLeaseCallerCtx) -> Result<T, E>,
	{
		let started = start_until_stopped(
			NativeOnceStartFields {
				once: self,
				pool: fields.pool,
				options: fields.options,
			},
			stop_signal,
		)
		.await?;
		self.finish_started(started, fields.options, fields.task_fn)
			.await
	}

	async fn finish_started<T, E, TaskFn>(
		self: &Arc<Self>,
		started: NativeOnceStarted,
		options: &NativeOnceManagedOptions,
		task_fn: TaskFn,
	) -> Result<NativeOnceManagedResult<T, E>, NativeOnceManagedError>
	where
		TaskFn: AsyncFnOnce(NativeLeaseCallerCtx) -> Result<T, E>,
	{
		let (client, caller, ctx) = match started {
			NativeOnceStarted::Ready {
				client,
				caller,
				ctx,
			} => (client, caller, ctx),
			NativeOnceStarted::AlreadyDone { completion } => {
				return Ok(NativeOnceManagedResult::AlreadyDone { completion });
			}
			NativeOnceStarted::AlreadyRunning => {
				return Ok(NativeOnceManagedResult::AlreadyRunning);
			}
			NativeOnceStarted::Stopped => {
				return Ok(NativeOnceManagedResult::Stopped);
			}
		};
		let loss = ctx.loss.clone();
		let task = {
			let future = task_fn(ctx);
			future.await
		};
		let authority_at_completion = loss.observe();
		let not_requested = if task.is_err() {
			Some(NativeOnceCompletionNotRequested::AppError)
		} else if matches!(
			authority_at_completion,
			NativeLeaseAuthorityObservation::Lost { .. }
		) {
			Some(NativeOnceCompletionNotRequested::AuthorityLost)
		} else {
			None
		};
		let (completion, observer) = if let Some(reason) = not_requested {
			drop(caller);
			(
				NativeOnceManagedCompletion::NotRequested(reason),
				client.close(),
			)
		} else {
			match client
				.into_once_completion(NativeLeaseOnceCompletionFields {
					once: Arc::clone(self),
					caller,
					requested_at: Instant::now(),
				})
				.await
			{
				Ok(completion) => match completion.complete_and_release().await {
					Ok(result) => (
						NativeOnceManagedCompletion::Committed(result.completion),
						result.observer,
					),
					Err(failure) => (
						NativeOnceManagedCompletion::Failed(failure.error),
						failure.observer,
					),
				},
				Err(failure) => (
					NativeOnceManagedCompletion::HandoffFailed(failure.source),
					failure.observer,
				),
			}
		};
		let release = NativeOnceReleaseAccounting::observe(observer, &options.close_wait).await;
		Ok(NativeOnceManagedResult::Ran(NativeOnceManagedRan {
			task,
			completion,
			release,
		}))
	}
}
async fn close_caller(
	client: NativeOwnedLeaseClient,
	caller: NativeLeaseCallerScope,
	options: &NativeOnceManagedOptions,
) -> NativeOnceReleaseAccounting {
	drop(caller);
	NativeOnceReleaseAccounting::observe(client.close(), &options.close_wait).await
}
