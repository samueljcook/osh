//! HMAC-SHA512 with complete 64-byte tags.

use ::hmac::{Hmac, KeyInit, Mac};
use ::sha2::Sha512;

/// The authentication tag size in bytes.
pub const TAG_LEN: usize = 64;

/// An incremental HMAC with zeroizing keyed state.
pub struct Authenticator(Hmac<Sha512>);

impl Authenticator {
	/// Starts a MAC with the exact supplied key bytes.
	pub fn new(key: &[u8]) -> Self {
		Self(Hmac::<Sha512>::new_from_slice(key).expect("HMAC accepts any key length"))
	}

	/// Appends bytes without inserting separators or lengths.
	pub fn update(&mut self, bytes: &[u8]) {
		Mac::update(&mut self.0, bytes);
	}

	/// Consumes the stream and returns this algorithm's fixed-length tag.
	pub fn finalize(self) -> [u8; TAG_LEN] {
		let output = zeroize::Zeroizing::new(Mac::finalize(self.0).into_bytes());
		let mut tag = [0; TAG_LEN];
		tag.copy_from_slice(&output[..TAG_LEN]);
		tag
	}

	/// Consumes the stream and verifies an exact-length tag in constant time.
	pub fn verify(self, tag: &[u8; TAG_LEN]) -> Result<(), crate::crypto::VerificationError> {
		Mac::verify(self.0, tag.into()).map_err(|_| crate::crypto::VerificationError)
	}
}

impl std::fmt::Debug for Authenticator {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("Authenticator([redacted])")
	}
}

/// Computes this algorithm's fixed-length HMAC tag over concatenated slices without framing.
pub fn authenticate_parts(key: &[u8], parts: &[&[u8]]) -> [u8; TAG_LEN] {
	let mut authenticator = Authenticator::new(key);
	for part in parts {
		authenticator.update(part);
	}
	authenticator.finalize()
}
