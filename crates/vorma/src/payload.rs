//! The two browser payloads and the initial document. A navigation receives
//! the mutable head, the resolved document attributes, and the destination's
//! assets. An initial document expresses those facts as HTML and embeds only
//! page and build facts. Property names are wire spellings.

use primitives_rs::encoding::binary_to_text::ByteEncoding;
use primitives_rs::html::escaping::escape_json_text_for_html_script;
use primitives_rs::path_matcher::Segment;
use serde::Serialize;
use serde::ser::{SerializeMap, Serializer};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

use crate::build_output::ClientModule;
use crate::document::{
	AttrSettings, PreparedDocument, PreparedEl, PreparedHead, PreparedHeadItem,
	create_raw_head_html_key, render_head_item,
};
use crate::outcome::PublicError;
use crate::search::SearchShape;
use vorma_path_wire::contract::{
	CRITICAL_CSS_ELEMENT_ID, CSS_BUNDLE_ATTR, DATA_ELEMENT_ID, HEAD_MARKER_NAME,
	HEAD_REGION_ASSETS, HEAD_REGION_ITEMS, ROOT_ELEMENT_ID,
};

/// Ordered string pairs serialized as one JSON object.
pub(crate) struct OrderedObject<'a>(pub(crate) Vec<(&'a str, &'a str)>);

impl OrderedObject<'_> {
	fn is_empty(&self) -> bool {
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

#[derive(Serialize)]
pub(crate) struct CompiledPatternWire<'a> {
	/// Present when matcher encoding changed the authored spelling.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub(crate) pattern: Option<&'a str>,
	pub(crate) segments: &'a [Segment],
}

/// One matched position. Only successful positions have records.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RouteRecordWire<'a> {
	pub(crate) pattern: &'a str,
	#[serde(skip_serializing_if = "OrderedObject::is_empty")]
	pub(crate) params: OrderedObject<'a>,
	#[serde(skip_serializing_if = "<[String]>::is_empty")]
	pub(crate) splat_values: &'a [String],
	/// Present only for views that define a `clientLoader`, so routes without
	/// a client loader do not transmit matcher segments on the wire.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub(crate) compiled_pattern: Option<CompiledPatternWire<'a>>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub(crate) search_shape: Option<&'a SearchShape>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub(crate) search_input: Option<&'a serde_json::Value>,
	#[serde(skip_serializing_if = "<[String]>::is_empty")]
	pub(crate) client_only_search_params: &'a [String],
	/// The view module; null for a view without a client definition.
	pub(crate) import_url: Option<&'a str>,
	/// Absent for a position without a loader or with a loader that has output
	/// type `()`. Present as `null` when the output is JSON `null`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub(crate) loader_output: Option<&'a RawValue>,
}

/// The HTTP status and optional public error in every failure response.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FailureWire<'a> {
	pub(crate) status: u16,
	#[serde(flatten)]
	pub(crate) public_error: Option<&'a PublicError>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PageFailureWire<'a> {
	pub(crate) index: usize,
	#[serde(flatten)]
	pub(crate) failure: FailureWire<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EndpointErrorEnvelope<'a> {
	pub(crate) failure: FailureWire<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HeadElWire<'a> {
	tag: &'a str,
	#[serde(skip_serializing_if = "OrderedObject::is_empty")]
	attrs: OrderedObject<'a>,
	#[serde(skip_serializing_if = "str::is_empty")]
	html: &'a str,
}

#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum HeadItemWire<'a> {
	El(HeadElWire<'a>),
	#[serde(rename_all = "camelCase")]
	RawHtml {
		raw_html: &'a str,
		key: String,
	},
}

fn to_el_wire(el: &PreparedEl) -> HeadElWire<'_> {
	HeadElWire {
		tag: el.tag(),
		attrs: OrderedObject(
			el.attrs()
				.iter()
				.map(|(name, value)| (name.as_str(), value.as_str()))
				.collect(),
		),
		html: el.inner_html(),
	}
}

pub(crate) fn to_head_wire(head: &PreparedHead) -> Vec<HeadItemWire<'_>> {
	head.items
		.iter()
		.map(|item| match item {
			PreparedHeadItem::El(el) => HeadItemWire::El(to_el_wire(el)),
			PreparedHeadItem::RawHtml(raw_html) => HeadItemWire::RawHtml {
				raw_html,
				key: create_raw_head_html_key(raw_html),
			},
		})
		.collect()
}

