//! Configuration and input validation errors for the KV primitive.

use std::time::Duration;

/// A time to live is invalid.
#[derive(Debug, thiserror::Error)]
pub enum TtlError {
	/// A positive TTL must be supplied through `Ttl::expires_after`.
	#[error("KV TTL cannot be zero")]
	Zero,
	/// A positive TTL was below [`crate::kv::MIN_TTL`].
	#[error("KV TTL is below the minimum of {minimum:?}")]
	BelowMinimum {
		/// Minimum accepted positive TTL, [`crate::kv::MIN_TTL`].
		minimum: Duration,
	},
	/// A TTL was too large to bind safely as microseconds.
	#[error("KV TTL is too large")]
	TooLarge,
}

/// A page limit exceeds the supported maximum.
#[derive(Debug, thiserror::Error)]
pub enum PageLimitError {
	/// The page limit exceeded [`crate::kv::MAX_PAGE_LIMIT`].
	#[error("KV page limit is {actual}, maximum is {max}")]
	TooLarge {
		/// Requested scan limit.
		actual: u32,
		/// Maximum accepted scan limit, [`crate::kv::MAX_PAGE_LIMIT`].
		max: u32,
	},
}
