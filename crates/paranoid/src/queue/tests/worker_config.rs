use super::*;

const TEST_RETRY_MAX_BACKOFF: Duration = Duration::from_secs(60 * 60);
const TEST_RETRY_EXPONENTIAL_MULTIPLIER: f64 = 2.0;
const TEST_RETRY_INITIAL_BACKOFF: Duration = Duration::from_secs(2);

fn exponential_policy(
	initial: Duration,
	multiplier: f64,
	max: Duration,
	jitter_fraction: f64,
) -> RetryPolicy {
	RetryPolicy::Exponential {
		initial,
		multiplier,
		max,
		jitter_fraction,
	}
}

fn fixed_policy(delay: Duration, jitter_fraction: f64) -> RetryPolicy {
	RetryPolicy::Fixed {
		delay,
		jitter_fraction,
	}
}

fn jitter_fraction_of(policy: &RetryPolicy) -> f64 {
	match policy {
		RetryPolicy::Fixed {
			jitter_fraction, ..
		}
		| RetryPolicy::Exponential {
			jitter_fraction, ..
		}
		| RetryPolicy::Custom {
			jitter_fraction, ..
		} => *jitter_fraction,
	}
}

#[test]
fn queue_retry_policy_resolution_preserves_explicit_zero_jitter_for_all_modes() {
	let fixed = resolve_queue_retry_policy(fixed_policy(Duration::from_secs(1), 0.0))
		.expect("fixed retry policy with zero jitter");
	assert_eq!(jitter_fraction_of(&fixed), 0.0);

	let exponential = resolve_queue_retry_policy(exponential_policy(
		Duration::from_secs(2),
		2.0,
		Duration::from_secs(30),
		0.0,
	))
	.expect("exponential retry policy with zero jitter");
	assert_eq!(jitter_fraction_of(&exponential), 0.0);

	let custom = resolve_queue_retry_policy(RetryPolicy::Custom {
		backoff_fn: Arc::new(|_, _| Duration::from_secs(1)),
		max: TEST_RETRY_MAX_BACKOFF,
		jitter_fraction: 0.0,
	})
	.expect("custom retry policy with zero jitter");
	assert_eq!(jitter_fraction_of(&custom), 0.0);
}

#[tokio::test]
async fn queue_worker_startup_jitter_wait_is_shutdown_responsive() {
	let shutdown_signal = RuntimeCancellationSignal::new();
	let waiting_task = tokio::spawn({
		let shutdown_signal = shutdown_signal.clone();
		async move {
			wait_for_queue_worker_startup_jitter_delay_or_shutdown(
				&shutdown_signal,
				super::timing::CANNOT_ELAPSE_DURING_A_TEST,
			)
			.await
		}
	});
	// The test runs on one thread, so the task begins its wait when the test yields.
	tokio::task::yield_now().await;
	shutdown_signal.request_cancellation();

	// The delay cannot end during the test, so the wait ends only when the shutdown ends it,
	// and the wait then reports that the worker must not enter its run loop.
	let entered_run_loop = super::timing::complete_within_backstop(
		"the end of the wait for the startup delay after the shutdown",
		waiting_task,
	)
	.await
	.expect("startup jitter wait task should not panic")
	.expect("startup jitter wait should not fail");
	assert!(!entered_run_loop);

	let immediate_start = wait_for_queue_worker_startup_jitter_before_run_loop(
		&RuntimeCancellationSignal::new(),
		Duration::ZERO,
	)
	.await
	.expect("zero startup jitter should not fail");
	assert!(immediate_start);

	assert_eq!(
		compute_queue_worker_startup_jitter_delay(Duration::ZERO)
			.expect("zero startup jitter delay"),
		Duration::ZERO
	);
}

