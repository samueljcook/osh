//! Literal-bound Postgres queries that are safe under **every** connection-pooler mode,
//! including statement-mode pooling, by rendering bound values as escaped SQL literals and
//! sending a single simple-protocol `Query` message.
//!
//! [`portable_query`](super::portable_query) provides the same transport guarantee while
//! preserving familiar `$1`, `$2`, ... template placeholders and fluent `.bind()` calls.
//! This builder is the lower-level composition surface for callers that instead want to
//! interleave explicitly audited SQL fragments with typed literals and do not need
//! placeholder parsing. Both APIs render a parameter-free [`RawSql`] and send one
//! simple-protocol `Query`, so neither has a `Parse`/`Bind` split for a statement-mode
//! pooler to separate across backends.
//!
//! # Injection safety
//!
//! Values are rendered as literals, so encoding correctness *is* injection safety. Every
//! textual value is emitted with Postgres escape-string syntax (`E'...'`), writing `\` as `\\`
//! and `'` as `''`, which is deterministic regardless of the session's
//! `standard_conforming_strings` and `backslash_quote` settings. Byte strings are emitted as `E'\\x<hex>'::pg_catalog.bytea` (hex is `[0-9a-f]` only).
//! Numerics are Rust-typed and rendered without quotes, except that `NaN`/`±∞` use Postgres's
//! `'NaN'` / `'Infinity'` float literals. Every cast names its type as `pg_catalog.<type>`, so a
//! session's `search_path` cannot change which type a literal has. Arrays render with the
//! `ARRAY[...]` constructor so each
//! element flows back through this same encoder, and any type without a dedicated variant
//! (`numeric`, `uuid`, `timestamptz`, `jsonb`, enums, domains, …) goes through
//! [`PgLiteral::TextCast`], where the value text is escaped identically. A cast target
//! type name is *structure*, so — like every other SQL fragment that this builder accepts — it is
//! an [`AuditedSql`](super::AuditedSql), never interpolated from a runtime string. The *only*
//! thing that this encoder rejects is a NUL byte in text, which Postgres text cannot store.
//! There is deliberately no `$n` placeholder parsing.
//!
//! # Joins
//!
//! [`SimpleQuery`] writes one space between each piece that it appends, a fragment or a
//! literal, and the piece before it. Every fragment ends in SQL code because
//! [`audited_sql!`](crate::audited_sql) rejects a template that ends inside a string constant,
//! a quoted identifier, a dollar-quoted string, or a comment. A space ends every other token,
//! so the last token of one piece never continues into the first token of the next. The one
//! join that a space does not prevent is PostgreSQL's continuation of a string constant: a text
//! literal and a following fragment that starts with white space that contains a line break,
//! and then a string constant, form one string constant. The literal's quotes are doubled, and
//! the fragment's constant contains no backslash, so that constant ends at the fragment's
//! closing quote for every value.
//!
//! The part of a literal that varies with the value stays inside one closed group: the
//! parentheses of a number, of a `bool` (`(TRUE)` or `(FALSE)`), and of [`PgLiteral::Null`]
//! (`(NULL)`), the string constant of a text, a byte string, or a cast value, and the brackets
//! of an array. The text that follows the group is the same for every value, so the value
//! changes no token outside the group. Every literal is an expression: where PostgreSQL's
//! grammar takes a column label or a keyword instead, such as after `.` or `AS`, the literal is
//! a syntax error for every value. Inside a literal, the type fragment of [`PgLiteral::TextCast`] or
//! [`PgLiteral::Array`] follows `::` and precedes `[]`, `,`, `]`, or the end of the literal.
//! No neighboring token continues into these tokens, and no fragment ends inside a constant, an
//! identifier, or a comment, so the type fragment joins no other token either.

use std::fmt::Write as _;

use sqlx::RawSql;

use super::AuditedSql;
use super::LiteralEncodingError;
use crate::contract::constants::{
	PG_TYPE_BYTEA, PG_TYPE_FLOAT8, PG_TYPE_INT2, PG_TYPE_INT4, PG_TYPE_INT8,
};

