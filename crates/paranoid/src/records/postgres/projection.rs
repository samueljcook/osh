//! Canonical PostgreSQL projection wire encoding for native records.
//!
//! Encoded names and text remain lowercase byte hex, including embedded UTF-8 NUL.

use std::collections::BTreeMap;

use primitives_rs::encoding::binary_to_text::{ByteEncoding, DecodeError, DecodeOptions};
use serde::{Deserialize, Serialize};

use crate::records::{IndexFields, IndexScalar, StateTimestampMicros};

#[derive(Deserialize, Serialize)]
#[serde(
	tag = "kind",
	content = "value",
	rename_all = "snake_case",
	deny_unknown_fields
)]
enum ProjectionWire {
	Boolean(bool),
	SignedInteger(i64),
	Timestamp(i64),
	BytewiseText(String),
	Bytes(String),
}

/// Checks true coverage using the strict projection scalar wire owner.
pub fn is_true_coverage_json(encoded: &str) -> bool {
	matches!(
		serde_json::from_str::<ProjectionWire>(encoded),
		Ok(ProjectionWire::Boolean(true))
	)
}

pub fn encode_index_fields(fields: &IndexFields) -> String {
	serde_json::to_string(&ProjectionMap(fields))
		.expect("owned projection scalars and hexadecimal strings serialize as JSON")
}

struct ProjectionMap<'a>(&'a IndexFields);

impl Serialize for ProjectionMap<'_> {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		// Lowercase hexadecimal preserves UTF-8 byte order, so the field map already
		// has the canonical order of the encoded keys.
		serializer.collect_map(self.0.iter().map(|(name, scalar)| {
			let scalar = match scalar {
				IndexScalar::Boolean(value) => ProjectionWire::Boolean(*value),
				IndexScalar::SignedInteger(value) => ProjectionWire::SignedInteger(*value),
				IndexScalar::Timestamp(value) => ProjectionWire::Timestamp(value.as_i64()),
				IndexScalar::BytewiseText(value) => {
					ProjectionWire::BytewiseText(ByteEncoding::HexLower.encode(value.as_bytes()))
				}
				IndexScalar::Bytes(value) => {
					ProjectionWire::Bytes(ByteEncoding::HexLower.encode(value))
				}
			};
			(ByteEncoding::HexLower.encode(name.as_bytes()), scalar)
		}))
	}
}

pub(super) fn decode_index_fields(encoded: &str) -> Result<IndexFields, &'static str> {
	let fields: BTreeMap<String, ProjectionWire> = serde_json::from_str(encoded)
		.map_err(|_| "index map does not contain the declared scalar wire types")?;
	fields
		.into_iter()
		.map(|(name, scalar)| {
			let name = String::from_utf8(decode_hex(&name)?)
				.map_err(|_| "index field name is not UTF-8")?;
			let scalar = match scalar {
				ProjectionWire::Boolean(value) => IndexScalar::Boolean(value),
				ProjectionWire::SignedInteger(value) => IndexScalar::SignedInteger(value),
				ProjectionWire::Timestamp(value) => {
					IndexScalar::Timestamp(StateTimestampMicros::new(value))
				}
				ProjectionWire::BytewiseText(value) => IndexScalar::BytewiseText(
					String::from_utf8(decode_hex(&value)?)
						.map_err(|_| "index text is not UTF-8")?,
				),
				ProjectionWire::Bytes(value) => IndexScalar::Bytes(decode_hex(&value)?),
			};
			Ok((name, scalar))
		})
		.collect()
}

fn decode_hex(encoded: &str) -> Result<Vec<u8>, &'static str> {
	ByteEncoding::HexLower
		.decode(
			encoded,
			DecodeOptions {
				max_decoded_size: usize::MAX,
			},
		)
		.map_err(|error| match error {
			DecodeError::InvalidLength => "index bytes have an incomplete hexadecimal pair",
			DecodeError::InvalidSymbol { .. }
			| DecodeError::NonZeroTrailingBits { .. }
			| DecodeError::InvalidPadding => "index bytes do not use canonical lowercase hexadecimal",
			DecodeError::OutputTooSmall | DecodeError::AllocationFailed => {
				"index bytes exceed maximum decoded size"
			}
		})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn projection_fields_preserve_canonical_bytes_and_round_trip_every_scalar() {
		let fields = IndexFields::from([
			("".to_owned(), IndexScalar::Boolean(true)),
			("a".to_owned(), IndexScalar::SignedInteger(i64::MIN)),
			(
				"a\0".to_owned(),
				IndexScalar::Timestamp(StateTimestampMicros::new(i64::MAX)),
			),
			("z".to_owned(), IndexScalar::BytewiseText("é\0".to_owned())),
			("é".to_owned(), IndexScalar::Bytes(vec![0, 0xff])),
		]);
		let canonical = concat!(
			r#"{"":{"kind":"boolean","value":true},"61":{"kind":"signed_integer","value":-9223372036854775808},"#,
			r#""6100":{"kind":"timestamp","value":9223372036854775807},"7a":{"kind":"bytewise_text","value":"c3a900"},"#,
			r#""c3a9":{"kind":"bytes","value":"00ff"}}"#
		);
		assert_eq!(encode_index_fields(&fields), canonical);
		assert!(
			decode_index_fields(canonical).unwrap() == fields,
			"all scalar values must round-trip through their stored representations"
		);
	}
}
