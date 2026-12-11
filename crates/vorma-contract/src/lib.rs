//! Shared URL-path wire codec, protocol constants, and wire payload types for Vorma crates.
//!
//! This crate is an internal implementation crate of `vorma`. Application
//! developers should depend on `vorma` instead of depending on this crate
//! directly.
//!
//! Pattern declarations and the values of params and splats are logical Unicode strings; HTTP and
//! browser matchers operate on one canonical percent-encoded path spelling. The
//! conversion operates on individual segments, so an encoded slash remains data
//! in one segment instead of becoming a routing separator. Param and splat
//! values are decoded only after a pattern has been selected.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod contract;
pub mod dev_assets;
pub mod search;
pub mod wire;

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::LazyLock;

use primitives_rs::path_matcher::{
	FlatPattern, FlatPatternLanguage, FlatPatternOptions, NestedPattern, NestedPatternLanguage,
	NestedPatternOptions, Pattern, PatternComparison, Segment, compare_matching_patterns,
	patterns_can_match_one_path,
};

use contract::{CompiledPatternMetadata, DeclarationContractBody, ImmediatePackContract};

const HEX: &[u8; 16] = b"0123456789ABCDEF";

pub use contract::{DYNAMIC_PARAM_PREFIX, INDEX_SEGMENT, SPLAT_SEGMENT};

/// Compiles a view declaration using Vorma's nested route syntax.
pub fn compile_view_pattern(pattern: &str) -> Result<NestedPattern, String> {
	static LANGUAGE: LazyLock<NestedPatternLanguage> = LazyLock::new(|| {
		NestedPatternLanguage::new(NestedPatternOptions {
			dynamic_param_prefix: DYNAMIC_PARAM_PREFIX,
			splat_segment_identifier: SPLAT_SEGMENT,
			explicit_index_segment_identifier: INDEX_SEGMENT.to_owned(),
		})
		.expect("Vorma's nested pattern language is valid")
	});
	let wire = canonicalize_pattern(pattern).map_err(|error| error.to_string())?;
	LANGUAGE
		.compile_pattern(&wire)
		.map_err(|error| error.to_string())
}

/// Compiles an API endpoint or middleware filter using Vorma's flat route syntax.
pub fn compile_api_pattern(pattern: &str) -> Result<FlatPattern, String> {
	static LANGUAGE: LazyLock<FlatPatternLanguage> = LazyLock::new(|| {
		FlatPatternLanguage::new(FlatPatternOptions {
			dynamic_param_prefix: DYNAMIC_PARAM_PREFIX,
			splat_segment_identifier: SPLAT_SEGMENT,
		})
		.expect("Vorma's flat pattern language is valid")
	});
	let wire = canonicalize_pattern(pattern).map_err(|error| error.to_string())?;
	LANGUAGE
		.compile_pattern(&wire)
		.map_err(|error| error.to_string())
}

/// Returns each declared view's chain of positions, including itself, in
/// outermost-to-innermost order. Each index refers to the input order.
/// Index and splat views terminate a chain and can never be ancestors.
pub fn view_ancestor_chains<'a>(
	patterns: impl Iterator<Item = &'a NestedPattern> + Clone,
) -> Vec<Vec<usize>> {
	let branches: HashMap<_, _> = patterns
		.clone()
		.enumerate()
		.filter_map(|(index, pattern)| {
			let segments = pattern.as_pattern().segments();
			(!matches!(segments.last(), Some(Segment::Index | Segment::Splat)))
				.then_some((segments, index))
		})
		.collect();
	patterns
		.enumerate()
		.map(|(index, pattern)| {
			let segments = pattern.as_pattern().segments();
			let terminal = matches!(segments.last(), Some(Segment::Index | Segment::Splat));
			let depth = segments.len() - usize::from(terminal);
			let mut chain: Vec<_> = (0..=depth)
				.filter_map(|end| branches.get(&segments[..end]).copied())
				.collect();
			if terminal {
				chain.push(index);
			}
			chain
		})
		.collect()
}