/// A typed value to be rendered as a safe Postgres literal by [`SimpleQuery`].
#[derive(Clone, Debug, PartialEq)]
pub enum PgLiteral<'a> {
	/// SQL `NULL`, rendered as `(NULL)`.
	Null,
	/// `boolean`, rendered as `(TRUE)` or `(FALSE)`.
	Bool(bool),
	/// `smallint`.
	I16(i16),
	/// `integer`.
	I32(i32),
	/// `bigint`.
	I64(i64),
	/// `double precision`. `NaN` and `±∞` are rendered as Postgres's special float literals
	/// (`'NaN'`, `'Infinity'`, `'-Infinity'`), which it stores natively. Every value renders as
	/// one parenthesized expression.
	F64(f64),
	/// `text`.
	Text(&'a str),
	/// `bytea`.
	Bytea(&'a [u8]),
	/// A textual value cast to a named Postgres type, e.g. `uuid`, `timestamptz`,
	/// `jsonb`, `numeric`, an enum, or a domain. `value` is escaped exactly like
	/// [`PgLiteral::Text`]; Postgres validates it at cast time. `pg_type` is an
	/// [`AuditedSql`] type name, so any valid form works — multi-word
	/// (`pg_catalog.timestamptz`), array (`pg_catalog.int4[]`), schema-qualified, or quoted.
	/// Qualify built-in types with `pg_catalog` so that the session's `search_path` cannot
	/// change the type. Use for any type without a dedicated variant above.
	TextCast {
		/// The textual value; escaped exactly like [`PgLiteral::Text`].
		value: &'a str,
		/// The Postgres type to cast to, as an [`AuditedSql`] fragment.
		pg_type: AuditedSql,
	},
	/// A Postgres array, rendered with the `ARRAY[...]` constructor so each element is
	/// encoded by this same safe encoder — there are no array-literal quoting rules for a
	/// caller to get wrong. The value is cast to `element_pg_type` + `[]`, which also makes
	/// empty and all-`NULL` arrays unambiguous. Elements may themselves be
	/// [`PgLiteral::Array`] to construct a multidimensional Postgres array
	/// (Postgres itself accepts and stores this correctly), but Postgres requires every
	/// nested sub-array at a given nesting depth to have the same length; a mismatched
	/// nested length is rejected by Postgres at execution time with SQLSTATE `2202E`
	/// (`array_subscript_error`), not silently truncated or reshaped. Note for callers who
	/// intend to read such a value back through sqlx: sqlx has no `PgHasArrayType`
	/// implementation for `Vec<T>`, so a multidimensional array built this way cannot be
	/// decoded as `Vec<Vec<T>>` through sqlx's typed row access; reading it back (for
	/// example via a `::text` cast, or `unnest`) requires a different query shape than a
	/// same-typed insert.
	Array {
		/// The array elements, each encoded as a nested literal.
		elements: &'a [PgLiteral<'a>],
		/// The element type name, as an [`AuditedSql`] fragment (e.g. `pg_catalog.int4`,
		/// `pg_catalog.text`, `pg_catalog.timestamptz`).
		element_pg_type: AuditedSql,
	},
}

impl PgLiteral<'_> {
	fn encode_into(&self, out: &mut String) -> Result<(), LiteralEncodingError> {
		match self {
			Self::Null => out.push_str("(NULL)"),
			Self::Bool(value) => encode_bool_literal(*value, out),
			Self::I16(value) => encode_i16_literal(*value, out),
			Self::I32(value) => encode_i32_literal(*value, out),
			Self::I64(value) => encode_i64_literal(*value, out),
			Self::F64(value) => encode_f64_literal(*value, out),
			Self::Text(value) => encode_text_literal(value, out)?,
			Self::Bytea(value) => encode_bytea_literal(value, out),
			Self::TextCast { value, pg_type } => {
				encode_text_literal(value, out)?;
				out.push_str("::");
				out.push_str(pg_type.as_str());
			}
			Self::Array {
				elements,
				element_pg_type,
			} => {
				encode_array_literal(
					elements,
					element_pg_type.as_str(),
					true,
					|element, out| element.encode_into(out),
					out,
				)?;
			}
		}
		Ok(())
	}
}

