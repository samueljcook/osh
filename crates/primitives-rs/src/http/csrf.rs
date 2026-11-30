//! Cross-site request forgery protection.
#[cfg(feature = "cross-origin-protection")]
pub use crate::http::cross_origin_protection;
pub mod server;