/// Computes registered non-pack view and `GET` API endpoint patterns that are
/// more specific than at least one route inside `pack` and can match the same
/// path, so the client's local pack matcher never mis-matches a non-pack
/// sibling against a dynamic or splat pack route.
pub fn compute_immediate_pack_shadow_patterns(
	contract: &DeclarationContractBody,
	pack: &ImmediatePackContract,
) -> Result<Vec<CompiledPatternMetadata>, String> {
	let pack_route_set: HashSet<&str> = pack.route_patterns.iter().map(String::as_str).collect();
	let mut pack_compiled = Vec::with_capacity(pack.route_patterns.len());
	for pattern in &pack.route_patterns {
		pack_compiled.push(compile_view_pattern(pattern)?);
	}

	let mut candidates: Vec<(Pattern, bool)> = Vec::new();
	for pattern in contract
		.view_loaders
		.iter()
		.map(|view| view.pattern.as_str())
		.chain(
			contract
				.client_views
				.iter()
				.map(|view| view.pattern.as_str()),
		) {
		if pack_route_set.contains(pattern) {
			continue;
		}
		candidates.push((compile_view_pattern(pattern)?.into_pattern(), false));
	}
	for endpoint in &contract.api_endpoints {
		if endpoint.method == "GET" {
			candidates.push((compile_api_pattern(&endpoint.pattern)?.into_pattern(), true));
		}
	}

	let mut shadows_by_segments: HashMap<Vec<Segment>, String> = HashMap::new();
	for (candidate, is_api_endpoint) in &candidates {
		let candidate_is_index = matches!(candidate.segments().last(), Some(Segment::Index));
		let shadows_any_pack_route = pack_compiled.iter().any(|pack_pat| {
			if !patterns_can_match_one_path(PatternComparison {
				left: candidate,
				right: pack_pat.as_pattern(),
			}) {
				return false;
			}
			let ord = compare_matching_patterns(PatternComparison {
				left: candidate,
				right: pack_pat.as_pattern(),
			});
			let pack_is_index = matches!(
				pack_pat.as_pattern().segments().last(),
				Some(Segment::Index)
			);
			ord == Ordering::Less
				|| (ord == Ordering::Equal
					&& (*is_api_endpoint || (candidate_is_index && !pack_is_index)))
		});
		if !shadows_any_pack_route {
			continue;
		}
		let segments: Vec<Segment> = match candidate.segments().split_last() {
			Some((Segment::Index, prefix)) => prefix.to_vec(),
			_ => candidate.segments().to_vec(),
		};
		let canonical_pattern = candidate
			.as_str()
			.strip_suffix(&format!("/{INDEX_SEGMENT}"))
			.map(|prefix| if prefix.is_empty() { "/" } else { prefix })
			.unwrap_or_else(|| candidate.as_str())
			.to_owned();
		shadows_by_segments
			.entry(segments)
			.and_modify(|existing| {
				if canonical_pattern < *existing {
					*existing = canonical_pattern.clone();
				}
			})
			.or_insert(canonical_pattern);
	}

	let mut result: Vec<CompiledPatternMetadata> = shadows_by_segments
		.into_iter()
		.map(|(segments, pattern)| CompiledPatternMetadata {
			pattern: Some(pattern),
			segments,
		})
		.collect();
	result.sort_by(|left, right| left.pattern.cmp(&right.pattern));
	Ok(result)
}

/// Normalizes a request path and query into Vorma's canonical destination string
/// by removing a lone trailing `?` when the query string is empty.
pub fn canonicalize_destination(path_and_query: &str) -> &str {
	match path_and_query.split_once('?') {
		Some((path, "")) => path,
		_ => path_and_query,
	}
}

/// Convert an absolute request pathname into Vorma's canonical matcher wire space.
///
/// The function splits on literal `/` before decoding. Every segment is then
/// strictly percent-decoded, checked as UTF-8, and re-encoded with uppercase
/// escapes. Consequently `%2F` remains data inside one segment. Empty segments
/// remain empty; path matching applies its own normalization rules.
pub fn canonicalize_request_path(path: &str) -> Result<String, PathWireError> {
	if !path.starts_with('/') {
		return Err(PathWireError::PathMustBeAbsolute);
	}

	let mut encoded = String::with_capacity(path.len());
	for (index, segment) in path.split('/').enumerate() {
		if index > 0 {
			encoded.push('/');
		}
		if segment.is_empty() {
			continue;
		}
		let decoded = decode_percent_str(segment)?;
		encode_bytes_into(decoded.as_bytes(), &mut encoded);
	}
	Ok(encoded)
}

/// Convert one logical pattern declaration into canonical matcher wire text.
///
/// `:name` and `*` segments remain matcher grammar. Static segments are
/// encoded as logical text, so a literal `%` in a declaration means a literal
/// percent sign rather than an alternate spelling of some other pattern. Static
/// `.` and `..` segments are rejected because browsers erase them during URL
/// resolution. Param and splat values have the same restriction.
pub fn canonicalize_pattern(pattern: &str) -> Result<String, PathWireError> {
	if !pattern.starts_with('/') {
		return Err(PathWireError::PathMustBeAbsolute);
	}

	let mut encoded = String::with_capacity(pattern.len());
	for (index, segment) in pattern.split('/').enumerate() {
		if index > 0 {
			encoded.push('/');
		}
		if segment.is_empty()
			|| segment.strip_prefix(SPLAT_SEGMENT) == Some("")
			|| segment.starts_with(DYNAMIC_PARAM_PREFIX)
		{
			encoded.push_str(segment);
			continue;
		}
		if segment == "." || segment == ".." {
			return Err(PathWireError::StaticDotSegment {
				segment: segment.to_owned(),
			});
		}
		encode_bytes_into(segment.as_bytes(), &mut encoded);
	}
	Ok(encoded)
}