/// Emits `ARRAY[e1,e2,...]::pg_type` (appending `[]` when `append_array_brackets` is true).
/// Shared between [`PgLiteral::Array`] and [`PortableQueryArgument`](super::PortableQueryArgument).
pub(super) fn encode_array_literal<T>(
	elements: &[T],
	pg_type: &str,
	append_array_brackets: bool,
	encode_element: impl Fn(&T, &mut String) -> Result<(), LiteralEncodingError>,
	out: &mut String,
) -> Result<(), LiteralEncodingError> {
	out.push_str("ARRAY[");
	for (index, element) in elements.iter().enumerate() {
		if index > 0 {
			out.push(',');
		}
		encode_element(element, out)?;
	}
	out.push_str("]::");
	out.push_str(pg_type);
	if append_array_brackets {
		out.push_str("[]");
	}
	Ok(())
}

/// Emits `value` as `(TRUE)` or `(FALSE)`. The parentheses make the literal an expression for
/// PostgreSQL's grammar so that it can never be a column label: the keyword `TRUE` alone is the
/// label "true" after `.`, after `AS`, and after an output column's expression. Shared with
/// [`portable_query`](super::portable_query)'s literal encoder and the `bool` arguments of
/// [`audited_sql!`](crate::audited_sql) so that every surface renders `boolean` values
/// identically.
pub(super) fn encode_bool_literal(value: bool, out: &mut String) {
	out.push_str(if value { "(TRUE)" } else { "(FALSE)" });
}

// Parenthesized: Postgres's `::` cast binds tighter than unary minus, so an unparenthesized
// negative literal like `-32768::smallint` parses as `-(32768::smallint)` and overflows
// before negation is ever applied. Shared with `portable_query`'s literal encoder so both
// surfaces render integers identically.

/// Emits `value` as `(value)::pg_catalog.int2`.
pub(super) fn encode_i16_literal(value: i16, out: &mut String) {
	write!(out, "({value})::{PG_TYPE_INT2}").expect("write to String is infallible");
}

/// Emits `value` as `(value)::pg_catalog.int4`.
pub(super) fn encode_i32_literal(value: i32, out: &mut String) {
	write!(out, "({value})::{PG_TYPE_INT4}").expect("write to String is infallible");
}

/// Emits `value` as `(value)::pg_catalog.int8`.
pub(super) fn encode_i64_literal(value: i64, out: &mut String) {
	write!(out, "({value})::{PG_TYPE_INT8}").expect("write to String is infallible");
}

/// Emits a finite `value` as `(value::pg_catalog.float8)`, and `NaN`, `+∞`, and `-∞` as
/// Postgres's special float literals in the same form: `('NaN'::pg_catalog.float8)`,
/// `('Infinity'::pg_catalog.float8)`, and `('-Infinity'::pg_catalog.float8)`, which Postgres
/// stores natively. Every value therefore renders as one parenthesized expression, so the token
/// that follows the literal never joins the type name, and the minus sign of a negative value
/// never joins a `-` that precedes the literal into `--`, which starts a SQL comment. The cast is
/// inside the parentheses because PostgreSQL applies a cast before a unary minus:
/// `-0.0::pg_catalog.float8` negates the `float8` zero and keeps negative zero, while
/// `(-0.0)::pg_catalog.float8` negates a `numeric` zero, which has no sign.
/// Shared with [`portable_query`](super::portable_query)'s literal encoder so both surfaces
/// render `double precision` values identically.
pub(super) fn encode_f64_literal(value: f64, out: &mut String) {
	// `{:?}` gives a round-trippable decimal for finite values (e.g. `1.0`, not `1`).
	if value.is_nan() {
		write!(out, "('NaN'::{PG_TYPE_FLOAT8})").expect("write to String is infallible");
	} else if value == f64::INFINITY {
		write!(out, "('Infinity'::{PG_TYPE_FLOAT8})").expect("write to String is infallible");
	} else if value == f64::NEG_INFINITY {
		write!(out, "('-Infinity'::{PG_TYPE_FLOAT8})").expect("write to String is infallible");
	} else {
		write!(out, "({value:?}::{PG_TYPE_FLOAT8})").expect("write to String is infallible");
	}
}

