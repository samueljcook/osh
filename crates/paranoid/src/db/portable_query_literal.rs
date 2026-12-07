//! Safe PostgreSQL literal encoding for [`portable_query`](super::portable_query).
//!
//! Implementations reuse [`SimpleQuery`](super::SimpleQuery) escaping.

use super::LiteralEncodingError;
use super::simple_query::{
	encode_array_literal, encode_bool_literal, encode_bytea_literal, encode_f64_literal,
	encode_i16_literal, encode_i32_literal, encode_i64_literal, encode_text_literal,
};
#[cfg(feature = "uuid")]
use crate::contract::constants::PG_TYPE_UUID;
use crate::contract::constants::{
	PG_TYPE_BOOL, PG_TYPE_BYTEA, PG_TYPE_BYTEA_ARRAY, PG_TYPE_DATE, PG_TYPE_FLOAT8, PG_TYPE_INT2,
	PG_TYPE_INT4, PG_TYPE_INT8, PG_TYPE_INT8_ARRAY, PG_TYPE_JSONB, PG_TYPE_TEXT_ARRAY,
	PG_TYPE_TIMESTAMPTZ,
};
use primitives_rs::serialization::json;
use primitives_rs::serialization::json::{JsonError, JsonFormat, JsonLimits, SerializeOptions};

pub(crate) const MAX_PORTABLE_QUERY_JSON_CONTAINER_DEPTH: usize = 100;

/// A Rust value that [`portable_query`](super::portable_query) can render as a safely-escaped
/// Postgres literal in place of a `$n` bind placeholder.
///
/// Encoding fails when a value has no supported PostgreSQL literal representation or
/// exceeds its encoding limits. A failed encoding prevents query execution.
///
/// A [`serde_json::Value`] is rendered as a `jsonb` literal and has at most 100 arrays or objects
/// along any path. A value with 101 or more fails to encode, which means that acceptance does not
/// depend on PostgreSQL's configurable stack depth.
///
/// An [`Option`] renders `None` as a `NULL` with the type that the same type's `Some` rendering
/// has: `NULL::pg_catalog.int8` for `i64`, with values rendered as `(n)::pg_catalog.int8`;
/// `NULL::pg_catalog.bool` for `bool`, with values rendered as `(TRUE)` and
/// `(FALSE)`; and an untyped `NULL` for text, with values rendered as untyped string constants. A
/// `None` is therefore valid wherever a `Some` of the same type is, such as text bound to an
/// enum column.
///
/// Applications cannot implement this trait, so every rendering keeps bound values out of the
/// SQL structure:
///
/// ```compile_fail
/// struct Unchecked;
///
/// impl paranoid::db::PortableQueryArgument for Unchecked {
///     fn encode_portable_query_literal(
///         &self,
///         out: &mut String,
///     ) -> Result<(), paranoid::db::LiteralEncodingError> {
///         out.push_str("1");
///         Ok(())
///     }
///
///     fn encode_portable_query_null(out: &mut String) {
///         out.push_str("NULL");
///     }
/// }
/// ```
pub trait PortableQueryArgument: sealed::Sealed {
	/// Appends `self`, rendered as a Postgres literal, to `out`.
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError>;

	/// Appends the `NULL` that stands for a missing value of this type to `out`, with the type
	/// that the rendering of this type's values has.
	fn encode_portable_query_null(out: &mut String);
}

mod sealed {
	pub trait Sealed {}

	impl<T: Sealed + ?Sized> Sealed for &T {}
	impl<T: Sealed> Sealed for Option<T> {}
	impl<T> Sealed for Vec<T> where [T]: Sealed {}
	impl Sealed for bool {}
	impl Sealed for i16 {}
	impl Sealed for i32 {}
	impl Sealed for i64 {}
	impl Sealed for f64 {}
	impl Sealed for time::OffsetDateTime {}
	impl Sealed for time::Date {}
	impl Sealed for serde_json::Value {}
	#[cfg(feature = "uuid")]
	impl Sealed for uuid::Uuid {}
	impl Sealed for str {}
	impl Sealed for String {}
	impl Sealed for [u8] {}
	impl<const N: usize> Sealed for [u8; N] {}
	impl Sealed for [String] {}
	impl Sealed for [Vec<u8>] {}
	impl Sealed for [i64] {}
	impl Sealed for [Option<i64>] {}
}

