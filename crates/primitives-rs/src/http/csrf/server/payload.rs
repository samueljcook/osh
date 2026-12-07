//! Encrypted CSRF cookie payload serialization and zeroization.

use serde::{Deserialize, Serialize};

use crate::encoding::binary_to_text::{ByteEncoding, DecodeOptions};

use super::{CSRF_NONCE_SIZE, MAX_CSRF_BINDING_SIZE};

/// The encrypted token payload. The nonce and binding serialize as unpadded
/// Base64URL strings, so a token with a binding of [`MAX_CSRF_BINDING_SIZE`]
/// bytes fits in one cookie.
#[derive(Deserialize, Serialize)]
pub(super) struct CsrfCookiePayload {
	#[serde(
		serialize_with = "serialize_base64url",
		deserialize_with = "deserialize_nonce"
	)]
	pub(super) nonce: [u8; CSRF_NONCE_SIZE],
	#[serde(rename = "expires_at_unix")]
	pub(super) expires_at_unix_secs: i64,
	#[serde(
		serialize_with = "serialize_optional_base64url",
		deserialize_with = "deserialize_binding"
	)]
	pub(super) binding: Option<Vec<u8>>,
}

impl CsrfCookiePayload {
	pub(super) fn is_valid(&self, now_unix_secs: i64) -> bool {
		now_unix_secs < self.expires_at_unix_secs
			&& self
				.binding
				.as_ref()
				.is_none_or(|value| !value.is_empty() && value.len() <= MAX_CSRF_BINDING_SIZE)
	}
}

impl Drop for CsrfCookiePayload {
	fn drop(&mut self) {
		use zeroize::Zeroize;
		self.nonce.zeroize();
		if let Some(binding) = &mut self.binding {
			binding.zeroize();
		}
	}
}

fn serialize_base64url<S: serde::Serializer>(
	bytes: &[u8],
	serializer: S,
) -> Result<S::Ok, S::Error> {
	let text = ByteEncoding::Base64UrlUnpadded.encode_zeroizing(bytes);
	serializer.serialize_str(&text)
}

fn serialize_optional_base64url<S: serde::Serializer>(
	bytes: &Option<Vec<u8>>,
	serializer: S,
) -> Result<S::Ok, S::Error> {
	match bytes {
		Some(bytes) => {
			let text = ByteEncoding::Base64UrlUnpadded.encode_zeroizing(bytes);
			serializer.serialize_some(text.as_str())
		}
		None => serializer.serialize_none(),
	}
}

fn deserialize_nonce<'de, D: serde::Deserializer<'de>>(
	deserializer: D,
) -> Result<[u8; CSRF_NONCE_SIZE], D::Error> {
	let text = zeroize::Zeroizing::new(String::deserialize(deserializer)?);
	let mut nonce = zeroize::Zeroizing::new([0; CSRF_NONCE_SIZE]);
	match ByteEncoding::Base64UrlUnpadded.decode_into(&text, &mut *nonce) {
		Ok(CSRF_NONCE_SIZE) => Ok(*nonce),
		_ => Err(serde::de::Error::custom("invalid CSRF token nonce")),
	}
}

fn deserialize_binding<'de, D: serde::Deserializer<'de>>(
	deserializer: D,
) -> Result<Option<Vec<u8>>, D::Error> {
	let Some(text) = Option::<String>::deserialize(deserializer)?.map(zeroize::Zeroizing::new)
	else {
		return Ok(None);
	};
	ByteEncoding::Base64UrlUnpadded
		.decode(
			&text,
			DecodeOptions {
				max_decoded_size: MAX_CSRF_BINDING_SIZE,
			},
		)
		.map(Some)
		.map_err(|_| serde::de::Error::custom("invalid CSRF token binding"))
}
