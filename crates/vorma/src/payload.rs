//! Server-side conversion from prepared document state into `vorma-contract`
//! wire payloads and rendering of the initial HTML document.

use primitives_rs::html::escaping::escape_json_text_for_html_script;
use vorma_contract::contract::{
	CRITICAL_CSS_ELEMENT_ID, CSS_BUNDLE_ATTR, DATA_ELEMENT_ID, HEAD_MARKER_NAME,
	HEAD_REGION_ASSETS, HEAD_REGION_ITEMS, ROOT_ELEMENT_ID,
};
use vorma_contract::wire::{DocumentAttrsWire, HeadElWire, HeadItemWire, OrderedObject};

use crate::build_output::ClientModule;
use crate::document::{
	AttrSettings, PreparedDocument, PreparedEl, PreparedHead, PreparedHeadItem,
	create_raw_head_html_key, render_head_item,
};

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

pub(crate) fn to_document_attrs_wire(document: &PreparedDocument) -> DocumentAttrsWire<'_> {
	DocumentAttrsWire {
		html: OrderedObject(document.html_attrs.resolve().collect()),
		head: OrderedObject(document.head_attrs.resolve().collect()),
		body: OrderedObject(document.body_attrs.resolve().collect()),
	}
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