/// Appends a `NULL` of `pg_type` to `out`.
fn encode_typed_null(pg_type: &str, out: &mut String) {
	out.push_str("NULL::");
	out.push_str(pg_type);
}

impl<T> PortableQueryArgument for &T
where
	T: PortableQueryArgument + ?Sized,
{
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		(**self).encode_portable_query_literal(out)
	}

	fn encode_portable_query_null(out: &mut String) {
		T::encode_portable_query_null(out);
	}
}

impl<T> PortableQueryArgument for Vec<T>
where
	[T]: PortableQueryArgument,
{
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		self.as_slice().encode_portable_query_literal(out)
	}

	fn encode_portable_query_null(out: &mut String) {
		<[T]>::encode_portable_query_null(out);
	}
}

impl PortableQueryArgument for bool {
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		encode_bool_literal(*self, out);
		Ok(())
	}

	fn encode_portable_query_null(out: &mut String) {
		encode_typed_null(PG_TYPE_BOOL, out);
	}
}

impl PortableQueryArgument for i16 {
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		encode_i16_literal(*self, out);
		Ok(())
	}

	fn encode_portable_query_null(out: &mut String) {
		encode_typed_null(PG_TYPE_INT2, out);
	}
}

impl PortableQueryArgument for i32 {
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		encode_i32_literal(*self, out);
		Ok(())
	}

	fn encode_portable_query_null(out: &mut String) {
		encode_typed_null(PG_TYPE_INT4, out);
	}
}

impl PortableQueryArgument for i64 {
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		encode_i64_literal(*self, out);
		Ok(())
	}

	fn encode_portable_query_null(out: &mut String) {
		encode_typed_null(PG_TYPE_INT8, out);
	}
}

impl PortableQueryArgument for f64 {
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		encode_f64_literal(*self, out);
		Ok(())
	}

	fn encode_portable_query_null(out: &mut String) {
		encode_typed_null(PG_TYPE_FLOAT8, out);
	}
}

impl PortableQueryArgument for time::OffsetDateTime {
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		let formatted = self
			.format(&time::format_description::well_known::Rfc3339)
			.map_err(|_| {
				LiteralEncodingError::new(
					"time::OffsetDateTime could not be formatted as RFC 3339 text",
				)
			})?;
		encode_text_literal(&formatted, out)?;
		out.push_str("::");
		out.push_str(PG_TYPE_TIMESTAMPTZ);
		Ok(())
	}

	fn encode_portable_query_null(out: &mut String) {
		encode_typed_null(PG_TYPE_TIMESTAMPTZ, out);
	}
}

impl PortableQueryArgument for time::Date {
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		let formatted = self
			.format(&time::format_description::well_known::Iso8601::DATE)
			.map_err(|_| {
				LiteralEncodingError::new("time::Date could not be formatted as ISO 8601 text")
			})?;
		encode_text_literal(&formatted, out)?;
		out.push_str("::");
		out.push_str(PG_TYPE_DATE);
		Ok(())
	}

	fn encode_portable_query_null(out: &mut String) {
		encode_typed_null(PG_TYPE_DATE, out);
	}
}

