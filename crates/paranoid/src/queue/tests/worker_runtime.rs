use super::*;

async fn panic_worker_runtime() -> Result<WorkerRunLoopSummary, WorkerRunError> {
	panic!("worker runtime panic")
}

async fn panic_worker_handle() -> Result<WorkerRunLoopSummary, WorkerRunError> {
	panic!("worker handle panic")
}

async fn panic_queue_task_handler() -> Result<(), TaskError> {
	panic!("queue task panic payload must not be persisted")
}

/// A worker step failure that identifies itself by its operation label.
fn marked_step_error(operation: &'static str) -> WorkerStepError {
	WorkerStepError::TimedOut {
		operation,
		timeout: Duration::from_millis(1),
	}
}

/// A job failure that identifies itself by its operation label.
fn marked_job_error(operation: &'static str) -> WorkerJobError {
	WorkerJobError::Started(marked_step_error(operation))
}

fn marked_job_error_operation(error: &WorkerJobError) -> &'static str {
	match error {
		WorkerJobError::Started(WorkerStepError::TimedOut { operation, .. }) => operation,
		other => panic!("not a marked job failure: {other:?}"),
	}
}

#[test]
fn shutdown_timeout_retains_cancellation_summary_and_reports_cleanup_failures() {
	let mut summary = WorkerRunLoopSummary::for_tests(3, 1, 0, 0, 0, 0);
	summary.shutdown = WorkerShutdownOutcome::GracePeriodExpired {
		cancelled_job_count: 2,
	};
	assert_eq!(
		worker_runtime_shutdown_timeout_result_after_in_flight_abort_and_claimed_job_cleanup(
			summary.clone(),
			Vec::new(),
			Ok(()),
		)
		.expect("successful cleanup preserves the cancellation summary"),
		summary,
	);
	let cleanup_error =
		worker_runtime_shutdown_timeout_result_after_in_flight_abort_and_claimed_job_cleanup(
			summary.clone(),
			Vec::new(),
			Err(marked_step_error("claim cleanup")),
		)
		.expect_err("claim cleanup failure must not return a successful cancellation summary");
	assert!(matches!(
		cleanup_error,
		WorkerRunError::ClaimedJobCleanup(WorkerStepError::TimedOut {
			operation: "claim cleanup",
			..
		})
	));
	let combined =
		worker_runtime_shutdown_timeout_result_after_in_flight_abort_and_claimed_job_cleanup(
			summary,
			vec![WorkerRunError::Job(marked_job_error("job failure"))],
			Err(marked_step_error("claim cleanup")),
		)
		.expect_err("job and cleanup failures must both be reported");
	let WorkerRunError::MultipleFailures { failures } = combined else {
		panic!("expected both shutdown failures: {combined:?}");
	};
	assert_eq!(failures.len(), 2);
	assert!(matches!(
		failures[0],
		WorkerRunError::ClaimedJobCleanup(WorkerStepError::TimedOut {
			operation: "claim cleanup",
			..
		})
	));
	let WorkerRunError::Job(job_error) = &failures[1] else {
		panic!("expected the job failure: {:?}", failures[1]);
	};
	assert_eq!(marked_job_error_operation(job_error), "job failure");
}

#[tokio::test]
async fn queue_worker_join_result_helpers_preserve_success_and_map_join_failures() {
	let expected_summary = WorkerRunLoopSummary::for_tests(3, 2, 1, 0, 0, 0);
	let successful_worker = tokio::spawn({
		let expected_summary = expected_summary.clone();
		async move { Ok::<WorkerRunLoopSummary, WorkerRunError>(expected_summary) }
	});

	assert_eq!(
		queue_worker_run_loop_result_from_join_result(successful_worker.await)
			.expect("successful worker join"),
		expected_summary
	);

	let panicking_worker = tokio::spawn(panic_worker_runtime());
	let panic_error = queue_worker_run_loop_result_from_join_result(panicking_worker.await)
		.expect_err("worker task panic should be converted to a queue error");
	assert!(
		matches!(panic_error, WorkerRunError::WorkerTaskJoinFailed(ref source) if source.is_panic()),
		"unexpected worker panic join error: {panic_error:?}"
	);

	let pending_worker = tokio::spawn(async {
		std::future::pending::<Result<WorkerRunLoopSummary, WorkerRunError>>().await
	});
	pending_worker.abort();
	let cancelled_error = queue_worker_run_loop_result_from_join_result(pending_worker.await)
		.expect_err("worker task cancellation should be converted to a queue error");
	assert!(
		matches!(cancelled_error, WorkerRunError::WorkerTaskJoinFailed(ref source) if source.is_cancelled()),
		"unexpected worker cancellation join error: {cancelled_error:?}"
	);
}

