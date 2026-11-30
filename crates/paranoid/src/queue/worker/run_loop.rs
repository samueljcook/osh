use super::job::{
	JoinedJob, WorkerJobs, abort_and_collect_in_flight_jobs,
	return_claimed_jobs_after_worker_task_failure,
	worker_runtime_error_after_in_flight_abort_and_claimed_job_cleanup,
	worker_runtime_shutdown_timeout_result_after_in_flight_abort_and_claimed_job_cleanup,
};
use super::model::{
	RuntimeCancellationSignal, WorkerConfig, WorkerRunLoopSummary, WorkerRuntime,
	WorkerShutdownOutcome,
};
use crate::queue::{
	ClaimedJob, TaskName, WorkerClaimError, WorkerRunError, WorkerStepError,
	claim_available_jobs_for_worker_with_database_operation_timeout,
};
use primitives_rs::random::jitter::generate_random_unit_f64;
use primitives_rs::random::secure_bytes as random;
use primitives_rs::time::duration_from_clamped_secs_f64;
use std::ops::ControlFlow;
use std::time::Duration;

pub(super) async fn run_queue_worker_loop(
	runtime: WorkerRuntime,
) -> Result<WorkerRunLoopSummary, WorkerRunError> {
	if !wait_for_queue_worker_startup_jitter_before_run_loop(
		&runtime.worker_shutdown_signal,
		runtime.config.startup_jitter_max_delay,
	)
	.await
	.map_err(WorkerRunError::StartupJitterRandom)?
	{
		return Ok(WorkerRunLoopSummary::default());
	}

	let mut jobs = WorkerJobs::new();
	let mut summary = WorkerRunLoopSummary::default();
	if let Err(error) = run_claims(&runtime, &mut jobs, &mut summary).await {
		let (in_flight_errors, cleanup) =
			handle_queue_worker_runtime_error(&runtime, &mut jobs).await;
		return Err(
			worker_runtime_error_after_in_flight_abort_and_claimed_job_cleanup(
				error,
				in_flight_errors,
				cleanup,
			),
		);
	}
	runtime.worker_shutdown_signal.request_cancellation();
	finish_queue_worker_shutdown(runtime, jobs, summary).await
}

#[derive(Clone, Copy)]
enum ClaimSchedule {
	Poll,
	RetryAfter(Duration),
}

impl ClaimSchedule {
	fn after_failure(self, config: &WorkerConfig) -> Self {
		Self::RetryAfter(match self {
			Self::Poll => config.claim_error_min_backoff,
			Self::RetryAfter(delay) => delay.saturating_mul(2).min(config.claim_error_max_backoff),
		})
	}

	async fn wait(
		self,
		runtime: &WorkerRuntime,
		jobs: &mut WorkerJobs,
		summary: &mut WorkerRunLoopSummary,
	) -> Result<(), WorkerRunError> {
		let delay = match self {
			Self::Poll => runtime.config.poll_interval,
			Self::RetryAfter(delay) => delay,
		};
		let timer =
			wait_for_worker_claim_retry_backoff_or_shutdown(&runtime.worker_shutdown_signal, delay);
		tokio::pin!(timer);
		loop {
			tokio::select! {
				biased;
				() = &mut timer => return Ok(()),
				Some(joined) = jobs.join_next() => {
					if self.after_join(summary, joined)?.is_break() {
						return Ok(());
					}
				}
			}
		}
	}

	fn after_join(
		self,
		summary: &mut WorkerRunLoopSummary,
		joined: JoinedJob,
	) -> Result<ControlFlow<()>, WorkerRunError> {
		record_joined_job_outcome(summary, joined)?;
		Ok(match self {
			Self::Poll => ControlFlow::Break(()),
			Self::RetryAfter(_) => ControlFlow::Continue(()),
		})
	}
}

async fn run_claims(
	runtime: &WorkerRuntime,
	jobs: &mut WorkerJobs,
	summary: &mut WorkerRunLoopSummary,
) -> Result<(), WorkerRunError> {
	let names = runtime.task_registry.registered_task_names();
	let mut schedule = ClaimSchedule::Poll;
	while !runtime.worker_shutdown_signal.is_cancellation_requested() {
		match claim_up_to_capacity(runtime, &names, jobs.running_count()).await {
			Ok(claims) => {
				jobs.accept(runtime, summary, claims)?;
				schedule = ClaimSchedule::Poll;
			}
			Err(error) if !error.permits_worker_retry() => {
				return Err(WorkerRunError::Claim(error));
			}
			Err(_) => schedule = schedule.after_failure(&runtime.config),
		}
		schedule.wait(runtime, jobs, summary).await?;
	}
	Ok(())
}

async fn claim_up_to_capacity(
	runtime: &WorkerRuntime,
	names: &[TaskName],
	running_count: usize,
) -> Result<Vec<ClaimedJob>, WorkerClaimError> {
	let running_count = u32::try_from(running_count).expect("the worker concurrency fits u32");
	let capacity = runtime.config.concurrency - running_count;
	if capacity == 0 || names.is_empty() {
		return Ok(Vec::new());
	}
	let owner = runtime.claim_owner.owner_for_next_batch()?;
	claim_available_jobs_for_worker_with_database_operation_timeout(
		&runtime.queue,
		&runtime.pool,
		names,
		capacity,
		&owner,
		runtime.config.database_operation_timeout,
		&runtime.worker_shutdown_signal,
	)
	.await
}

