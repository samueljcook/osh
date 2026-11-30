use std::sync::Arc;
use std::time::Duration;

use super::worker::model::*;
use super::worker::run_loop::*;
use super::*;

mod timing {
	use std::future::Future;
	use std::time::Duration;

	pub(super) const WAIT_BACKSTOP: Duration = Duration::from_secs(300);
	pub(super) const CANNOT_ELAPSE_DURING_A_TEST: Duration = Duration::from_secs(60 * 60);
	const CHECK_INTERVAL: Duration = Duration::from_millis(10);

	pub(super) async fn wait_until<Check, CheckFuture>(description: &str, mut check: Check)
	where
		Check: FnMut() -> CheckFuture,
		CheckFuture: Future<Output = bool>,
	{
		complete_within_backstop(description, async {
			loop {
				if check().await {
					return;
				}
				tokio::time::sleep(CHECK_INTERVAL).await;
			}
		})
		.await;
	}

	pub(super) async fn complete_within_backstop<Output>(
		description: &str,
		future: impl Future<Output = Output>,
	) -> Output {
		tokio::time::timeout(WAIT_BACKSTOP, future)
			.await
			.unwrap_or_else(|_| panic!("waited {WAIT_BACKSTOP:?} without result for {description}"))
	}

	pub(super) async fn advance_controlled_runtime_deadline(duration: Duration) {
		let _clock = PausedRuntimeClock::pause();
		tokio::time::advance(duration).await;
	}

	struct PausedRuntimeClock {
		runtime: tokio::runtime::Handle,
	}

	impl PausedRuntimeClock {
		fn pause() -> Self {
			let runtime = tokio::runtime::Handle::current();
			tokio::time::pause();
			Self { runtime }
		}
	}

	impl Drop for PausedRuntimeClock {
		fn drop(&mut self) {
			let _runtime = self.runtime.enter();
			tokio::time::resume();
		}
	}
}

fn positional_placeholder_numbers(query: &str) -> Vec<usize> {
	let bytes = query.as_bytes();
	let mut numbers = Vec::new();
	let mut index = 0;
	while index < bytes.len() {
		if bytes[index] != b'$' {
			index += 1;
			continue;
		}
		index += 1;
		let start = index;
		while index < bytes.len() && bytes[index].is_ascii_digit() {
			index += 1;
		}
		if start == index {
			continue;
		}
		let number = query[start..index]
			.parse::<usize>()
			.expect("placeholder digits should fit usize");
		numbers.push(number);
	}
	numbers
}

mod api_and_validation;
mod enqueue;
mod operation_queries;
mod worker_config;
mod worker_runtime;
