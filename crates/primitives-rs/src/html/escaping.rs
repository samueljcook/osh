//! Context-specific HTML text escaping.

use std::fmt::Write as _;

pub(crate) fn write_escaped_text(value: &str, out: &mut String) {
	out.reserve(value.len());
	for ch in value.chars() {
		match ch {
			'&' => out.push_str("&amp;"),
			'<' => out.push_str("&lt;"),
			'>' => out.push_str("&gt;"),
			ch => out.push(ch),
		}
	}
}

/// Escape `value` for use as HTML element text content: `&`, `<`, and `>`
/// become character references.
pub fn escape_text_content(value: &str) -> String {
	let mut out = String::with_capacity(value.len());
	write_escaped_text(value, &mut out);
	out
}

pub(crate) fn write_escaped_attr(value: &str, out: &mut String) {
	out.reserve(value.len());
	for ch in value.chars() {
		match ch {
			'&' => out.push_str("&amp;"),
			'"' => out.push_str("&quot;"),
			'<' => out.push_str("&lt;"),
			'>' => out.push_str("&gt;"),
			ch => out.push(ch),
		}
	}
}

/// Escape `value` for use inside a double-quoted HTML attribute value: `&`,
/// `"`, `<`, and `>` become character references.
pub fn escape_attr_value(value: &str) -> String {
	let mut out = String::with_capacity(value.len());
	write_escaped_attr(value, &mut out);
	out
}

pub(crate) fn write_escaped_style(value: &str, inside_noscript: bool, out: &mut String) {
	out.reserve(value.len());
	let mut last = 0;
	for (index, _) in value.match_indices("</") {
		let letter = index + 2;
		let tail = &value.as_bytes()[letter..];
		let escape = if tail
			.get(..5)
			.is_some_and(|s| s.eq_ignore_ascii_case(b"style"))
		{
			if tail[0] == b'S' { "\\53 " } else { "\\73 " }
		} else if inside_noscript
			&& tail
				.get(..8)
				.is_some_and(|s| s.eq_ignore_ascii_case(b"noscript"))
		{
			if tail[0] == b'N' { "\\4e " } else { "\\6e " }
		} else {
			continue;
		};
		out.push_str(&value[last..letter]);
		out.push_str(escape);
		last = letter + 1;
	}
	out.push_str(&value[last..]);
}

/// Escapes CSS text for use as the content of an HTML `<style>` element.
///
/// The result contains no case-insensitive `</style`, so the HTML parser
/// cannot see an end tag inside the content, and the content ends only at the
/// element's own end tag. In every case-insensitive `</style`, the `s` becomes
/// the CSS escape `\73 `, and an `S` becomes `\53 `; the `<`, the `/`, and the
/// letters `tyle` keep their spelling. CSS reads an escaped letter as the
/// letter itself in strings, in `url()` values, and in identifiers, so the
/// stylesheet has the same tokens and the same meaning as `value`. Only the
/// text of a comment changes. Every other character is unchanged, and text
/// without `</style` is returned unchanged, so escaping escaped text changes
/// nothing.
///
/// The function does not sanitize CSS: the stylesheet keeps every rule of
/// `value`.
pub fn escape_style_text_content(value: &str) -> String {
	let mut out = String::with_capacity(value.len());
	write_escaped_style(value, false, &mut out);
	out
}

/// Encode `value` as a JSON string literal that is safe to embed inside an
/// HTML `<script>` element: standard JSON escaping, plus `&`, `<`, `>`,
/// U+2028, and U+2029 as `\u`-escapes so the literal can never form
/// `</script>`, `<!--`, or a raw line separator.
pub fn encode_json_string_for_html_script(value: &str) -> String {
	let mut out = String::with_capacity(value.len() + 2);
	out.push('"');
	for ch in value.chars() {
		match ch {
			'"' => out.push_str("\\\""),
			'\\' => out.push_str("\\\\"),
			'\u{0008}' => out.push_str("\\b"),
			'\u{000C}' => out.push_str("\\f"),
			'\n' => out.push_str("\\n"),
			'\r' => out.push_str("\\r"),
			'\t' => out.push_str("\\t"),
			'&' => out.push_str("\\u0026"),
			'<' => out.push_str("\\u003c"),
			'>' => out.push_str("\\u003e"),
			'\u{2028}' => out.push_str("\\u2028"),
			'\u{2029}' => out.push_str("\\u2029"),
			ch if (ch as u32) < 0x20 => {
				let _ = write!(&mut out, "\\u{:04x}", ch as u32);
			}
			ch => out.push(ch),
		}
	}
	out.push('"');
	out
}

pub(crate) fn write_escaped_json_script(json_text: &str, out: &mut String) {
	if !json_text
		.chars()
		.any(|ch| matches!(ch, '&' | '<' | '>' | '\u{2028}' | '\u{2029}'))
	{
		out.push_str(json_text);
		return;
	}
	out.reserve(json_text.len() + 16);
	for ch in json_text.chars() {
		match ch {
			'&' => out.push_str("\\u0026"),
			'<' => out.push_str("\\u003c"),
			'>' => out.push_str("\\u003e"),
			'\u{2028}' => out.push_str("\\u2028"),
			'\u{2029}' => out.push_str("\\u2029"),
			ch => out.push(ch),
		}
	}
}

/// Escape a complete serialized-JSON text for embedding inside an HTML
/// `<script>` element: `&`, `<`, `>`, U+2028, and U+2029 become
/// `\u`-escapes.
///
/// In valid JSON these characters only ever appear inside string values,
/// never in structural tokens, so a full-text pass is equivalent to
/// per-string escaping. Idempotent for text already using the `\u00..`
/// forms: substitutions target the raw characters, never their escaped
/// spellings. Reach for [`crate::html::escaping::encode_json_string_for_html_script`]
/// instead when encoding one string value rather than a serialized
/// document.
pub fn escape_json_text_for_html_script(json_text: &str) -> String {
	let mut out = String::new();
	write_escaped_json_script(json_text, &mut out);
	out
}