#[tokio::test]
async fn queue_task_panic_helper_preserves_task_errors_and_sanitizes_panics() {
	queue_task_result_from_panic(Box::pin(async { Ok::<(), TaskError>(()) }))
		.await
		.expect("successful task");

	let retryable_error = queue_task_result_from_panic(Box::pin(async {
		Err::<(), TaskError>(TaskError::retryable("retryable"))
	}))
	.await
	.expect_err("task-level retryable error should be preserved");
	assert_eq!(retryable_error.msg(), "retryable");
	assert!(!retryable_error.is_permanent());

	let permanent_error = queue_task_result_from_panic(Box::pin(async {
		Err::<(), TaskError>(TaskError::permanent("permanent"))
	}))
	.await
	.expect_err("task-level permanent error should be preserved");
	assert_eq!(permanent_error.msg(), "permanent");
	assert!(permanent_error.is_permanent());

	let panic_error = queue_task_result_from_panic(Box::pin(panic_queue_task_handler()))
		.await
		.expect_err("handler panic should become a permanent task error");
	assert!(panic_error.is_permanent());
	assert_eq!(panic_error.msg(), "queue task handler panicked");
}

#[test]
fn queue_worker_job_recovery_error_combiner_preserves_primary_and_recovery_errors() {
	let primary_error = worker_job_persistence_error_after_requeue(
		WorkerPersistenceError::RetryBackoffTooLarge,
		Ok(()),
	);
	assert!(
		matches!(
			primary_error,
			WorkerJobError::Persistence(WorkerPersistenceError::RetryBackoffTooLarge)
		),
		"clean requeue should preserve primary error: {primary_error:?}"
	);

	let combined_error = worker_job_persistence_error_after_requeue(
		WorkerPersistenceError::RetryBackoffTooLarge,
		Err(WorkerRequeueError::TimedOut {
			operation: "return owned started running job to pending",
			timeout: Duration::from_secs(1),
		}),
	);
	let WorkerJobError::PersistenceAndRequeue {
		persistence_error,
		requeue_error,
	} = combined_error
	else {
		panic!("unexpected combined persistence/requeue error: {combined_error:?}");
	};
	assert!(matches!(
		persistence_error,
		WorkerPersistenceError::RetryBackoffTooLarge
	));
	assert!(matches!(
		requeue_error,
		WorkerRequeueError::TimedOut {
			operation: "return owned started running job to pending",
			..
		}
	));
}

#[tokio::test]
async fn queue_worker_abort_join_result_filter_ignores_expected_cancellation_and_collects_failures()
{
	let task_error = tokio::spawn(async {
		Err::<ProcessedJobOutcome, WorkerJobError>(marked_job_error("task error"))
	})
	.await
	.expect("task error join should not panic");
	let collected_task_error =
		worker_runtime_error_from_joined_in_flight_job_after_abort(Ok(task_error))
			.expect("completed task error should be collected");
	assert!(matches!(
		collected_task_error,
		WorkerRunError::Job(ref error) if marked_job_error_operation(error) == "task error"
	));

	let pending_task = tokio::spawn(async {
		std::future::pending::<Result<ProcessedJobOutcome, WorkerJobError>>().await
	});
	pending_task.abort();
	let cancellation = pending_task.await;
	assert!(
		worker_runtime_error_from_joined_in_flight_job_after_abort(cancellation).is_none(),
		"expected abort cancellation should not be reported as a sibling worker failure"
	);

	let panicking_task = tokio::spawn(async {
		panic!("joined in-flight queue worker task panic");
		#[allow(unreachable_code)]
		Ok::<ProcessedJobOutcome, WorkerJobError>(ProcessedJobOutcome::Succeeded)
	});
	let panic_error = panicking_task
		.await
		.expect_err("panic should surface as a join error");
	let collected_panic =
		worker_runtime_error_from_joined_in_flight_job_after_abort(Err(panic_error))
			.expect("panic join error should be collected");
	assert!(
		matches!(collected_panic, WorkerRunError::JobTaskJoinFailed(ref source) if source.is_panic()),
		"unexpected collected panic error: {collected_panic:?}"
	);
}