/// Encode one non-empty logical dynamic or splat value as a single wire segment.
///
/// A slash in `value` becomes `%2F`; it never creates an additional path
/// segment. Exact `.` and `..` values are rejected because URL
/// parsing treats them as navigation segments.
pub fn encode_path_segment(value: &str) -> Result<String, PathWireError> {
	if value.is_empty() {
		return Err(PathWireError::EmptySegment);
	}
	match value {
		"." | ".." => Err(PathWireError::DotSegment {
			value: value.to_owned(),
		}),
		_ => {
			let mut encoded = String::with_capacity(value.len());
			encode_bytes_into(value.as_bytes(), &mut encoded);
			Ok(encoded)
		}
	}
}

/// Decode one matched canonical wire segment back into its logical value.
pub fn decode_path_segment(segment: &str) -> Result<String, PathWireError> {
	if segment.is_empty() {
		return Err(PathWireError::EmptySegment);
	}
	if segment.contains('/') {
		return Err(PathWireError::SegmentContainsLiteralSlash);
	}
	let value = decode_percent_str(segment)?.into_owned();
	if value == "." || value == ".." {
		return Err(PathWireError::DotSegment { value });
	}
	Ok(value)
}

/// A pathname, a param, or a splat value could not be represented in the canonical wire space.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PathWireError {
	/// A request path or pattern did not begin with `/`.
	PathMustBeAbsolute,
	/// A percent sign was not followed by two hexadecimal digits.
	MalformedPercentEncoding {
		/// Segment containing the malformed escape.
		segment: String,
		/// Byte offset of the malformed percent sign within the segment.
		byte_offset: usize,
	},
	/// Percent decoding did not produce valid UTF-8.
	InvalidUtf8 {
		/// Segment with decoded bytes that are not valid UTF-8.
		segment: String,
	},
	/// Params and individual splat values cannot be empty.
	EmptySegment,
	/// A param or splat value is a URL navigation segment that URL parsing would erase.
	DotSegment {
		/// Rejected logical value, either `.` or `..`.
		value: String,
	},
	/// A function expecting one wire segment received a literal `/` separator.
	SegmentContainsLiteralSlash,
	/// A static `.` or `..` declaration would be erased by URL normalization.
	StaticDotSegment {
		/// Rejected static segment.
		segment: String,
	},
}

impl fmt::Display for PathWireError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::PathMustBeAbsolute => f.write_str("path must begin with '/'"),
			Self::MalformedPercentEncoding {
				segment,
				byte_offset,
			} => write!(
				f,
				"malformed percent encoding at byte {byte_offset} of path segment {segment:?}"
			),
			Self::InvalidUtf8 { segment } => {
				write!(f, "percent-decoded path segment is not UTF-8: {segment:?}")
			}
			Self::EmptySegment => f.write_str("path segment cannot be empty"),
			Self::DotSegment { value } => write!(
				f,
				"path segment {value:?} would be erased by URL normalization"
			),
			Self::SegmentContainsLiteralSlash => {
				f.write_str("one path wire segment cannot contain a literal '/' separator")
			}
			Self::StaticDotSegment { segment } => write!(
				f,
				"static path segment {segment:?} is erased by URL dot-segment normalization"
			),
		}
	}
}

impl std::error::Error for PathWireError {}

/// Strictly percent-decodes a UTF-8 string without splitting on `/`.
pub fn decode_percent_str(segment: &str) -> Result<Cow<'_, str>, PathWireError> {
	let Some(mut index) = segment.find('%') else {
		return Ok(Cow::Borrowed(segment));
	};
	let bytes = segment.as_bytes();
	let mut decoded = Vec::with_capacity(bytes.len());
	decoded.extend_from_slice(&bytes[..index]);
	while index < bytes.len() {
		if bytes[index] != b'%' {
			decoded.push(bytes[index]);
			index += 1;
			continue;
		}
		let digits = bytes
			.get(index + 1..index + 3)
			.and_then(|pair| Some((decode_hex_digit(pair[0])?, decode_hex_digit(pair[1])?)));
		let Some((high, low)) = digits else {
			return Err(PathWireError::MalformedPercentEncoding {
				segment: segment.to_owned(),
				byte_offset: index,
			});
		};
		decoded.push((high << 4) | low);
		index += 3;
	}
	String::from_utf8(decoded)
		.map(Cow::Owned)
		.map_err(|_| PathWireError::InvalidUtf8 {
			segment: segment.to_owned(),
		})
}

fn decode_hex_digit(byte: u8) -> Option<u8> {
	match byte {
		b'0'..=b'9' => Some(byte - b'0'),
		b'a'..=b'f' => Some(byte - b'a' + 10),
		b'A'..=b'F' => Some(byte - b'A' + 10),
		_ => None,
	}
}

fn encode_bytes_into(bytes: &[u8], encoded: &mut String) {
	for &byte in bytes {
		if is_wire_safe(byte) {
			encoded.push(char::from(byte));
		} else {
			encoded.push('%');
			encoded.push(char::from(HEX[(byte >> 4) as usize]));
			encoded.push(char::from(HEX[(byte & 0x0f) as usize]));
		}
	}
}

fn is_wire_safe(byte: u8) -> bool {
	byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'+')
}