/// Emits `value` as a Postgres escape-string literal (`E'...'`), writing `\` as `\\` and `'` as
/// `''`.
///
/// Escape-string syntax has fixed escaping rules independent of `standard_conforming_strings`.
/// A doubled quote is accepted under every `backslash_quote` setting, whereas that setting
/// rejects `\'` in string literals. The result is therefore safe regardless of those session
/// settings. NUL is rejected because Postgres
/// text cannot contain it. Shared with
/// [`portable_query`](super::portable_query)'s literal encoder so both surfaces render
/// `text` values identically.
pub(super) fn encode_text_literal(
	value: &str,
	out: &mut String,
) -> Result<(), LiteralEncodingError> {
	if value.as_bytes().contains(&0) {
		return Err(LiteralEncodingError::new(
			"text value contains a NUL byte, which Postgres text cannot represent",
		));
	}
	out.push_str("E'");
	for character in value.chars() {
		match character {
			'\\' => out.push_str("\\\\"),
			'\'' => out.push_str("''"),
			other => out.push(other),
		}
	}
	out.push('\'');
	Ok(())
}

/// Emits `bytes` as `E'\x<hex>'::pg_catalog.bytea`. The hex payload is `[0-9a-f]` only, so no
/// escaping of the value is required; the `E'\\x` prefix is escape-string-safe under any
/// `standard_conforming_strings` setting. Shared with [`portable_query`](super::portable_query)'s
/// literal encoder so both surfaces render `bytea` values identically.
pub(super) fn encode_bytea_literal(bytes: &[u8], out: &mut String) {
	out.push_str("E'\\\\x");
	for byte in bytes {
		write!(out, "{byte:02x}").expect("write to String is infallible");
	}
	write!(out, "'::{PG_TYPE_BYTEA}").expect("write to String is infallible");
}

/// Builds a pooler-safe simple-protocol query by interleaving audited SQL fragments with
/// safely-encoded literal values.
///
/// SQL structure comes only from [`AuditedSql`] fragments. The part of each literal that varies
/// with the value is one closed group, and PostgreSQL reads every literal as an expression, so
/// the value of a literal never changes the statement's structure. The builder writes one space between each appended piece and the
/// piece before it so that no token of one piece continues into the next; the module
/// documentation states the rules of these joins. The result is a single [`RawSql`] with no
/// bind parameters.
///
/// ```
/// # use paranoid::db::{SimpleQuery, PgLiteral};
/// let query = SimpleQuery::new()
///     .push_sql(paranoid::audited_sql!("SELECT value FROM app_settings WHERE key ="))
///     .push_literal(PgLiteral::Text("theme"))
///     .and_then(|q| q.push_sql(paranoid::audited_sql!("AND tenant =")).push_literal(PgLiteral::I64(7)))
///     .expect("valid literals");
/// assert_eq!(
///     query.as_sql(),
///     "SELECT value FROM app_settings WHERE key = E'theme' AND tenant = (7)::pg_catalog.int8"
/// );
/// let _raw = query.into_raw_sql();
/// ```
#[derive(Clone, Debug, Default)]
pub struct SimpleQuery {
	sql: String,
}

impl SimpleQuery {
	/// Starts an empty query.
	pub fn new() -> Self {
		Self::default()
	}

	/// Appends an audited SQL fragment (structure, identifiers, operators), after one space when
	/// the query already has text.
	pub fn push_sql(mut self, sql: AuditedSql) -> Self {
		self.separate();
		self.sql.push_str(sql.as_str());
		self
	}

	/// Appends a value rendered as a safe Postgres literal, after one space when the query
	/// already has text.
	///
	/// Returns an error only when the value cannot be represented at all — a NUL byte in text,
	/// which Postgres text cannot store — rather than emitting anything unsafe.
	pub fn push_literal(mut self, literal: PgLiteral<'_>) -> Result<Self, LiteralEncodingError> {
		self.separate();
		literal.encode_into(&mut self.sql)?;
		Ok(self)
	}

	/// Writes the space that separates the next piece from the text before it.
	fn separate(&mut self) {
		if !self.sql.is_empty() {
			self.sql.push(' ');
		}
	}

	/// Returns the assembled SQL text (primarily for tests and diagnostics).
	pub fn as_sql(&self) -> &str {
		&self.sql
	}

	/// Finishes the builder into a simple-protocol [`RawSql`] with no bind parameters.
	///
	/// Uses [`unparameterized_simple_query`](super::unparameterized_simple_query) because the
	/// rendered SQL has no bind parameters.
	pub fn into_raw_sql(self) -> RawSql {
		super::unparameterized_simple_query(sqlx::AssertSqlSafe(self.sql))
	}
}
