use std::collections::BTreeSet;
use std::future::Future;
use std::sync::{Arc, Mutex};
use tokio::sync::{Notify, oneshot};

/// Runs `work` in a task, so it runs to its end when the caller drops the returned future, and
/// returns its output while the caller waits. `abandon_fn` receives the output when the caller no
/// longer waits for it. `in_flight` is held until `work` ends.
pub(super) async fn run_to_end_in_background<T, Work>(
	in_flight: TransactionControlInFlight,
	work: Work,
	abandon_fn: fn(T),
) -> Result<T, sqlx::Error>
where
	T: Send + 'static,
	Work: Future<Output = T> + Send + 'static,
{
	let (sender, receiver) = oneshot::channel();
	tokio::spawn(async move {
		let _in_flight = in_flight;
		if let Err(output) = sender.send(work.await) {
			abandon_fn(output);
		}
	});
	// The sender is gone without an output only when the task ended abnormally, such as when
	// the runtime shuts down.
	receiver.await.map_err(|_| sqlx::Error::WorkerCrashed)
}

/// The transaction-control statements of a pool that are running. Work that must follow a
/// statement that its caller stopped waiting for uses them to wait for the statement to end.
#[derive(Default)]
pub(super) struct TransactionControlTracker {
	state: Mutex<TrackedStatements>,
	ended: Notify,
}

#[derive(Default)]
struct TrackedStatements {
	next_statement_number: u64,
	running: BTreeSet<u64>,
}

/// A running transaction-control statement; the tracker forgets it when this drops.
pub(super) struct TransactionControlInFlight {
	tracker: Arc<TransactionControlTracker>,
	statement_number: u64,
}

impl TransactionControlTracker {
	fn lock_statements(&self) -> std::sync::MutexGuard<'_, TrackedStatements> {
		self.state
			.lock()
			.expect("no code panics while it holds the tracker's lock")
	}

	pub(super) fn register_statement(self: &Arc<Self>) -> TransactionControlInFlight {
		let mut statements = self.lock_statements();
		let statement_number = statements.next_statement_number;
		statements.next_statement_number += 1;
		statements.running.insert(statement_number);
		TransactionControlInFlight {
			tracker: Arc::clone(self),
			statement_number,
		}
	}

	/// The statements that are running now.
	pub(super) fn running_statements(self: &Arc<Self>) -> RunningTransactionControl {
		RunningTransactionControl {
			tracker: Arc::clone(self),
			first_later_statement_number: self.lock_statements().next_statement_number,
		}
	}
}

/// The transaction-control statements of a pool that were running at one moment, including
/// statements that their callers stopped awaiting.
pub(crate) struct RunningTransactionControl {
	tracker: Arc<TransactionControlTracker>,
	first_later_statement_number: u64,
}

impl RunningTransactionControl {
	fn any_still_running(&self) -> bool {
		self.tracker
			.lock_statements()
			.running
			.range(..self.first_later_statement_number)
			.next()
			.is_some()
	}

	/// Runs `run_fn`, and again after every statement of this set has ended when any was running
	/// at the start.
	///
	/// Cleanup that depends on the outcome of such a statement, such as the release of a claim
	/// that the statement may commit, needs both runs: the first finds what the statement
	/// already made durable even when the database never answers the statement, and the second
	/// finds what a statement still in flight makes durable later. `run_fn` must change nothing
	/// when it finds nothing to clean up.
	pub(crate) async fn run_now_and_after_they_end<RunFn, RunFuture>(self, run_fn: RunFn)
	where
		RunFn: Fn() -> RunFuture,
		RunFuture: Future<Output = ()>,
	{
		run_fn().await;
		if !self.any_still_running() {
			return;
		}
		loop {
			let ended = self.tracker.ended.notified();
			tokio::pin!(ended);
			ended.as_mut().enable();
			if !self.any_still_running() {
				break;
			}
			ended.await;
		}
		run_fn().await;
	}
}

impl Drop for TransactionControlInFlight {
	fn drop(&mut self) {
		self.tracker
			.lock_statements()
			.running
			.remove(&self.statement_number);
		self.tracker.ended.notify_waiters();
	}
}
