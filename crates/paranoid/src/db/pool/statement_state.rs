use std::fmt;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// A failed statement requires the commit probe even after application savepoint cleanup.
#[derive(Debug)]
pub(super) struct StatementFailureTracker(AtomicBool);

impl StatementFailureTracker {
	pub(super) fn new() -> Self {
		Self(AtomicBool::new(false))
	}

	pub(super) fn note_failure(&self) {
		self.0.store(true, Ordering::Relaxed);
	}

	pub(super) fn has_observed_failure(&self) -> bool {
		self.0.load(Ordering::Relaxed)
	}
}

/// Interruption is irreversible because no later borrow can read the abandoned answer.
pub(super) struct StatementInterruption(AtomicBool);

impl StatementInterruption {
	pub(super) fn new() -> Self {
		Self(AtomicBool::new(false))
	}

	pub(super) fn mark_interrupted(&self) {
		self.0.store(true, Ordering::Release);
	}

	pub(super) fn was_interrupted(&self) -> bool {
		self.0.load(Ordering::Acquire)
	}
}

#[derive(Default)]
enum StateMutationState {
	#[default]
	Ready,
	InFlight {
		unfinished: NonZeroUsize,
	},
	RollbackRequired {
		unfinished: usize,
	},
}

#[derive(Default)]
pub(super) struct StateMutationTracker {
	state: Mutex<StateMutationState>,
}

impl StateMutationTracker {
	pub(super) fn start(self: &Arc<Self>) -> StateMutationCompletion {
		let mut state = self
			.state
			.lock()
			.expect("mutation transitions contain no caller code");
		*state = match *state {
			StateMutationState::Ready => StateMutationState::InFlight {
				unfinished: NonZeroUsize::new(1).expect("one is nonzero"),
			},
			StateMutationState::InFlight { unfinished } => StateMutationState::InFlight {
				unfinished: unfinished
					.checked_add(1)
					.expect("mutation count fits usize"),
			},
			StateMutationState::RollbackRequired { unfinished } => {
				StateMutationState::RollbackRequired {
					unfinished: unfinished
						.checked_add(1)
						.expect("mutation count fits usize"),
				}
			}
		};
		StateMutationCompletion {
			state: StateMutationCompletionState::Pending(Arc::clone(self)),
		}
	}

	fn complete(&self) {
		let mut state = self
			.state
			.lock()
			.expect("mutation transitions contain no caller code");
		*state = match *state {
			StateMutationState::Ready => unreachable!("only pending mutations complete"),
			StateMutationState::InFlight { unfinished } => {
				match NonZeroUsize::new(unfinished.get() - 1) {
					Some(unfinished) => StateMutationState::InFlight { unfinished },
					None => StateMutationState::Ready,
				}
			}
			StateMutationState::RollbackRequired { unfinished } => {
				StateMutationState::RollbackRequired {
					unfinished: unfinished
						.checked_sub(1)
						.expect("only pending mutations complete"),
				}
			}
		};
	}

	fn abandon(&self) {
		let mut state = self
			.state
			.lock()
			.expect("mutation transitions contain no caller code");
		let unfinished = match *state {
			StateMutationState::Ready => unreachable!("only pending mutations are abandoned"),
			StateMutationState::InFlight { unfinished } => unfinished.get() - 1,
			StateMutationState::RollbackRequired { unfinished } => unfinished
				.checked_sub(1)
				.expect("only pending mutations are abandoned"),
		};
		*state = StateMutationState::RollbackRequired { unfinished };
	}

	pub(super) fn requires_rollback(&self) -> bool {
		!matches!(
			*self
				.state
				.lock()
				.expect("mutation transitions contain no caller code"),
			StateMutationState::Ready
		)
	}
}

/// Completion of one state mutation; abandoning it requires transaction rollback.
pub(crate) struct StateMutationCompletion {
	state: StateMutationCompletionState,
}

enum StateMutationCompletionState {
	Pending(Arc<StateMutationTracker>),
	Completed,
}

impl StateMutationCompletion {
	/// Confirms that mutation or rejection cleanup has completed.
	pub(crate) fn complete(&mut self) {
		if let StateMutationCompletionState::Pending(tracker) = &self.state {
			tracker.complete();
			self.state = StateMutationCompletionState::Completed;
		}
	}
}

impl Drop for StateMutationCompletion {
	fn drop(&mut self) {
		if let StateMutationCompletionState::Pending(tracker) = &self.state {
			tracker.abandon();
		}
	}
}

#[derive(Debug, thiserror::Error)]
#[error("transaction cannot commit because a state mutation was abandoned")]
pub(super) struct AbandonedStateMutationError;

/// A timeout holder can poison a transaction without retaining its mutable query borrow.
#[derive(Clone)]
pub(crate) struct StatementInterruptionMarker {
	interrupted: Arc<StatementInterruption>,
}

impl fmt::Debug for StatementInterruptionMarker {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter
			.debug_struct("StatementInterruptionMarker")
			.finish_non_exhaustive()
	}
}

impl StatementInterruptionMarker {
	pub(super) fn new(interrupted: Arc<StatementInterruption>) -> Self {
		Self { interrupted }
	}

	pub(crate) fn mark_interrupted(&self) {
		self.interrupted.mark_interrupted();
	}

	pub(crate) fn arm(self) -> StatementInterruptionGuard {
		StatementInterruptionGuard {
			state: StatementInterruptionGuardState::Armed(self),
		}
	}
}

/// Marks an interrupted borrowed-transaction operation before its query borrow is released.
pub(crate) struct StatementInterruptionGuard {
	state: StatementInterruptionGuardState,
}

enum StatementInterruptionGuardState {
	Armed(StatementInterruptionMarker),
	Completed,
}

impl StatementInterruptionGuard {
	pub(crate) fn complete(&mut self) {
		self.state = StatementInterruptionGuardState::Completed;
	}
}

impl Drop for StatementInterruptionGuard {
	fn drop(&mut self) {
		if let StatementInterruptionGuardState::Armed(marker) = &self.state {
			marker.mark_interrupted();
		}
	}
}

#[derive(Debug, thiserror::Error)]
#[error(
	"transaction connection was discarded after an interrupted statement; server rollback is unconfirmed"
)]
pub(super) struct InterruptedStatementDiscardError;
