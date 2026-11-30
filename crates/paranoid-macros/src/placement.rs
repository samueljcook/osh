//! Where a placeholder may stand in a template, and where a template must end.
//!
//! A placeholder stands only in SQL code, outside every string constant, quoted identifier,
//! dollar-quoted string, and comment, and only between two neighbors that keep its rendering a
//! token sequence of its own: on each side the start or the end of the template, an ASCII white
//! space character of SQL, or a character of [`ALLOWED_BEFORE`] or [`ALLOWED_AFTER`]. The
//! template itself ends in SQL code, so the text that follows the template in a composed
//! statement starts in SQL code too.
//!
//! A rendering starts with `(`, `"`, or `E'` and ends with `)`, `"`, or a letter, and it
//! contains no `$`, no line break, no `*/`, and no unbalanced quote. None of the allowed
//! neighbors can therefore join the rendering's first or last token, and the rendering leaves
//! the lexical context of the SQL code unchanged. The part of a rendering that varies with the
//! value stays inside one closed group: the parentheses of a number or a bool, the string
//! constant of a byte string, or the quoted identifier of a name. The text that follows the
//! varying part is the same for every value.

use paranoid_sql_lexer::{PgLexError, PgLexeme, PgLexer, is_pg_ascii_whitespace};
use proc_macro2::Span;

use crate::Piece;

/// The characters that may directly precede a placeholder.
///
/// - `(` and `,` are punctuation tokens of their own: a call, a group, a list.
/// - `[` is a punctuation token of its own: an array subscript.
/// - `=`, `<`, `>`, `+`, `-`, `*`, `/`, `%`, and `|` end an operator: a comparison, an
///   assignment, arithmetic, or `||`. PostgreSQL reads an operator as the longest run of
///   operator characters, and a rendering starts with no operator character, so the operator
///   ends with the template's text. A rendering also never starts with `-` or `*`, so `-` and
///   `/` cannot start a comment with it.
pub(crate) const ALLOWED_BEFORE: [char; 12] =
	['(', ',', '[', '=', '<', '>', '+', '-', '*', '/', '%', '|'];

/// The characters that may directly follow a placeholder.
///
/// - `(`, `)`, `,`, and `;` are punctuation tokens of their own: the start or the end of a
///   call's arguments, a group, or a type modifier, a list, the end of a statement.
/// - `[` and `]` are punctuation tokens of their own: an array subscript, an array slice, or
///   the brackets of an array type.
/// - `:` starts a cast (`::`) or separates the bounds of an array slice.
/// - `=`, `<`, `>`, `+`, `-`, `*`, `/`, `%`, and `|` start an operator. A rendering ends with no
///   operator character, so the operator starts with the template's text.
///
/// Each of these characters forms the same tokens after a rendering as after a space, which
/// the rule allows anywhere.
pub(crate) const ALLOWED_AFTER: [char; 16] = [
	'(', ')', ',', ';', '[', ']', ':', '=', '<', '>', '+', '-', '*', '/', '%', '|',
];

/// What directly precedes or follows a placeholder.
enum Neighbor<'a> {
	TemplateBoundary,
	Character(char),
	Placeholder(&'a str),
}

impl Neighbor<'_> {
	fn is_allowed(&self, allowed: &[char]) -> bool {
		match self {
			Self::TemplateBoundary => true,
			Self::Character(character) => {
				(character.is_ascii() && is_pg_ascii_whitespace(*character as u8))
					|| allowed.contains(character)
			}
			Self::Placeholder(_) => false,
		}
	}

	fn describe(&self) -> String {
		match self {
			Self::TemplateBoundary => "the template's boundary".to_owned(),
			Self::Character(character) => format!("{character:?}"),
			Self::Placeholder(name) => format!("the placeholder `{{{name}}}`"),
		}
	}
}

