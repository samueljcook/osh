//! HTTP and JSON wire payload structs shared between the Vorma server runtime,
//! tests, and Rust clients. Property names match Vorma's camelCase JSON wire
//! format.

use primitives_rs::path_matcher::Segment;
use serde::Serialize;
use serde::ser::{SerializeMap, Serializer};
use serde_json::value::RawValue;

use crate::contract::TransitionMode;
use crate::search::SearchShape;

/// Ordered string pairs serialized as one JSON object.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OrderedObject<'a>(pub Vec<(&'a str, &'a str)>);

impl OrderedObject<'_> {
	/// Reports whether this object contains no entries.
	pub fn is_empty(&self) -> bool {
		self.0.is_empty()
	}
}

impl Serialize for OrderedObject<'_> {
	fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		let mut map = serializer.serialize_map(Some(self.0.len()))?;
		for (name, value) in &self.0 {
			map.serialize_entry(name, value)?;
		}
		map.end()
	}
}

/// Wire encoding of one route's compiled nested path matcher pattern.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CompiledPatternWire<'a> {
	/// Present when matcher encoding changed the authored pattern spelling.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub pattern: Option<&'a str>,
	/// Compiled path matcher segments in route order.
	pub segments: &'a [Segment],
}

/// One matched route position on the wire. Only successful positions have records.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteRecordWire<'a> {
	/// Declared route pattern or reserved not-found pattern identifier.
	pub pattern: &'a str,
	/// Decoded dynamic path parameters in pattern order.
	#[serde(skip_serializing_if = "OrderedObject::is_empty")]
	pub params: OrderedObject<'a>,
	/// Decoded splat path segments when the pattern ends with `*`.
	#[serde(skip_serializing_if = "<[String]>::is_empty")]
	pub splat_values: &'a [String],
	/// Present only for views that define a `clientLoader`, so routes without
	/// a client loader do not transmit matcher segments on the wire.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub compiled_pattern: Option<CompiledPatternWire<'a>>,
	/// Server-owned URL search parameter shape when this position parses search input.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub search_shape: Option<&'a SearchShape>,
	/// Parsed URL search input produced by the server for this position.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub search_input: Option<&'a serde_json::Value>,
	/// Client-owned URL search parameter shape when declared on this position.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub client_only_search_shape: Option<&'a SearchShape>,
	/// Published browser view module URL, or `None` (serialized as `null`) for
	/// a view without a client definition.
	pub import_url: Option<&'a str>,
	/// Navigation transition mode declared for this route position; omitted when `"blocking"`.
	#[serde(skip_serializing_if = "TransitionMode::is_blocking")]
	pub transition_mode: TransitionMode,
	/// Present only for `"immediate"` routes to distinguish server-loaded routes
	/// (including `()` output) from client-only routes (`false`).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub has_server_loader: Option<bool>,
	/// Absent for a position without a loader or with a loader that has output
	/// type `()`. Present as `null` when the output is JSON `null`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub loader_output: Option<&'a RawValue>,
}

/// The public part of a handler failure on the wire. The variant names the
/// failure's kind, and the serialized JSON field name follows the variant.
#[derive(Debug, Serialize)]
pub enum PublicError {
	/// The serialized form of a handler's declared error.
	#[serde(rename = "declaredError")]
	Declared(Box<RawValue>),
	/// The serialized form of a task middleware's rejection.
	#[serde(rename = "rejection")]
	Rejection(Box<RawValue>),
}

/// The HTTP status and optional public error in every failure response.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FailureWire<'a> {
	/// HTTP status code of the failure response.
	pub status: u16,
	/// Optional declared error or middleware rejection payload.
	#[serde(flatten)]
	pub public_error: Option<&'a PublicError>,
}

/// A page failure anchored at the first route position index that did not render.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageFailureWire<'a> {
	/// Zero-based index of the failing position in the matched route chain.
	pub index: usize,
	/// Failure status and optional public error payload.
	#[serde(flatten)]
	pub failure: FailureWire<'a>,
}

/// JSON error envelope returned by failed API endpoint responses.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EndpointErrorEnvelope<'a> {
	/// Endpoint failure details.
	pub failure: FailureWire<'a>,
}

/// Structured HTML head element on the navigation wire.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeadElWire<'a> {
	/// HTML element tag name.
	pub tag: &'a str,
	/// Ordered HTML attributes for the element.
	#[serde(skip_serializing_if = "OrderedObject::is_empty")]
	pub attrs: OrderedObject<'a>,
	/// Escaped inner HTML or text content of the element.
	#[serde(skip_serializing_if = "str::is_empty")]
	pub html: &'a str,
}

/// One managed document `<head>` item on the navigation wire.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum HeadItemWire<'a> {
	/// A structured HTML head element.
	El(HeadElWire<'a>),
	/// A raw HTML head fragment with its deduplication key.
	#[serde(rename_all = "camelCase")]
	RawHtml {
		/// Raw HTML markup injected between raw-HTML comment markers.
		raw_html: &'a str,
		/// 32-character lowercase hexadecimal deduplication key.
		key: String,
	},
}

