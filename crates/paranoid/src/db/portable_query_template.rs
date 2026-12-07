//! Splits a `portable_query` SQL template at its `$1`, `$2`, ... bind placeholders, then
//! rewrites the placeholders into pre-rendered literal fragments, so the finished statement
//! carries no bind parameters at all and can be sent as a single simple-protocol `Query`.
//!
//! The template is scanned once, byte-by-byte, keeping every span of SQL verbatim except
//! for placeholder tokens, which become the corresponding entry of `fragments` (1-indexed,
//! matching the order in which `.bind()` was called). Scanning must not mistake a `$`
//! that is part of a string literal, quoted identifier, or comment for a placeholder, so it
//! tracks those constructs precisely enough to skip over them:
//!
//! - `'...'` string literals, with the standard `''` doubled-quote escape. A backslash in an
//!   ordinary string is rejected so lexical boundaries cannot change with the session's
//!   `standard_conforming_strings` setting. Backslash escapes must use an explicit `E'...'`
//!   string, recognized by the literal `E`/`e` immediately preceding the opening quote.
//! - `"..."` quoted identifiers, with the standard `""` doubled-quote escape.
//! - `--` line comments, terminated by a newline or end of input.
//! - `/* ... */` block comments, which Postgres allows to nest, so nesting depth is tracked.
//! - Dollar-quoted strings with matching, case-sensitive delimiters.
//!
//! Dollar-quoted strings (`$$...$$` or `$tag$...$tag$`) and unquoted identifiers retain
//! their literal dollar signs. Only complete `$<digits>` parameter tokens outside
//! protected regions become bind placeholders.
//!
//! Byte-level scanning is safe here because every delimiter that this scanner recognizes (`'`,
//! `"`, `-`, `/`, `*`, `$`, digits, newline) is a single ASCII byte, and UTF-8 continuation
//! bytes (`0x80..=0xBF`) never equal an ASCII byte, so they can never be mistaken for a
//! delimiter mid-codepoint.

use std::ops::Range;

use super::PortableQueryTemplateError;
use super::pg_lexer::{
	PgLexError, PgLexeme, PgLexer, PgLexerOptions, PgLiteralMode, is_identifier_byte,
	is_identifier_start_byte,
};

/// A `portable_query` template split at its `$n` placeholders.
///
/// The parameter count is the highest placeholder index, matching the parameter count that
/// PostgreSQL infers for the extended protocol. Lower positions may remain unreferenced
/// (`$2` with two bound values is valid).
#[derive(Debug)]
pub(super) struct PortableQueryTemplate {
	segments: Vec<Segment>,
	param_count: usize,
}

#[derive(Debug)]
enum Segment {
	Verbatim(Range<usize>),
	/// A placeholder, as its zero-based position in the bound values.
	Param(usize),
}

impl PortableQueryTemplate {
	/// Splits `template` at its `$1`, `$2`, ... bind placeholders.
	pub(super) fn parse(template: &str) -> Result<Self, PortableQueryTemplateError> {
		let mut segments = Vec::new();
		let mut param_count = 0_usize;
		let mut offset = 0_usize;

		let lexer = PgLexer::new(
			template,
			PgLexerOptions {
				literal_mode: PgLiteralMode::Portable,
			},
		);
		for lexeme in lexer {
			match lexeme.map_err(portable_lex_error)? {
				PgLexeme::Protected(text) => {
					let end = offset + text.len();
					push_verbatim(&mut segments, offset..end);
					offset = end;
				}
				PgLexeme::Code(text) => {
					parse_code_placeholders(text, offset, &mut segments, &mut param_count)?;
					offset += text.len();
				}
			}
		}

		Ok(Self {
			segments,
			param_count,
		})
	}

	/// The number of values that the template needs.
	pub(super) fn param_count(&self) -> usize {
		self.param_count
	}

	/// Substitutes `fragments` (in the order of the `.bind()` calls) for the placeholders in
	/// `template`, returning the finished, parameter-free SQL text. The fragment count must equal
	/// the parameter count.
	pub(super) fn render(
		&self,
		template: &str,
		fragments: &[String],
	) -> Result<String, PortableQueryTemplateError> {
		if fragments.len() != self.param_count {
			return Err(PortableQueryTemplateError::new(format!(
				"portable_query SQL template requires {} bind value(s), but {} `.bind()` call(s) were supplied",
				self.param_count,
				fragments.len()
			)));
		}
		let mut out = String::with_capacity(template.len());
		for segment in &self.segments {
			match segment {
				Segment::Verbatim(range) => out.push_str(&template[range.clone()]),
				Segment::Param(position) => out.push_str(&fragments[*position]),
			}
		}
		Ok(out)
	}
}