#[tokio::test]
async fn queue_worker_stop_heartbeat_loop_reports_heartbeat_task_join_errors() {
	let (stop_sender, _stop_receiver) = tokio::sync::oneshot::channel();
	let heartbeat_task = tokio::spawn(std::future::pending::<Result<(), HeartbeatError>>());
	heartbeat_task.abort();
	let heartbeat_handle = WorkerHeartbeatLoopHandle::new(heartbeat_task, stop_sender);
	let error = stop_worker_heartbeat_loop(heartbeat_handle)
		.await
		.expect_err("heartbeat join error should be reported");
	assert!(
		matches!(error, WorkerJobError::HeartbeatTaskJoinFailed(_)),
		"unexpected heartbeat join error: {error:?}"
	);
}

#[tokio::test]
async fn cancelling_queue_worker_heartbeat_shutdown_aborts_the_retained_task() {
	let (stop_sender, _stop_receiver) = tokio::sync::oneshot::channel();
	let (task_owned_sender, task_dropped) = tokio::sync::oneshot::channel::<()>();
	let heartbeat_task = tokio::spawn(async move {
		let _task_owned_sender = task_owned_sender;
		std::future::pending::<Result<(), HeartbeatError>>().await
	});
	let heartbeat_handle = WorkerHeartbeatLoopHandle::new(heartbeat_task, stop_sender);
	let mut stopping = Box::pin(stop_worker_heartbeat_loop(heartbeat_handle));
	std::future::poll_fn(
		|ctx| match std::future::Future::poll(stopping.as_mut(), ctx) {
			std::task::Poll::Pending => std::task::Poll::Ready(()),
			std::task::Poll::Ready(result) => panic!("the heartbeat task is pending: {result:?}"),
		},
	)
	.await;
	drop(stopping);
	super::timing::complete_within_backstop(
		"the heartbeat task ends after cancellation of its shutdown wait",
		task_dropped,
	)
	.await
	.expect_err("aborting the heartbeat task drops its owned sender");
}

#[test]
fn queue_worker_heartbeat_and_finalization_combiner_preserves_failures() {
	assert!(matches!(
		combine_worker_heartbeat_and_job_finalization_results(
			Ok(()),
			Ok(ProcessedJobOutcome::Succeeded),
		),
		Ok(ProcessedJobOutcome::Succeeded)
	));

	let finalization_only = combine_worker_heartbeat_and_job_finalization_results(
		Ok(()),
		Err(marked_job_error("finalization")),
	)
	.expect_err("finalization failure should be preserved");
	assert_eq!(
		marked_job_error_operation(&finalization_only),
		"finalization"
	);

	let heartbeat_only = combine_worker_heartbeat_and_job_finalization_results(
		Err(marked_job_error("heartbeat")),
		Ok(ProcessedJobOutcome::Succeeded),
	)
	.expect_err("heartbeat failure should be preserved");
	assert_eq!(marked_job_error_operation(&heartbeat_only), "heartbeat");

	let combined = combine_worker_heartbeat_and_job_finalization_results(
		Err(marked_job_error("heartbeat")),
		Err(marked_job_error("finalization")),
	)
	.expect_err("both heartbeat and finalization failures should be preserved");
	let WorkerJobError::HeartbeatAndFinalization {
		heartbeat_error,
		finalization_error,
	} = combined
	else {
		panic!("unexpected combined heartbeat/finalization error: {combined:?}");
	};
	assert_eq!(marked_job_error_operation(&heartbeat_error), "heartbeat");
	assert_eq!(
		marked_job_error_operation(&finalization_error),
		"finalization"
	);
}

#[test]
fn queue_worker_run_loop_summary_rejects_counter_overflow() {
	let mut claimed_overflow = WorkerRunLoopSummary::for_tests(u32::MAX, 0, 0, 0, 0, 0);
	let claimed_error = claimed_overflow
		.record_claimed_count(1)
		.expect_err("claimed count overflow should be rejected");
	assert!(
		matches!(claimed_error, WorkerRunError::SummaryCounterOverflow),
		"unexpected claimed overflow error: {claimed_error:?}"
	);

	let mut processed_overflow = WorkerRunLoopSummary::for_tests(0, u32::MAX, 0, 0, 0, 0);
	let processed_error = processed_overflow
		.record_processed_job_outcome(ProcessedJobOutcome::Succeeded)
		.expect_err("processed count overflow should be rejected");
	assert!(
		matches!(processed_error, WorkerRunError::SummaryCounterOverflow),
		"unexpected processed overflow error: {processed_error:?}"
	);
}

