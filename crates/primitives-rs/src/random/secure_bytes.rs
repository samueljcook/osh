//! Cryptographically secure bytes from the platform's random source.
//!
//! Browser WASM applications must enable `getrandom` 0.4's `wasm_js` feature
//! to select its Web Crypto backend.
//!
//! ```
//! use primitives_rs::random::secure_bytes::{fill_random_bytes, generate_random_byte_array};
//!
//! # fn main() -> Result<(), primitives_rs::random::secure_bytes::RandomError> {
//! let nonce: [u8; 24] = generate_random_byte_array()?;
//! let mut buffer = [0_u8; 64];
//! fill_random_bytes(&mut buffer)?;
//! # Ok(())
//! # }
//! ```

use std::error::Error as StdError;
use std::fmt;

use zeroize::{Zeroize, Zeroizing};

/// An error from the platform's secure random source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RandomError {
	source: getrandom::Error,
}

impl RandomError {
	/// Wraps a `getrandom` error.
	pub fn new(source: getrandom::Error) -> Self {
		Self { source }
	}

	/// Returns the underlying `getrandom` error.
	pub fn getrandom_error(&self) -> &getrandom::Error {
		&self.source
	}
}

impl fmt::Display for RandomError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{}", self.source)
	}
}

impl StdError for RandomError {
	fn source(&self) -> Option<&(dyn StdError + 'static)> {
		Some(&self.source)
	}
}

/// Fills the entire buffer with cryptographically secure random bytes.
///
/// On failure, the entire destination is zeroized before the error is returned,
/// including any bytes that the random source wrote before failing. An empty
/// destination succeeds without calling the platform random source.
pub fn fill_random_bytes(bytes: &mut [u8]) -> Result<(), RandomError> {
	fill_random_bytes_with_source(bytes, &mut |destination| {
		getrandom::fill(destination).map_err(RandomError::new)
	})
}

/// Generates a fixed-size array of cryptographically secure random bytes.
///
/// The caller owns the returned bytes and must protect and clear them if they
/// contain a secret. The temporary generation buffer is zeroized on return.
pub fn generate_random_byte_array<const SIZE: usize>() -> Result<[u8; SIZE], RandomError> {
	let mut bytes = Zeroizing::new([0_u8; SIZE]);
	fill_random_bytes(bytes.as_mut())?;
	Ok(*bytes)
}

pub(crate) fn fill_random_bytes_with_source(
	bytes: &mut [u8],
	random_fill_fn: &mut impl FnMut(&mut [u8]) -> Result<(), RandomError>,
) -> Result<(), RandomError> {
	if bytes.is_empty() {
		return Ok(());
	}
	if let Err(error) = random_fill_fn(bytes) {
		bytes.zeroize();
		return Err(error);
	}
	Ok(())
}