#[doc(hidden)]
pub async fn wait_for_queue_worker_startup_jitter_before_run_loop(
	worker_shutdown_signal: &RuntimeCancellationSignal,
	startup_jitter_max_delay: Duration,
) -> Result<bool, random::RandomError> {
	let startup_jitter_delay = compute_queue_worker_startup_jitter_delay(startup_jitter_max_delay)?;
	wait_for_queue_worker_startup_jitter_delay_or_shutdown(
		worker_shutdown_signal,
		startup_jitter_delay,
	)
	.await
}

#[doc(hidden)]
pub async fn wait_for_queue_worker_startup_jitter_delay_or_shutdown(
	worker_shutdown_signal: &RuntimeCancellationSignal,
	startup_jitter_delay: Duration,
) -> Result<bool, random::RandomError> {
	if startup_jitter_delay.is_zero() {
		return Ok(!worker_shutdown_signal.is_cancellation_requested());
	}
	tokio::select! {
		_ = worker_shutdown_signal.wait_until_cancellation_requested() => Ok(false),
		_ = tokio::time::sleep(startup_jitter_delay) => Ok(true),
	}
}

#[doc(hidden)]
pub fn compute_queue_worker_startup_jitter_delay(
	startup_jitter_max_delay: Duration,
) -> Result<Duration, random::RandomError> {
	if startup_jitter_max_delay.is_zero() {
		return Ok(Duration::ZERO);
	}
	let unit = generate_random_unit_f64()?;
	Ok(duration_from_clamped_secs_f64(
		startup_jitter_max_delay.as_secs_f64() * unit,
		startup_jitter_max_delay,
	))
}

#[doc(hidden)]
pub async fn wait_for_worker_claim_retry_backoff_or_shutdown(
	worker_shutdown_signal: &RuntimeCancellationSignal,
	backoff: Duration,
) {
	tokio::select! {
		_ = worker_shutdown_signal.wait_until_cancellation_requested() => {}
		_ = tokio::time::sleep(backoff) => {}
	}
}

fn record_joined_job_outcome(
	summary: &mut WorkerRunLoopSummary,
	joined: JoinedJob,
) -> Result<(), WorkerRunError> {
	match joined {
		Ok(Ok(outcome)) => summary.record_processed_job_outcome(outcome),
		Ok(Err(error)) => Err(WorkerRunError::Job(error)),
		Err(error) => Err(WorkerRunError::JobTaskJoinFailed(error)),
	}
}

pub(super) async fn handle_queue_worker_runtime_error(
	runtime: &WorkerRuntime,
	in_flight_jobs: &mut WorkerJobs,
) -> (Vec<WorkerRunError>, Result<(), WorkerStepError>) {
	runtime.worker_shutdown_signal.request_cancellation();
	let aborted = abort_and_collect_in_flight_jobs(in_flight_jobs, None).await;
	let cleanup_result = return_claimed_jobs_after_worker_task_failure(
		&runtime.queue,
		&runtime.pool,
		in_flight_jobs.unsettled(),
		runtime.config.database_operation_timeout,
	)
	.await;
	(aborted.errors, cleanup_result)
}

pub(super) async fn finish_queue_worker_shutdown(
	runtime: WorkerRuntime,
	mut in_flight_jobs: WorkerJobs,
	mut summary: WorkerRunLoopSummary,
) -> Result<WorkerRunLoopSummary, WorkerRunError> {
	let drain = async {
		while let Some(joined) = in_flight_jobs.join_next().await {
			record_joined_job_outcome(&mut summary, joined)?;
		}
		Ok::<(), WorkerRunError>(())
	};

	match tokio::time::timeout(runtime.config.shutdown_grace_period, drain).await {
		Ok(Ok(())) => {}
		Ok(Err(worker_error)) => {
			// Cleanup must retain the observed failure even if the grace period expires.
			let (in_flight_errors, cleanup_result) =
				handle_queue_worker_runtime_error(&runtime, &mut in_flight_jobs).await;
			return Err(
				worker_runtime_error_after_in_flight_abort_and_claimed_job_cleanup(
					worker_error,
					in_flight_errors,
					cleanup_result,
				),
			);
		}
		Err(_) => {
			let aborted =
				abort_and_collect_in_flight_jobs(&mut in_flight_jobs, Some(&mut summary)).await;
			summary.shutdown = WorkerShutdownOutcome::GracePeriodExpired {
				cancelled_job_count: aborted.cancelled_job_count,
			};
			let cleanup_result = return_claimed_jobs_after_worker_task_failure(
				&runtime.queue,
				&runtime.pool,
				in_flight_jobs.unsettled(),
				runtime.config.database_operation_timeout,
			)
			.await;
			return worker_runtime_shutdown_timeout_result_after_in_flight_abort_and_claimed_job_cleanup(
                summary,
                aborted.errors,
                cleanup_result,
            );
		}
	};

	return_claimed_jobs_after_worker_task_failure(
		&runtime.queue,
		&runtime.pool,
		in_flight_jobs.unsettled(),
		runtime.config.database_operation_timeout,
	)
	.await
	.map_err(WorkerRunError::ClaimedJobCleanup)?;
	Ok(summary)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::queue::worker::model::ProcessedJobOutcome;

	#[test]
	fn successful_jobs_can_trigger_a_regular_poll_but_must_preserve_claim_backoff() {
		let mut summary = WorkerRunLoopSummary::default();
		for (schedule, expected) in [
			(ClaimSchedule::Poll, ControlFlow::Break(())),
			(
				ClaimSchedule::RetryAfter(Duration::from_secs(1)),
				ControlFlow::Continue(()),
			),
		] {
			let joined = Ok(Ok(ProcessedJobOutcome::Succeeded));
			assert_eq!(schedule.after_join(&mut summary, joined).unwrap(), expected);
		}
		assert_eq!(summary.succeeded_count, 2);
	}
}