/// The resolved attributes of `html`, `head`, and `body`.
#[derive(Serialize)]
pub(crate) struct DocumentAttrsWire<'a> {
	#[serde(skip_serializing_if = "OrderedObject::is_empty")]
	html: OrderedObject<'a>,
	#[serde(skip_serializing_if = "OrderedObject::is_empty")]
	head: OrderedObject<'a>,
	#[serde(skip_serializing_if = "OrderedObject::is_empty")]
	body: OrderedObject<'a>,
}

impl DocumentAttrsWire<'_> {
	fn is_empty(&self) -> bool {
		self.html.is_empty() && self.head.is_empty() && self.body.is_empty()
	}
}

pub(crate) fn to_document_attrs_wire(document: &PreparedDocument) -> DocumentAttrsWire<'_> {
	DocumentAttrsWire {
		html: OrderedObject(document.html_attrs.resolve().collect()),
		head: OrderedObject(document.head_attrs.resolve().collect()),
		body: OrderedObject(document.body_attrs.resolve().collect()),
	}
}

/// The matched routes and optional failure shared by both page responses.
#[derive(Serialize)]
pub(crate) struct PageWire<'a> {
	pub(crate) routes: Vec<RouteRecordWire<'a>>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub(crate) failure: Option<PageFailureWire<'a>>,
}

/// A browser navigation payload.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NavPayload<'a> {
	#[serde(flatten)]
	pub(crate) page: PageWire<'a>,
	pub(crate) head: Vec<HeadItemWire<'a>>,
	#[serde(skip_serializing_if = "DocumentAttrsWire::is_empty")]
	pub(crate) document_attrs: DocumentAttrsWire<'a>,
	#[serde(skip_serializing_if = "<[String]>::is_empty")]
	pub(crate) deps: &'a [String],
	#[serde(skip_serializing_if = "<[String]>::is_empty")]
	pub(crate) css_bundles: &'a [String],
}

/// Computes a 32-character lowercase hexadecimal SHA-256 prefix (first 16 bytes)
/// for the canonical request destination (path and query without a lone trailing `?`).
pub fn create_destination_key(path_and_query: &str) -> String {
	let canonical = match path_and_query.split_once('?') {
		Some((path, "")) => path,
		_ => path_and_query,
	};
	let digest = Sha256::digest(canonical.as_bytes());
	ByteEncoding::HexLower.encode(&digest[..16])
}

/// The initial HTML document's bootstrap payload.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BootstrapPayload<'a> {
	#[serde(flatten)]
	pub(crate) page: PageWire<'a>,
	pub(crate) client_build_id: &'a str,
	pub(crate) contract_version: &'a str,
	pub(crate) destination_key: &'a str,
	#[serde(skip_serializing_if = "DocumentAttrsWire::is_empty")]
	pub(crate) document_attrs: DocumentAttrsWire<'a>,
	/// Present only in development.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub(crate) is_dev: bool,
}

/// Ordered, deduplicated assets for a document and for a navigation, which
/// omits the entry's own assets.
pub(crate) struct PreparedAssets {
	pub(crate) document_dep_urls: Vec<String>,
	pub(crate) document_css_bundle_urls: Vec<String>,
	pub(crate) nav_dep_urls: Vec<String>,
	pub(crate) nav_css_bundle_urls: Vec<String>,
}

pub(crate) fn prepare_assets<'a>(
	client_entry: &ClientModule,
	views: impl Iterator<Item = &'a ClientModule> + Clone,
) -> PreparedAssets {
	fn collect<'a, Asset: Clone + PartialEq + 'a>(
		entry: &[Asset],
		views: impl Iterator<Item = &'a [Asset]>,
	) -> (Vec<Asset>, Vec<Asset>) {
		let mut document: Vec<Asset> = Vec::new();
		for asset in entry {
			if !document.contains(asset) {
				document.push(asset.clone());
			}
		}
		let entry_count = document.len();
		for assets in views {
			for asset in assets {
				if !document.contains(asset) {
					document.push(asset.clone());
				}
			}
		}
		let nav = document[entry_count..].to_vec();
		(document, nav)
	}
	let (document_dep_urls, nav_dep_urls) = collect(
		&client_entry.dep_urls,
		views.clone().map(|view| view.dep_urls.as_slice()),
	);
	let (document_css_bundle_urls, nav_css_bundle_urls) = collect(
		&client_entry.css_bundle_urls,
		views.map(|view| view.css_bundle_urls.as_slice()),
	);
	PreparedAssets {
		document_dep_urls,
		document_css_bundle_urls,
		nav_dep_urls,
		nav_css_bundle_urls,
	}
}

