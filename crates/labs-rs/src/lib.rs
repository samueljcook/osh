//! Application libraries built on the independent `primitives-rs` facilities.
//!
//! Enable `local-env-vault` for Unix encrypted environment storage, or
//! `local-env-vault-cli` for its interactive command wrapper.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub(crate) mod contract;
#[cfg(all(unix, feature = "local-env-vault"))]
pub mod local_env_vault;

#[doc(hidden)]
#[allow(missing_docs)]
pub mod __internal {
	#[allow(unused_imports)]
	pub mod contract {
		pub use crate::contract::*;
	}
}