#[test]
fn queue_worker_run_loop_summary_counts_each_outcome_independently_and_rejects_each_overflow() {
	let mut summary = WorkerRunLoopSummary::default();
	summary
		.record_claimed_count(3)
		.expect("claimed count within range");
	for outcome in [
		ProcessedJobOutcome::Succeeded,
		ProcessedJobOutcome::Retried,
		ProcessedJobOutcome::Failed,
		ProcessedJobOutcome::DeadLettered,
		ProcessedJobOutcome::LostOwnership,
	] {
		summary
			.record_processed_job_outcome(outcome)
			.expect("outcome count within range");
	}
	assert_eq!(summary, WorkerRunLoopSummary::for_tests(3, 1, 1, 1, 1, 1));

	for (outcome, saturated) in [
		(
			ProcessedJobOutcome::Succeeded,
			WorkerRunLoopSummary::for_tests(0, u32::MAX, 0, 0, 0, 0),
		),
		(
			ProcessedJobOutcome::Retried,
			WorkerRunLoopSummary::for_tests(0, 0, u32::MAX, 0, 0, 0),
		),
		(
			ProcessedJobOutcome::Failed,
			WorkerRunLoopSummary::for_tests(0, 0, 0, u32::MAX, 0, 0),
		),
		(
			ProcessedJobOutcome::DeadLettered,
			WorkerRunLoopSummary::for_tests(0, 0, 0, 0, u32::MAX, 0),
		),
		(
			ProcessedJobOutcome::LostOwnership,
			WorkerRunLoopSummary::for_tests(0, 0, 0, 0, 0, u32::MAX),
		),
	] {
		let mut saturated = saturated;
		assert!(
			matches!(
				saturated.record_processed_job_outcome(outcome),
				Err(WorkerRunError::SummaryCounterOverflow)
			),
			"the counter of {outcome:?} must reject overflow"
		);
	}
}

#[tokio::test]
async fn queue_worker_handle_wait_maps_worker_task_join_failure() {
	let handle = WorkerHandle::from_signal_and_join_handle(
		RuntimeCancellationSignal::new(),
		tokio::spawn(panic_worker_handle()),
	);

	let error = handle
		.wait()
		.await
		.expect_err("worker handle wait should surface worker task panic");
	assert!(
		matches!(error, WorkerRunError::WorkerTaskJoinFailed(ref source) if source.is_panic()),
		"unexpected worker handle wait error: {error:?}"
	);
}

#[tokio::test]
async fn queue_worker_handle_reports_stop_and_finished_state() {
	let worker_shutdown_signal = RuntimeCancellationSignal::new();
	let worker_task_shutdown_signal = worker_shutdown_signal.clone();
	let handle = WorkerHandle::from_signal_and_join_handle(
		worker_shutdown_signal,
		tokio::spawn(async move {
			worker_task_shutdown_signal
				.wait_until_cancellation_requested()
				.await;
			Ok::<WorkerRunLoopSummary, WorkerRunError>(WorkerRunLoopSummary::default())
		}),
	);

	assert!(!handle.is_finished());
	assert!(handle.request_stop());
	assert!(!handle.request_stop());
	let summary =
		super::timing::complete_within_backstop("the end of the stopped worker", handle.wait())
			.await
			.expect("stopped worker should return a summary");
	assert_eq!(summary, WorkerRunLoopSummary::default());

	let completed_handle = WorkerHandle::from_signal_and_join_handle(
		RuntimeCancellationSignal::new(),
		tokio::spawn(async {
			Ok::<WorkerRunLoopSummary, WorkerRunError>(WorkerRunLoopSummary::default())
		}),
	);
	super::timing::wait_until(
		"the handle of the completed worker reports finished",
		|| async { completed_handle.is_finished() },
	)
	.await;
	let summary = completed_handle
		.wait()
		.await
		.expect("completed worker should still be waitable after is_finished");
	assert_eq!(summary, WorkerRunLoopSummary::default());
}

