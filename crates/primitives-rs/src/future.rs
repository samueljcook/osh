//! Future polling combinators.

use std::any::Any;
use std::future::Future;
use std::mem;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::task::{Context, Poll};

enum CatchUnwindState<F> {
	Polling(F),
	Completed,
}

enum PollStep<F, T> {
	Pending(F),
	Ready(T),
}

/// Polls an [`Unpin`] future while catching unwinding panics from `poll` and from
/// dropping the inner future when `poll` completes or unwinds. Dropping
/// [`CatchUnwind`] before completion drops the inner future without catching panics.
///
/// Callers that hold an unpinned future can pin it on the stack with [`std::pin::pin!`] or on the
/// heap with [`CatchUnwind::new_boxed`]. Returned panic payloads remain opaque so that callers do
/// not accidentally format secret values from panic messages.
#[must_use = "futures do nothing unless you `.await` or poll them"]
pub struct CatchUnwind<F> {
	state: CatchUnwindState<F>,
}

impl<F> CatchUnwind<F> {
	/// Wraps an [`Unpin`] future so that polling [`CatchUnwind`] catches unwinding panics.
	pub const fn new(future: F) -> Self
	where
		F: Future + Unpin,
	{
		Self {
			state: CatchUnwindState::Polling(future),
		}
	}
}

impl<F: Future> CatchUnwind<Pin<Box<F>>> {
	/// Boxes and pins a future, returning a [`CatchUnwind`] wrapper around the boxed future.
	pub fn new_boxed(future: F) -> Self {
		Self {
			state: CatchUnwindState::Polling(Box::pin(future)),
		}
	}
}

impl<F: Future + Unpin> Future for CatchUnwind<F> {
	type Output = Result<F::Output, Box<dyn Any + Send + 'static>>;

	fn poll(mut self: Pin<&mut Self>, ctx: &mut Context<'_>) -> Poll<Self::Output> {
		let this = self.as_mut().get_mut();
		let CatchUnwindState::Polling(mut future) =
			mem::replace(&mut this.state, CatchUnwindState::Completed)
		else {
			panic!("CatchUnwind polled after completion");
		};
		let result = catch_unwind(AssertUnwindSafe(move || {
			match Pin::new(&mut future).poll(ctx) {
				Poll::Pending => PollStep::Pending(future),
				Poll::Ready(output) => {
					drop(future);
					PollStep::Ready(output)
				}
			}
		}));
		match result {
			Ok(PollStep::Pending(future)) => {
				this.state = CatchUnwindState::Polling(future);
				Poll::Pending
			}
			Ok(PollStep::Ready(output)) => Poll::Ready(Ok(output)),
			Err(payload) => Poll::Ready(Err(payload)),
		}
	}
}
