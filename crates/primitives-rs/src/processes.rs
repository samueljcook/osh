//! Child-process management, local locks, and shutdown notifications.

#[cfg(any(
	windows,
	target_os = "linux",
	target_os = "android",
	target_os = "freebsd",
	target_vendor = "apple"
))]
#[cfg(feature = "child-process")]
pub mod child_processes;
#[cfg(any(unix, windows))]
#[cfg(feature = "process-lock")]
pub mod local_locks;
#[cfg(any(unix, windows))]
#[cfg(feature = "shutdown-signals")]
pub mod shutdown_signals;