#[tokio::test]
async fn queue_worker_handle_waits_until_finished_by_reference_and_keeps_the_result() {
	let running_shutdown_signal = RuntimeCancellationSignal::new();
	let running_task_shutdown_signal = running_shutdown_signal.clone();
	let mut running = WorkerHandle::from_signal_and_join_handle(
		running_shutdown_signal,
		tokio::spawn(async move {
			running_task_shutdown_signal
				.wait_until_cancellation_requested()
				.await;
			Ok::<WorkerRunLoopSummary, WorkerRunError>(WorkerRunLoopSummary::default())
		}),
	);
	let release_failing = Arc::new(tokio::sync::Notify::new());
	let failing_task_release = Arc::clone(&release_failing);
	let mut failing = WorkerHandle::from_signal_and_join_handle(
		RuntimeCancellationSignal::new(),
		tokio::spawn(async move {
			failing_task_release.notified().await;
			panic_worker_handle().await
		}),
	);

	// A wait that the caller drops leaves both handles as they were. Neither worker can finish
	// before the test releases it, so the test polls each wait once and then drops it.
	tokio::select! {
		biased;
		() = running.wait_until_finished() => panic!("the running worker has not finished"),
		() = failing.wait_until_finished() => panic!("the failing worker has not finished"),
		() = std::future::ready(()) => {}
	}
	assert!(!running.is_finished());
	assert!(!failing.is_finished());

	release_failing.notify_one();
	let failing_finished_first =
		super::timing::complete_within_backstop("the end of the released worker", async {
			tokio::select! {
				() = running.wait_until_finished() => false,
				() = failing.wait_until_finished() => true,
			}
		})
		.await;
	assert!(failing_finished_first);
	assert!(failing.is_finished());
	assert!(!running.is_finished());

	// A second wait returns at once, and the result is still there for `wait`.
	super::timing::complete_within_backstop(
		"a second wait for the finished worker",
		failing.wait_until_finished(),
	)
	.await;
	let error = failing.wait().await.expect_err("the worker task panicked");
	assert!(
		matches!(error, WorkerRunError::WorkerTaskJoinFailed(ref source) if source.is_panic()),
		"{error:?}"
	);

	// The other handle can still stop its worker and return that worker's result.
	let summary = super::timing::complete_within_backstop(
		"the end of the stopped worker",
		running.stop_and_wait(),
	)
	.await
	.expect("the stopped worker returns a summary");
	assert_eq!(summary, WorkerRunLoopSummary::default());
}

#[tokio::test]
async fn dropping_queue_worker_handle_requests_worker_shutdown() {
	let worker_shutdown_signal = RuntimeCancellationSignal::new();
	let observed_shutdown_signal = worker_shutdown_signal.clone();
	let worker_task_shutdown_signal = worker_shutdown_signal.clone();
	let handle = WorkerHandle::from_signal_and_join_handle(
		worker_shutdown_signal,
		tokio::spawn(async move {
			worker_task_shutdown_signal
				.wait_until_cancellation_requested()
				.await;
			Ok::<WorkerRunLoopSummary, WorkerRunError>(WorkerRunLoopSummary::default())
		}),
	);

	drop(handle);

	super::timing::complete_within_backstop(
		"the shutdown request that the drop of the handle sends",
		observed_shutdown_signal.wait_until_cancellation_requested(),
	)
	.await;
}

#[tokio::test]
async fn queue_runtime_cancellation_signal_wakes_pre_requested_and_live_waiters() {
	let pre_requested = RuntimeCancellationSignal::new();
	assert!(pre_requested.request_cancellation());
	assert!(!pre_requested.request_cancellation());
	super::timing::complete_within_backstop(
		"the wait on a signal that was already requested",
		pre_requested.wait_until_cancellation_requested(),
	)
	.await;

	let live_signal = RuntimeCancellationSignal::new();
	let waiter_signal = live_signal.clone();
	let waiter = tokio::spawn(async move {
		waiter_signal.wait_until_cancellation_requested().await;
	});
	tokio::task::yield_now().await;
	assert!(live_signal.request_cancellation());
	assert!(!live_signal.request_cancellation());
	super::timing::complete_within_backstop("the wake of the waiter", waiter)
		.await
		.expect("waiter task should not panic");
}