fn push_verbatim(segments: &mut Vec<Segment>, range: Range<usize>) {
	if range.is_empty() {
		return;
	}
	if let Some(Segment::Verbatim(last)) = segments.last_mut()
		&& last.end == range.start
	{
		last.end = range.end;
		return;
	}
	segments.push(Segment::Verbatim(range));
}

fn parse_code_placeholders(
	code: &str,
	base_offset: usize,
	segments: &mut Vec<Segment>,
	param_count: &mut usize,
) -> Result<(), PortableQueryTemplateError> {
	let bytes = code.as_bytes();
	let mut copied_through = 0_usize;
	let mut index = 0_usize;

	while index < bytes.len() {
		if bytes[index].is_ascii_digit() {
			index += 1;
			while bytes
				.get(index)
				.is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
			{
				index += 1;
			}
			continue;
		}
		if is_identifier_start_byte(bytes[index]) {
			index += 1;
			while bytes
				.get(index)
				.is_some_and(|byte| is_identifier_byte(*byte))
			{
				index += 1;
			}
			continue;
		}
		if bytes[index] != b'$' {
			index += 1;
			continue;
		}

		push_verbatim(
			segments,
			(base_offset + copied_through)..(base_offset + index),
		);
		let digits_start = index + 1;
		let mut digits_end = digits_start;
		while bytes.get(digits_end).is_some_and(u8::is_ascii_digit) {
			digits_end += 1;
		}
		if digits_end == digits_start {
			return Err(PortableQueryTemplateError::new(
				"unsupported `$` construct in portable_query SQL template: expected a `$<digits>` bind placeholder or a complete dollar-quoted string",
			));
		}

		if bytes
			.get(digits_end)
			.is_some_and(|byte| is_identifier_byte(*byte))
		{
			return Err(PortableQueryTemplateError::new(
				"a portable_query bind placeholder must not continue as an identifier",
			));
		}
		let digits = &code[digits_start..digits_end];
		let placeholder_index: usize = digits.parse().map_err(|_| {
			PortableQueryTemplateError::new(format!(
				"bind placeholder `${digits}` is not a valid placeholder index"
			))
		})?;
		if placeholder_index == 0 {
			return Err(PortableQueryTemplateError::new(
				"bind placeholder `$0` is not valid; portable_query placeholders are 1-indexed",
			));
		}
		*param_count = (*param_count).max(placeholder_index);
		segments.push(Segment::Param(placeholder_index - 1));
		index = digits_end;
		copied_through = digits_end;
	}

	push_verbatim(
		segments,
		(base_offset + copied_through)..(base_offset + code.len()),
	);
	Ok(())
}

fn portable_lex_error(error: PgLexError) -> PortableQueryTemplateError {
	let reason = match error {
		PgLexError::UnterminatedStringLiteral => {
			"unterminated string literal in portable_query SQL template"
		}
		PgLexError::OrdinaryStringBackslash => {
			"backslash in an ordinary string literal in portable_query SQL template; use an explicit E-prefixed escape string so scanning is independent of standard_conforming_strings"
		}
		PgLexError::EscapeStringBackslashQuote => {
			"backslash-escaped apostrophe in an escape string in portable_query SQL template; write a doubled apostrophe because the backslash_quote setting decides whether PostgreSQL accepts the backslash form"
		}
		PgLexError::UnterminatedQuotedIdentifier => {
			"unterminated quoted identifier in portable_query SQL template"
		}
		PgLexError::TooManyNestedBlockComments => {
			"too many nested block comments in portable_query SQL template"
		}
		PgLexError::UnterminatedBlockComment => {
			"unterminated block comment in portable_query SQL template"
		}
		PgLexError::UnterminatedDollarQuotedString => {
			"unterminated dollar-quoted string in portable_query SQL template"
		}
		PgLexError::AmbiguousDollarAfterNumber => {
			"dollar-quoted string directly after a numeric token with letters or underscores in portable_query SQL template; put whitespace before the dollar sign because PostgreSQL versions lex this boundary differently"
		}
	};
	PortableQueryTemplateError::new(reason)
}