impl PortableQueryArgument for serde_json::Value {
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		// PostgreSQL applies jsonb validation after serde_json escapes control
		// characters in the text representation.
		let formatted = json::serialize_to_vec(
			self,
			SerializeOptions {
				limits: JsonLimits {
					max_size: usize::MAX,
					max_depth: MAX_PORTABLE_QUERY_JSON_CONTAINER_DEPTH,
				},
				format: JsonFormat::Compact,
			},
		)
		.map_err(|error| match error {
			JsonError::TooDeep { .. } => LiteralEncodingError::new(
				"serde_json::Value nests more than 100 arrays or objects along a path",
			),
			_ => LiteralEncodingError::new("serde_json::Value could not be serialized"),
		})?;
		let formatted = String::from_utf8(formatted).expect("serde_json writes UTF-8");
		encode_text_literal(&formatted, out)?;
		out.push_str("::");
		out.push_str(PG_TYPE_JSONB);
		Ok(())
	}

	fn encode_portable_query_null(out: &mut String) {
		encode_typed_null(PG_TYPE_JSONB, out);
	}
}

#[cfg(feature = "uuid")]
impl PortableQueryArgument for uuid::Uuid {
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		encode_text_literal(&self.hyphenated().to_string(), out)?;
		out.push_str("::");
		out.push_str(PG_TYPE_UUID);
		Ok(())
	}

	fn encode_portable_query_null(out: &mut String) {
		encode_typed_null(PG_TYPE_UUID, out);
	}
}

impl PortableQueryArgument for str {
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		encode_text_literal(self, out)
	}

	/// Text renders as an untyped string constant, so its `NULL` is untyped too.
	fn encode_portable_query_null(out: &mut String) {
		out.push_str("NULL");
	}
}

impl PortableQueryArgument for String {
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		self.as_str().encode_portable_query_literal(out)
	}

	fn encode_portable_query_null(out: &mut String) {
		str::encode_portable_query_null(out);
	}
}

impl PortableQueryArgument for [u8] {
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		encode_bytea_literal(self, out);
		Ok(())
	}

	fn encode_portable_query_null(out: &mut String) {
		encode_typed_null(PG_TYPE_BYTEA, out);
	}
}

impl<const N: usize> PortableQueryArgument for [u8; N] {
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		self.as_slice().encode_portable_query_literal(out)
	}

	fn encode_portable_query_null(out: &mut String) {
		<[u8]>::encode_portable_query_null(out);
	}
}

impl<T> PortableQueryArgument for Option<T>
where
	T: PortableQueryArgument,
{
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		match self {
			Some(value) => value.encode_portable_query_literal(out),
			None => {
				T::encode_portable_query_null(out);
				Ok(())
			}
		}
	}

	fn encode_portable_query_null(out: &mut String) {
		T::encode_portable_query_null(out);
	}
}

impl PortableQueryArgument for [String] {
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		encode_array_literal(
			self,
			PG_TYPE_TEXT_ARRAY,
			false,
			|element, out| element.as_str().encode_portable_query_literal(out),
			out,
		)
	}

	fn encode_portable_query_null(out: &mut String) {
		encode_typed_null(PG_TYPE_TEXT_ARRAY, out);
	}
}

impl PortableQueryArgument for [Vec<u8>] {
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		encode_array_literal(
			self,
			PG_TYPE_BYTEA_ARRAY,
			false,
			|element, out| element.as_slice().encode_portable_query_literal(out),
			out,
		)
	}

	fn encode_portable_query_null(out: &mut String) {
		encode_typed_null(PG_TYPE_BYTEA_ARRAY, out);
	}
}

impl PortableQueryArgument for [i64] {
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		encode_array_literal(
			self,
			PG_TYPE_INT8_ARRAY,
			false,
			|element, out| element.encode_portable_query_literal(out),
			out,
		)
	}

	fn encode_portable_query_null(out: &mut String) {
		encode_typed_null(PG_TYPE_INT8_ARRAY, out);
	}
}

impl PortableQueryArgument for [Option<i64>] {
	fn encode_portable_query_literal(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		encode_array_literal(
			self,
			PG_TYPE_INT8_ARRAY,
			false,
			|element, out| element.encode_portable_query_literal(out),
			out,
		)
	}

	fn encode_portable_query_null(out: &mut String) {
		encode_typed_null(PG_TYPE_INT8_ARRAY, out);
	}
}
