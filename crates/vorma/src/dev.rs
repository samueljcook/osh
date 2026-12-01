//! Facts about the running process read from the environment when called.

/// Set to `1` in a process that `vorma dev` started.
const DEV_PROCESS_ENV_VAR: &str = "__VORMA_IS_DEV";

/// Vorma's handler answers a `GET` of this path in development with 200 and
/// its build ID; `vorma dev` treats a process as ready only after that answer.
pub(crate) const READINESS_PATH: &str = "/.vorma/healthz";

/// The development browser loads this stylesheet after a critical CSS edit.
pub(crate) const CRITICAL_CSS_PATH: &str = "/.vorma/critical.css";

/// Whether `vorma dev` started this process.
pub fn is_dev() -> bool {
	std::env::var(DEV_PROCESS_ENV_VAR).is_ok_and(|value| value == "1")
}