/// Checks that each placeholder stands in SQL code between two allowed neighbors, and that the
/// template ends in SQL code.
pub(crate) fn check_placeholder_placement(pieces: &[Piece], span: Span) -> syn::Result<()> {
	for (index, piece) in pieces.iter().enumerate() {
		match piece {
			Piece::Text(text) => check_fragment(text, pieces.get(index + 1), span)?,
			Piece::Placeholder(name) => {
				let before = index
					.checked_sub(1)
					.map_or(Neighbor::TemplateBoundary, |previous| {
						match &pieces[previous] {
							Piece::Text(text) => text
								.chars()
								.next_back()
								.map_or(Neighbor::TemplateBoundary, Neighbor::Character),
							Piece::Placeholder(other) => Neighbor::Placeholder(other),
						}
					});
				let after = pieces
					.get(index + 1)
					.map_or(Neighbor::TemplateBoundary, |next| match next {
						Piece::Text(text) => text
							.chars()
							.next()
							.map_or(Neighbor::TemplateBoundary, Neighbor::Character),
						Piece::Placeholder(other) => Neighbor::Placeholder(other),
					});
				if !before.is_allowed(&ALLOWED_BEFORE) {
					return Err(syn::Error::new(
						span,
						format!(
							"audited_sql! placeholder `{{{name}}}` directly follows {}; put a space between them",
							before.describe()
						),
					));
				}
				if !after.is_allowed(&ALLOWED_AFTER) {
					return Err(syn::Error::new(
						span,
						format!(
							"audited_sql! placeholder `{{{name}}}` is directly followed by {}; put a space between them",
							after.describe()
						),
					));
				}
			}
		}
	}
	Ok(())
}

/// Each placeholder expands to a complete token sequence. Its adjacent literal fragments
/// must therefore each start and end in SQL code.
fn check_fragment(text: &str, next: Option<&Piece>, span: Span) -> syn::Result<()> {
	// A lexical error ends the scan. A final line comment stays open until a newline.
	let open = match PgLexer::for_template_fragment(text).last() {
		Some(Ok(PgLexeme::Protected(comment))) if comment.starts_with("--") => "a comment",
		None | Some(Ok(_)) => return Ok(()),
		Some(Err(error)) => match error {
			PgLexError::UnterminatedStringLiteral => "a string constant",
			PgLexError::UnterminatedQuotedIdentifier => "a quoted identifier",
			PgLexError::UnterminatedDollarQuotedString => "a dollar-quoted string",
			PgLexError::UnterminatedBlockComment => "a comment",
			PgLexError::TooManyNestedBlockComments => {
				return Err(syn::Error::new(
					span,
					"audited_sql! template contains too many nested block comments",
				));
			}
			PgLexError::AmbiguousDollarAfterNumber => {
				return Err(syn::Error::new(
					span,
					"audited_sql! template has a `$` directly after a number that a letter or `_` follows, which PostgreSQL versions read differently; put a space before the `$`",
				));
			}
			PgLexError::OrdinaryStringBackslash => {
				return Err(syn::Error::new(
					span,
					"audited_sql! template has a backslash in a string constant without the E prefix, which PostgreSQL reads differently under each setting of standard_conforming_strings; write the constant with the E prefix",
				));
			}
			PgLexError::EscapeStringBackslashQuote => {
				return Err(syn::Error::new(
					span,
					"audited_sql! template has a backslash-escaped single quote in an E-prefixed string constant, which PostgreSQL rejects when backslash_quote is off; write two single quotes instead",
				));
			}
		},
	};
	let message = match next {
		Some(Piece::Placeholder(name)) => format!(
			"audited_sql! placeholder `{{{name}}}` is inside {open}; a placeholder must stand in SQL code, outside string constants, quoted identifiers, dollar-quoted strings, and comments"
		),
		_ => format!(
			"audited_sql! template ends inside {open}; a template must end in SQL code, outside string constants, quoted identifiers, dollar-quoted strings, and comments, because text that follows the template would continue it"
		),
	};
	Err(syn::Error::new(span, message))
}