/// Everything the initial document renders.
pub(crate) struct DocumentInput<'a> {
	pub(crate) html_attrs: &'a AttrSettings,
	pub(crate) head_attrs: &'a AttrSettings,
	pub(crate) body_attrs: &'a AttrSettings,
	pub(crate) head: &'a PreparedHead,
	pub(crate) critical_css: &'a str,
	pub(crate) dev_head_html: Option<&'a str>,
	pub(crate) dev_body_html: Option<&'a str>,
	pub(crate) css_bundle_urls: &'a [String],
	pub(crate) module_preload_urls: Vec<&'a str>,
	pub(crate) entry_import_url: &'a str,
	pub(crate) payload_json: &'a str,
}

fn render_start_tag(tag: &str, attrs: &AttrSettings) -> String {
	let mut html = format!("<{tag}");
	html.push_str(&attrs.render());
	html.push('>');
	html
}

fn el(tag: &str, attrs: &[(&str, &str)]) -> primitives_rs::html::El {
	use primitives_rs::html::{AttrValue, El};
	let mut el = El::new(tag);
	for (name, value) in attrs {
		// Build-generated asset URLs may use any application-configured scheme.
		let value = match *name {
			"href" | "src" => AttrValue::DangerousRawUrl((*value).to_owned()),
			_ => AttrValue::Text((*value).to_owned()),
		};
		el = el.set_attr(*name, value);
	}
	el
}

fn render_asset_el(el: primitives_rs::html::El) -> String {
	el.render()
		.expect("framework element names and attribute contexts are valid")
}

/// Serializes the fixed document structure after head deduplication.
pub(crate) fn render_document(input: DocumentInput<'_>) -> String {
	let mut assets = Vec::new();
	if !input.critical_css.is_empty() {
		// Critical CSS is the build's own compiled output.
		assets.push(el("style", &[("id", CRITICAL_CSS_ELEMENT_ID)]).add_child(
			primitives_rs::html::Child::DangerousRawCss(input.critical_css.to_owned()),
		));
	}
	for href in input.css_bundle_urls {
		assets.push(el(
			"link",
			&[
				("rel", "stylesheet"),
				("href", href),
				(CSS_BUNDLE_ATTR, href),
			],
		));
	}
	for href in &input.module_preload_urls {
		assets.push(el("link", &[("rel", "modulepreload"), ("href", href)]));
	}
	let join = |items: Vec<String>| items.join("\n");
	let sections = [
		(
			HEAD_REGION_ITEMS,
			join(input.head.items.iter().map(render_head_item).collect()),
		),
		(
			HEAD_REGION_ASSETS,
			join(assets.into_iter().map(render_asset_el).collect()),
		),
	];
	let head_html = sections
		.iter()
		.map(|(region, content)| {
			let marker = render_asset_el(el(
				"meta",
				&[("name", HEAD_MARKER_NAME), ("content", *region)],
			));
			format!("{marker}\n{content}")
		})
		.collect::<Vec<_>>()
		.join("\n");
	let body_html = [
		el("div", &[("id", ROOT_ELEMENT_ID)]),
		el(
			"script",
			&[("id", DATA_ELEMENT_ID), ("type", "application/json")],
		)
		.add_child(primitives_rs::html::Child::DangerousRawJs(
			escape_json_text_for_html_script(input.payload_json),
		)),
		el(
			"script",
			&[("type", "module"), ("src", input.entry_import_url)],
		),
	]
	.into_iter()
	.map(render_asset_el)
	.collect::<Vec<_>>()
	.join("\n");
	[
		"<!doctype html>\n",
		&render_start_tag("html", input.html_attrs),
		&render_start_tag("head", input.head_attrs),
		&head_html,
		input.dev_head_html.unwrap_or_default(),
		"</head>",
		&render_start_tag("body", input.body_attrs),
		&body_html,
		input.dev_body_html.unwrap_or_default(),
		"</body></html>",
	]
	.concat()
}
