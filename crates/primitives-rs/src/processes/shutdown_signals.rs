//! Explicit, opt-in operating-system shutdown signal subscriptions.
//!
//! Applications compose [`ShutdownSignalListener::recv`] with their own cleanup and
//! subprocess termination. This module never exits the process or creates a
//! runtime. Tokio's signal handlers remain installed after subscriptions are
//! dropped; dropping a listener does not restore the operating-system default.
//!
//! ```no_run
//! use primitives_rs::processes::shutdown_signals::{ShutdownSignal, ShutdownSignalListener};
//! use tokio_util::sync::CancellationToken;
//!
//! # async fn example() -> Result<(), Box<dyn std::error::Error>> {
//! let cancellation = CancellationToken::new();
//! let mut signals = ShutdownSignalListener::new(&[ShutdownSignal::Interrupt])?;
//! let reason = signals.recv(&cancellation).await?;
//! // The application uses the reason to start its own cleanup.
//! # let _ = reason;
//! # Ok(())
//! # }
//! ```

use std::io;
use tokio_util::sync::CancellationToken;

/// A supported operating-system shutdown signal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShutdownSignal {
	/// Unix SIGINT or Windows console Ctrl+C.
	Interrupt,
	/// Unix SIGTERM.
	#[cfg(unix)]
	Terminate,
	/// Unix SIGHUP.
	#[cfg(unix)]
	Hangup,
	/// Unix SIGQUIT.
	#[cfg(unix)]
	Quit,
	/// Windows console Ctrl+Break.
	#[cfg(windows)]
	Break,
}
/// The event that requested application shutdown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShutdownEvent {
	/// The application cancellation token was cancelled.
	Cancelled,
	/// An explicitly subscribed operating-system signal arrived.
	Signal(ShutdownSignal),
}
/// Subscribing to shutdown signals failed.
#[derive(Debug)]
pub enum ShutdownSignalError {
	/// The requested signal list was empty.
	EmptySignalList,
	/// The requested signal list contained this signal more than once.
	DuplicateSignal(ShutdownSignal),
	/// Registering a signal listener failed.
	Registration(io::Error),
}
impl std::fmt::Display for ShutdownSignalError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Self::EmptySignalList => f.write_str("shutdown signals must be nonempty"),
			Self::DuplicateSignal(signal) => {
				write!(f, "shutdown signal {signal:?} was requested more than once")
			}
			Self::Registration(error) => write!(f, "shutdown signal registration failed: {error}"),
		}
	}
}
impl std::error::Error for ShutdownSignalError {
	fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
		match self {
			Self::Registration(error) => Some(error),
			Self::EmptySignalList | Self::DuplicateSignal(_) => None,
		}
	}
}
/// Owns subscriptions to an explicit, nonempty set of distinct shutdown signals.
pub struct ShutdownSignalListener {
	listeners: Vec<Listener>,
	next_index: usize,
}
struct Listener {
	signal: ShutdownSignal,
	native: NativeListener,
}
#[cfg(unix)]
type NativeListener = tokio::signal::unix::Signal;
#[cfg(windows)]
enum NativeListener {
	Interrupt(tokio::signal::windows::CtrlC),
	Break(tokio::signal::windows::CtrlBreak),
}
impl ShutdownSignalListener {
	/// Installs every requested listener on the active Tokio I/O runtime.
	///
	/// Registration errors are returned without substituting a different signal.
	/// If a later registration fails, Tokio may retain a process-wide handler for
	/// a signal that was registered earlier in this call.
	pub fn new(signals: &[ShutdownSignal]) -> Result<Self, ShutdownSignalError> {
		if signals.is_empty() {
			return Err(ShutdownSignalError::EmptySignalList);
		}
		if let Some(&duplicate) = signals
			.iter()
			.enumerate()
			.find_map(|(index, signal)| signals[..index].contains(signal).then_some(signal))
		{
			return Err(ShutdownSignalError::DuplicateSignal(duplicate));
		}
		if tokio::runtime::Handle::try_current().is_err() {
			return Err(ShutdownSignalError::Registration(io::Error::other(
				"an active Tokio runtime is required",
			)));
		}
		let listeners = signals
			.iter()
			.map(|&signal| {
				Ok(Listener {
					signal,
					native: register(signal)?,
				})
			})
			.collect::<io::Result<_>>()
			.map_err(ShutdownSignalError::Registration)?;
		Ok(Self {
			listeners,
			next_index: 0,
		})
	}
	/// Waits for an explicit signal or cancellation. This wait is cancellation-safe.
	pub async fn recv(&mut self, cancellation: &CancellationToken) -> io::Result<ShutdownEvent> {
		tokio::select! {
			biased;
			_ = cancellation.cancelled() => Ok(ShutdownEvent::Cancelled),
			result = self.recv_signal() => result.map(ShutdownEvent::Signal),
		}
	}

	async fn recv_signal(&mut self) -> io::Result<ShutdownSignal> {
		std::future::poll_fn(|cx| {
			let count = self.listeners.len();
			let start = self.next_index % count;
			for offset in 0..count {
				let index = (start + offset) % count;
				if let std::task::Poll::Ready(received) = self.listeners[index].poll_recv(cx) {
					self.next_index = (index + 1) % count;
					let signal = self.listeners[index].signal;
					return std::task::Poll::Ready(
						received
							.map(|()| signal)
							.ok_or_else(|| io::Error::other("shutdown signal listener closed")),
					);
				}
			}
			std::task::Poll::Pending
		})
		.await
	}
}
impl Listener {
	fn poll_recv(&mut self, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<()>> {
		#[cfg(unix)]
		{
			self.native.poll_recv(cx)
		}
		#[cfg(windows)]
		{
			match &mut self.native {
				NativeListener::Interrupt(signal) => signal.poll_recv(cx),
				NativeListener::Break(signal) => signal.poll_recv(cx),
			}
		}
	}
}
#[cfg(unix)]
fn register(signal: ShutdownSignal) -> io::Result<NativeListener> {
	use tokio::signal::unix::{SignalKind, signal as register};
	register(match signal {
		ShutdownSignal::Interrupt => SignalKind::interrupt(),
		ShutdownSignal::Terminate => SignalKind::terminate(),
		ShutdownSignal::Hangup => SignalKind::hangup(),
		ShutdownSignal::Quit => SignalKind::quit(),
	})
}
#[cfg(windows)]
fn register(signal: ShutdownSignal) -> io::Result<NativeListener> {
	match signal {
		ShutdownSignal::Interrupt => {
			tokio::signal::windows::ctrl_c().map(NativeListener::Interrupt)
		}
		ShutdownSignal::Break => tokio::signal::windows::ctrl_break().map(NativeListener::Break),
	}
}