#[test]
fn queue_retry_policy_rejects_invalid_numeric_edges() {
	assert!(matches!(
		resolve_queue_retry_policy(exponential_policy(
			TEST_RETRY_INITIAL_BACKOFF,
			f64::INFINITY,
			TEST_RETRY_MAX_BACKOFF,
			0.2
		)),
		Err(RetryPolicyError::MultiplierInvalid)
	));
	assert!(matches!(
		resolve_queue_retry_policy(exponential_policy(
			TEST_RETRY_INITIAL_BACKOFF,
			2.0,
			TEST_RETRY_MAX_BACKOFF,
			-0.01
		)),
		Err(RetryPolicyError::JitterFractionInvalid)
	));
	assert!(matches!(
		resolve_queue_retry_policy(exponential_policy(
			Duration::from_nanos(1),
			2.0,
			Duration::from_nanos(1),
			0.0
		)),
		Err(RetryPolicyError::MaxBackoffBelowMinimum)
	));

	assert!(matches!(
		resolve_queue_retry_policy(exponential_policy(
			TEST_RETRY_INITIAL_BACKOFF,
			2.0,
			Duration::ZERO,
			0.0
		)),
		Err(RetryPolicyError::MaxBackoffIsZero)
	));
}

#[test]
fn queue_retry_policy_properties_cover_modes_and_numeric_bounds() {
	for jitter_fraction in [0.0, 0.2, 1.0, 2.0] {
		let policy = resolve_queue_retry_policy(exponential_policy(
			TEST_RETRY_INITIAL_BACKOFF,
			TEST_RETRY_EXPONENTIAL_MULTIPLIER,
			TEST_RETRY_MAX_BACKOFF,
			jitter_fraction,
		))
		.expect("finite non-negative jitter is accepted");
		assert_eq!(jitter_fraction_of(&policy), jitter_fraction);
	}
	for jitter_fraction in [f64::NAN, f64::INFINITY, -f64::EPSILON, -1.0] {
		assert!(
			matches!(
				resolve_queue_retry_policy(exponential_policy(
					TEST_RETRY_INITIAL_BACKOFF,
					TEST_RETRY_EXPONENTIAL_MULTIPLIER,
					TEST_RETRY_MAX_BACKOFF,
					jitter_fraction
				)),
				Err(RetryPolicyError::JitterFractionInvalid)
			),
			"jitter fraction {jitter_fraction:?} should be rejected"
		);
	}

	for exponential_multiplier in [1.000_001, 2.0, 10.0] {
		let policy = resolve_queue_retry_policy(exponential_policy(
			TEST_RETRY_INITIAL_BACKOFF,
			exponential_multiplier,
			TEST_RETRY_MAX_BACKOFF,
			0.0,
		))
		.expect("valid exponential multiplier");
		assert!(matches!(
			policy,
			RetryPolicy::Exponential {
				multiplier,
				..
			} if multiplier == exponential_multiplier
		));
	}
	for exponential_multiplier in [f64::NAN, f64::INFINITY, 0.0, 1.0] {
		assert!(
			matches!(
				resolve_queue_retry_policy(exponential_policy(
					TEST_RETRY_INITIAL_BACKOFF,
					exponential_multiplier,
					TEST_RETRY_MAX_BACKOFF,
					0.0
				)),
				Err(RetryPolicyError::MultiplierInvalid)
			),
			"exponential multiplier {exponential_multiplier:?} should be rejected"
		);
	}

	for backoff in [
		Duration::from_nanos(1),
		MIN_RETRY_BACKOFF,
		TEST_RETRY_MAX_BACKOFF,
		Duration::from_secs(60),
	] {
		let normalized = normalize_queue_retry_backoff(backoff, Some(TEST_RETRY_MAX_BACKOFF));
		assert!(normalized >= MIN_RETRY_BACKOFF);
		assert!(normalized <= TEST_RETRY_MAX_BACKOFF);
	}

	let retry_error = TaskError::retryable("retry");
	let fixed = resolve_queue_retry_policy(fixed_policy(Duration::from_millis(5), 0.0))
		.expect("fixed retry policy");
	for retry_count in [0, 1, 10, u32::MAX] {
		assert_eq!(
			compute_queue_retry_backoff(&fixed, retry_count, &retry_error)
				.expect("fixed retry backoff"),
			Duration::from_millis(5)
		);
	}
}

