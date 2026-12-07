//! Shared RFC 9110 HTTP token and optional-whitespace (OWS) syntax helpers.

#![allow(dead_code)]

/// Whether `byte` is an RFC 9110 `tchar` (token byte).
pub(crate) fn is_http_token_byte(byte: u8) -> bool {
	byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte)
}

/// Returns `text` without leading or trailing HTTP OWS (`SP` / `HTAB`).
pub(crate) fn trim_ows(text: &str) -> &str {
	text.trim_matches([' ', '\t'])
}

/// Returns `text` without leading HTTP OWS (`SP` / `HTAB`).
pub(crate) fn trim_leading_ows(text: &str) -> &str {
	text.trim_start_matches([' ', '\t'])
}

/// Returns `bytes` without leading HTTP OWS (`SP` / `HTAB`).
pub(crate) fn trim_leading_ows_bytes(mut bytes: &[u8]) -> &[u8] {
	while let Some((&first, rest)) = bytes.split_first() {
		if matches!(first, b' ' | b'\t') {
			bytes = rest;
		} else {
			break;
		}
	}
	bytes
}

/// Returns `bytes` without trailing HTTP OWS (`SP` / `HTAB`).
pub(crate) fn trim_trailing_ows_bytes(mut bytes: &[u8]) -> &[u8] {
	while let Some((&last, rest)) = bytes.split_last() {
		if matches!(last, b' ' | b'\t') {
			bytes = rest;
		} else {
			break;
		}
	}
	bytes
}

/// Returns `bytes` without leading or trailing HTTP OWS (`SP` / `HTAB`).
pub(crate) fn trim_ows_bytes(bytes: &[u8]) -> &[u8] {
	trim_trailing_ows_bytes(trim_leading_ows_bytes(bytes))
}