/// Resolved attributes of `<html>`, `<head>`, and `<body>`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DocumentAttrsWire<'a> {
	/// Attributes applied to `<html>`.
	#[serde(skip_serializing_if = "OrderedObject::is_empty")]
	pub html: OrderedObject<'a>,
	/// Attributes applied to `<head>`.
	#[serde(skip_serializing_if = "OrderedObject::is_empty")]
	pub head: OrderedObject<'a>,
	/// Attributes applied to `<body>`.
	#[serde(skip_serializing_if = "OrderedObject::is_empty")]
	pub body: OrderedObject<'a>,
}

impl DocumentAttrsWire<'_> {
	/// Reports whether `html`, `head`, and `body` all have no attributes.
	pub fn is_empty(&self) -> bool {
		self.html.is_empty() && self.head.is_empty() && self.body.is_empty()
	}
}

/// Matched route records and optional failure shared by document and navigation payloads.
#[derive(Debug, Serialize)]
pub struct PageWire<'a> {
	/// Successful route position records in outermost-to-innermost order.
	pub routes: Vec<RouteRecordWire<'a>>,
	/// Failure at the first position that did not render, if any.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub failure: Option<PageFailureWire<'a>>,
}

/// One route entry inside an authorized immediate transition pack on the wire.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImmediatePackRouteWire<'a> {
	/// Declared route pattern.
	pub pattern: &'a str,
	/// Compiled path matcher segments for local pack matching.
	pub compiled_pattern: CompiledPatternWire<'a>,
	/// Whether this route executes a Rust server loader.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub has_server_loader: bool,
	/// Whether this route's client view defines a `clientLoader`.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub has_client_loader: bool,
	/// Server-owned URL search parameter shape when declared.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub search_shape: Option<&'a SearchShape>,
	/// Client-owned URL search parameter shape when declared.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub client_only_search_shape: Option<&'a SearchShape>,
}

/// One authorized immediate transition pack attached to a bootstrap or navigation payload.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImmediatePackWire<'a> {
	/// Unique pack identifier.
	pub id: &'a str,
	/// Registered shell layout pattern whose commit authorized this pack.
	pub shell_pattern: &'a str,
	/// Published URL path of the co-bundled pack ES module entry chunk.
	pub import_url: &'a str,
	/// Published URL paths of static chunk dependencies to preload.
	#[serde(skip_serializing_if = "<[String]>::is_empty")]
	pub dep_urls: &'a [String],
	/// Published URL paths of CSS bundles required by this pack in cascade order.
	#[serde(skip_serializing_if = "<[String]>::is_empty")]
	pub css_bundle_urls: &'a [String],
	/// Immediate routes bundled into this pack.
	pub routes: Vec<ImmediatePackRouteWire<'a>>,
	/// Registered more-specific sibling patterns outside the pack that can shadow
	/// a dynamic or splat route inside this pack.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub shadow_patterns: Vec<CompiledPatternWire<'a>>,
}

/// Browser navigation JSON payload returned for `?vorma-json` requests.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NavPayload<'a> {
	/// Matched routes and optional page failure.
	#[serde(flatten)]
	pub page: PageWire<'a>,
	/// Deduplicated managed `<head>` items.
	pub head: Vec<HeadItemWire<'a>>,
	/// Resolved attributes for `<html>`, `<head>`, and `<body>`.
	#[serde(skip_serializing_if = "DocumentAttrsWire::is_empty")]
	pub document_attrs: DocumentAttrsWire<'a>,
	/// Additional module preload URLs beyond the client entry's static dependencies.
	#[serde(skip_serializing_if = "<[String]>::is_empty")]
	pub deps: &'a [String],
	/// Route-specific CSS bundle URLs beyond the client entry's CSS bundles.
	#[serde(skip_serializing_if = "<[String]>::is_empty")]
	pub css_bundles: &'a [String],
	/// Authorized immediate transition packs whose shell matched and committed in this response.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub immediate_packs: Vec<ImmediatePackWire<'a>>,
}

/// Initial HTML document bootstrap payload embedded in `#vorma-data-json`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapPayload<'a> {
	/// Matched routes and optional page failure.
	#[serde(flatten)]
	pub page: PageWire<'a>,
	/// Deterministic identifier of the active client build.
	pub client_build_id: &'a str,
	/// Server declaration contract hash.
	pub contract_version: &'a str,
	/// Canonical request destination (path and optional non-empty query without a lone trailing `?`).
	pub destination: &'a str,
	/// Resolved attributes for `<html>`, `<head>`, and `<body>`.
	#[serde(skip_serializing_if = "DocumentAttrsWire::is_empty")]
	pub document_attrs: DocumentAttrsWire<'a>,
	/// Present as `true` only for development builds.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub is_dev: bool,
	/// Authorized immediate transition packs whose shell matched and committed in this response.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub immediate_packs: Vec<ImmediatePackWire<'a>>,
}