#[test]
fn queue_retry_backoff_computation_covers_clamping_and_saturating_conversion() {
	let retry_error = TaskError::retryable("retry");
	let exponential = resolve_queue_retry_policy(exponential_policy(
		Duration::from_secs(2),
		2.0,
		Duration::from_secs(30),
		0.0,
	))
	.expect("exponential retry policy");
	assert_eq!(
		compute_queue_retry_backoff(&exponential, 1, &retry_error).expect("first backoff"),
		Duration::from_secs(2)
	);
	assert_eq!(
		compute_queue_retry_backoff(&exponential, 3, &retry_error).expect("exponential backoff"),
		Duration::from_secs(8)
	);

	let subsecond_max = resolve_queue_retry_policy(exponential_policy(
		Duration::from_millis(100),
		2.0,
		Duration::from_millis(200),
		0.0,
	))
	.expect("subsecond max retry policy");
	assert_eq!(
		compute_queue_retry_backoff(&subsecond_max, 20, &retry_error)
			.expect("subsecond max backoff"),
		Duration::from_millis(200)
	);

	let large_jitter = resolve_queue_retry_policy(exponential_policy(
		Duration::from_secs(2),
		2.0,
		Duration::from_secs(2),
		2.0,
	))
	.expect("large jitter retry policy");
	for _ in 0..512 {
		let backoff = compute_queue_retry_backoff(&large_jitter, 20, &retry_error)
			.expect("large jitter backoff");
		assert!(backoff >= MIN_RETRY_BACKOFF);
		assert!(backoff <= Duration::from_secs(2));
	}
}

#[test]
fn queue_retry_backoff_clamps_overflowing_and_zero_delays() {
	let retry_error = TaskError::retryable("retry");
	let overflowing = resolve_queue_retry_policy(exponential_policy(
		Duration::from_secs(2),
		f64::MAX,
		Duration::from_secs(2),
		0.0,
	))
	.expect("exponential retry policy with a multiplier that overflows");
	assert_eq!(
		compute_queue_retry_backoff(&overflowing, 20, &retry_error).expect("overflowing backoff"),
		Duration::from_secs(2)
	);

	let zero_custom = resolve_queue_retry_policy(RetryPolicy::Custom {
		backoff_fn: Arc::new(|_, _| Duration::ZERO),
		max: Duration::from_secs(1),
		jitter_fraction: 0.0,
	})
	.expect("custom retry policy");
	assert_eq!(
		compute_queue_retry_backoff(&zero_custom, 1, &retry_error).expect("zero custom backoff"),
		MIN_RETRY_BACKOFF
	);
}

#[test]
fn queue_retry_policy_accepts_waits_up_to_the_longest_retry_backoff() {
	let above = MAX_RETRY_BACKOFF + Duration::from_micros(1);
	resolve_queue_retry_policy(fixed_policy(MAX_RETRY_BACKOFF, 0.0))
		.expect("a fixed delay of the longest backoff");
	for (delay, jitter_fraction) in [
		(above, 0.0),
		(Duration::MAX, 0.0),
		(MAX_RETRY_BACKOFF / 2 + Duration::from_secs(1), 1.0),
	] {
		assert!(
			matches!(
				resolve_queue_retry_policy(fixed_policy(delay, jitter_fraction)),
				Err(RetryPolicyError::FixedDelayTooLarge { .. })
			),
			"a fixed delay of {delay:?} with jitter fraction {jitter_fraction} can exceed the longest backoff"
		);
	}
	resolve_queue_retry_policy(fixed_policy(MAX_RETRY_BACKOFF / 4, 1.0))
		.expect("a fixed delay that its jitter keeps within the longest backoff");

	let exponential = resolve_queue_retry_policy(exponential_policy(
		Duration::from_secs(1),
		2.0,
		MAX_RETRY_BACKOFF,
		0.0,
	))
	.expect("an exponential policy up to the longest backoff");
	let retry_error = TaskError::retryable("retry");
	assert!(
		compute_queue_retry_backoff(&exponential, 100, &retry_error).expect("a late backoff")
			<= MAX_RETRY_BACKOFF
	);
	let custom = |max| RetryPolicy::Custom {
		backoff_fn: Arc::new(|_, _| Duration::MAX),
		max,
		jitter_fraction: 0.5,
	};
	let custom_at_bound = resolve_queue_retry_policy(custom(MAX_RETRY_BACKOFF))
		.expect("a custom policy up to the bound");
	assert!(
		compute_queue_retry_backoff(&custom_at_bound, 1, &retry_error).expect("a custom backoff")
			<= MAX_RETRY_BACKOFF
	);
	for max in [above, Duration::MAX] {
		assert!(matches!(
			resolve_queue_retry_policy(exponential_policy(Duration::from_secs(1), 2.0, max, 0.0)),
			Err(RetryPolicyError::MaxBackoffTooLarge { .. })
		));
		assert!(matches!(
			resolve_queue_retry_policy(custom(max)),
			Err(RetryPolicyError::MaxBackoffTooLarge { .. })
		));
	}
}

#[test]
fn worker_configuration_accepts_database_operation_timeouts_that_postgres_accepts() {
	let recovery = QueueRecoveryPolicy::new(QueueRecoveryPolicyFields {
		stale_threshold: Duration::from_secs(60),
		dead_letters: QueueDeadLetterPolicy::KeepFailed,
	})
	.expect("a valid recovery policy");
	let config = |database_operation_timeout| PgWorkerConfig {
		poll_interval: Duration::from_secs(1),
		startup_jitter_max_delay: Duration::ZERO,
		concurrency: 1,
		execution_heartbeat_interval: Duration::from_secs(5),
		shutdown_grace_period: Duration::from_secs(5),
		database_operation_timeout,
		claim_error_min_backoff: Duration::from_millis(100),
		claim_error_max_backoff: Duration::from_secs(1),
	};
	let longest = WorkerConfig::new(config(MAX_WORKER_DATABASE_OPERATION_TIMEOUT), &recovery)
		.expect("the longest database operation timeout");
	assert_eq!(
		pg_statement_timeout_value(longest.database_operation_timeout),
		"2147483647ms"
	);
	for timeout in [
		MAX_WORKER_DATABASE_OPERATION_TIMEOUT + Duration::from_nanos(1),
		Duration::from_secs(30 * 86_400),
		Duration::MAX,
	] {
		assert!(
			matches!(
				WorkerConfig::new(config(timeout), &recovery),
				Err(WorkerConfigError::DatabaseOperationTimeoutTooLarge { actual, max })
					if actual == timeout && max == MAX_WORKER_DATABASE_OPERATION_TIMEOUT
			),
			"a database operation timeout of {timeout:?} exceeds what PostgreSQL accepts"
		);
	}
}

#[tokio::test]
async fn queue_worker_claim_retry_backoff_wait_is_shutdown_responsive() {
	let shutdown_signal = RuntimeCancellationSignal::new();
	// Polling confirms the local wait is pending before its cancellation or deadline
	// is controlled. No database operation uses this clock.
	let backoff = super::timing::CANNOT_ELAPSE_DURING_A_TEST;
	let wait = wait_for_worker_claim_retry_backoff_or_shutdown(&shutdown_signal, backoff);
	tokio::pin!(wait);
	assert!(futures_util::poll!(wait.as_mut()).is_pending());
	shutdown_signal.request_cancellation();
	super::timing::complete_within_backstop(
		"the end of the wait for the claim backoff after the shutdown",
		wait,
	)
	.await;

	let live_shutdown_signal = RuntimeCancellationSignal::new();
	let wait = wait_for_worker_claim_retry_backoff_or_shutdown(&live_shutdown_signal, backoff);
	tokio::pin!(wait);
	assert!(futures_util::poll!(wait.as_mut()).is_pending());
	super::timing::advance_controlled_runtime_deadline(backoff).await;
	super::timing::complete_within_backstop("the controlled backoff deadline", wait).await;
}
