//! The build output that `vorma build` or `vorma dev` writes into the build
//! directory: the build metadata and the published static public assets.
//!
//! In production the build never changes. In development, `vorma dev`
//! republishes the metadata, Vorma reads the metadata again for each request,
//! and a request that starts after a publication uses the new build from
//! start to finish.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use http::HeaderValue;
use primitives_rs::html::escaping::escape_style_text_content;
use primitives_rs::http::csp::{
	csp_sha256_inline_content_hash_source, csp_sha256_inline_hash_sources,
};
use primitives_rs::io::bounded_reads::{ReadError, ReadOptions, read_to_end_async};
use primitives_rs::serialization::json::{JsonError, JsonLimits, deserialize_slice};
use serde::{Deserialize, Deserializer};
use tokio::sync::Mutex;

use crate::skew_protection::{SkewProtection, is_visible_ascii};

/// The format of `metadata.json`. The server refuses a file of another
/// format. The `vorma` package writes the same number as `formatVersion`, in
/// `BUILD_METADATA_FORMAT_VERSION`.
pub const BUILD_METADATA_FORMAT_VERSION: u32 = 1;

/// Maximum byte size of a `metadata.json` file read into memory.
const MAX_BUILD_METADATA_BYTES: usize = 64 * 1024 * 1024;

/// Maximum JSON container depth accepted when parsing `metadata.json`.
const MAX_BUILD_METADATA_DEPTH: usize = 32;

const BUILD_METADATA_JSON_LIMITS: JsonLimits = JsonLimits {
	max_size: MAX_BUILD_METADATA_BYTES,
	max_depth: MAX_BUILD_METADATA_DEPTH,
};

/// One browser module's build-to-runtime projection. A view module's default
/// export is its view. The metadata leaves out a list that is empty.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientModule {
	pub(crate) import_url: String,
	#[serde(default)]
	pub(crate) dep_urls: Vec<String>,
	#[serde(default)]
	pub(crate) css_bundle_urls: Vec<String>,
	/// The static public assets that the module's JavaScript references. A page
	/// preloads the images and fonts among them.
	#[serde(default)]
	pub(crate) referenced_static_public_asset_urls: Vec<String>,
	/// Whether the client view module defines a `clientLoader`. Only views with
	/// a client loader emit `compiledPattern` on the wire.
	#[serde(default)]
	pub(crate) has_client_loader: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RuntimeMode {
	Prod,
	Dev,
}

/// A build ID as Vorma sends it in `x-vorma-client-build-id`: one or more
/// visible ASCII characters, `!` through `~`, so it has no whitespace. The
/// browser client sends the ID back in the same header and compares the
/// header's text with its own ID, and a header carries these characters
/// unchanged.
///
/// The ID cannot be `_`, because a page read with the query parameter
/// `vorma-json=_` names no build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ClientBuildId {
	text: String,
	header_value: HeaderValue,
}

/// The `vorma-json` value with which a page read names no build.
pub(crate) const UNNAMED_BUILD_QUERY_VALUE: &str = "_";

impl ClientBuildId {
	pub(crate) fn parse(text: String) -> Result<Self, String> {
		if text == UNNAMED_BUILD_QUERY_VALUE {
			return Err(format!(
				"the client build ID cannot be {text:?}, because a page read with `vorma-json={text}` names no build"
			));
		}
		match HeaderValue::from_str(&text) {
			Ok(header_value) if is_visible_ascii(&text) => Ok(Self { text, header_value }),
			_ => Err(format!(
				"the client build ID {text:?} is not one or more visible ASCII characters"
			)),
		}
	}

	pub(crate) fn as_str(&self) -> &str {
		&self.text
	}

	pub(crate) fn header_value(&self) -> &HeaderValue {
		&self.header_value
	}
}

impl<'de> Deserialize<'de> for ClientBuildId {
	fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		Self::parse(String::deserialize(deserializer)?).map_err(serde::de::Error::custom)
	}
}

/// Everything one build determines about its own output.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BuildMetadata {
	#[serde(default)]
	pub(crate) format_version: Option<u32>,
	pub(crate) client_build_id: ClientBuildId,
	/// The hash of the declarations that the build read from the server
	/// binary.
	pub(crate) declarations_hash: String,
	pub(crate) runtime_mode: RuntimeMode,
	/// The URL path under which the server serves the files of the build
	/// directory's `public` directory, such as `/` or `/static/`.
	pub(crate) static_public_assets_serve_url_path_prefix: String,
	/// The names of the files in the build directory's `public` directory
	/// that the static public assets layer serves under
	/// `static_public_assets_serve_url_path_prefix`, each with the immutable
	/// cache policy in production.
	pub(crate) static_public_asset_file_names: HashSet<String>,
	/// Optional unhashed root files in the build directory's `public` directory
	/// (such as `favicon.ico` or `robots.txt`) served at `/<name>` with a
	/// non-immutable cache policy in production.
	#[serde(default)]
	pub(crate) root_public_file_names: HashSet<String>,
	/// Each static public asset's source key and its published URL path.
	pub(crate) static_public_asset_urls: Arc<StaticPublicAssets>,
	/// The critical CSS. [`BuildSnapshot::new`] escapes it for a `<style>`
	/// element.
	pub(crate) critical_css: String,
	/// Development HTML injected into `<head>`; absent from production metadata.
	pub(crate) dev_head_html: Option<String>,
	/// Development HTML injected at the start of `<body>`; absent from production metadata.
	pub(crate) dev_body_prepend_html: Option<String>,
	/// Development HTML injected at the end of `<body>`; absent from production metadata.
	pub(crate) dev_body_html: Option<String>,
	/// What the Content-Security-Policy needs from `vorma dev`; absent from
	/// production metadata.
	pub(crate) dev_csp: Option<DevCsp>,
	pub(crate) client_entry: ClientModule,
	/// Each view's module, by the pattern that the view states.
	pub(crate) client_views: BTreeMap<String, ClientModule>,
}

/// The development session's values that only `vorma dev` knows.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DevCsp {
	/// Optional separate origin serving development modules, styles, images, and fonts.
	#[serde(default)]
	pub(crate) module_server_origin: Option<String>,
	/// Origin of the loopback development live-update event stream (`connect-src`).
	#[serde(alias = "webSocketOrigin")]
	pub(crate) events_origin: String,
	/// Optional CSP nonce used by development inline tags.
	pub(crate) nonce: Option<String>,
}

/// Each static public asset's published URL by its source file name.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct StaticPublicAssets(HashMap<String, String>);

impl StaticPublicAssets {
	/// Returns the published URL of a file in the static public asset source
	/// directory, such as `"favicon.svg"`.
	pub fn get(&self, src_file_name: &str) -> Option<&str> {
		self.0.get(src_file_name).map(String::as_str)
	}
}

/// Builds the assets from pairs of a source file name and a published URL,
/// for example in a test that calls a handler directly.
impl<Name: Into<String>, Url: Into<String>, const COUNT: usize> From<[(Name, Url); COUNT]>
	for StaticPublicAssets
{
	fn from(pairs: [(Name, Url); COUNT]) -> Self {
		pairs.into_iter().collect()
	}
}

impl<Name: Into<String>, Url: Into<String>> FromIterator<(Name, Url)> for StaticPublicAssets {
	fn from_iter<Pairs: IntoIterator<Item = (Name, Url)>>(pairs: Pairs) -> Self {
		Self(
			pairs
				.into_iter()
				.map(|(name, url)| (name.into(), url.into()))
				.collect(),
		)
	}
}

/// The stand-in for a client build that [`App::load_for_tests`](crate::App::load_for_tests)
/// loads so that a test can send requests to the application's service
/// without running `vorma build`.
///
/// The stand-in is a production build that exists only in memory. It has no
/// client views, no critical CSS, and no files, and its client entry module
/// does not exist.
#[derive(Clone, Debug)]
pub struct TestBuild {
	/// The build's ID, which handlers read as `latest_known_client_build_id`
	/// and which a request's client build ID is compared with. As a build's ID,
	/// it must be one or more visible ASCII characters, `!` through `~`, so it
	/// has no whitespace, and it cannot be `_`, with which a page read names no
	/// build.
	pub client_build_id: String,
	/// The published URL of each static public asset by its source file name,
	/// which handlers read as `static_public_assets`. The service serves no
	/// file for these URLs.
	pub static_public_assets: StaticPublicAssets,
	/// Whether the test's app runs with Vercel's skew protection, which
	/// [`App::load`](crate::App::load) reads from the process environment.
	pub skew_protection: SkewProtection,
}

impl TestBuild {
	/// The metadata of the stand-in build with this client build ID, built
	/// for the declarations with this hash.
	pub(crate) fn into_metadata(
		self,
		client_build_id: ClientBuildId,
		declarations_hash: String,
	) -> BuildMetadata {
		BuildMetadata {
			format_version: Some(BUILD_METADATA_FORMAT_VERSION),
			client_build_id,
			declarations_hash,
			runtime_mode: RuntimeMode::Prod,
			static_public_assets_serve_url_path_prefix: "/_vorma/".to_owned(),
			static_public_asset_file_names: HashSet::new(),
			root_public_file_names: HashSet::new(),
			static_public_asset_urls: Arc::new(self.static_public_assets),
			critical_css: String::new(),
			dev_head_html: None,
			dev_body_prepend_html: None,
			dev_body_html: None,
			dev_csp: None,
			client_entry: ClientModule {
				import_url: "/_vorma/vorma-test-build-client-entry.js".to_owned(),
				dep_urls: Vec::new(),
				css_bundle_urls: Vec::new(),
				referenced_static_public_asset_urls: Vec::new(),
				has_client_loader: false,
			},
			client_views: BTreeMap::new(),
		}
	}
}

/// For each Content-Security-Policy directive, every source that Vorma's own
/// content needs. Each source is complete and quoted where CSP requires it,
/// such as `'self'`, `'sha256-…'`, or `http://127.0.0.1:5173`, so an
/// application can put a list into its directive as it is. A directive that
/// Vorma's content does not use has an empty list.
///
/// The lists are the same for every request of one build or development
/// session. The only nonce is the development session's, described below.
///
/// In production:
///
/// - `script_src` contains `'self'`, for the browser modules that pages load,
///   plus any external origins (`scheme://authority` or scheme-relative
///   `authority`) of built script URLs.
/// - `style_src` contains `'self'`, for the stylesheets that pages load, the
///   hash of any critical CSS that pages inline, and any external origins of
///   built stylesheet URLs.
/// - `connect_src` contains `'self'`, for the navigation and endpoint requests
///   that the browser client makes.
/// - `img_src` and `font_src` contain `'self'`, for the files that built
///   stylesheets reference, plus any external origins of built image and font
///   asset URLs.
/// - `worker_src` is empty.
///
/// Under `vorma dev`, the lists also contain the loopback development event
/// stream origin (`eventsOrigin`) in `connect_src`, any optional external
/// module server origin in `script_src`, `style_src`, `img_src`, and
/// `font_src`, the hashes of the development head and body inline content, and
/// any configured development CSP nonce in `script_src` and `style_src`.
/// Production lists contain no nonce.
///
/// An endpoint call has no inline content, so the middleware context of an
/// endpoint call has empty lists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CspSources {
	/// Sources for `script-src`.
	pub script_src: Vec<String>,
	/// Sources for `style-src`.
	pub style_src: Vec<String>,
	/// Sources for `connect-src`.
	pub connect_src: Vec<String>,
	/// Sources for `img-src`.
	pub img_src: Vec<String>,
	/// Sources for `font-src`.
	pub font_src: Vec<String>,
	/// Sources for `worker-src`.
	pub worker_src: Vec<String>,
}

/// One build's metadata with the values that every request served from it
/// uses.
#[derive(Debug)]
pub(crate) struct BuildSnapshot {
	pub(crate) metadata: BuildMetadata,
	/// The sources that a page response needs for Vorma's own content.
	pub(crate) page_csp_sources: Arc<CspSources>,
	/// Header value for `x-vorma-contract-version` (derived from `declarations_hash`).
	pub(crate) contract_version_header: HeaderValue,
}

/// The quoted hash source of the content of an inline `<style>` or `<script>`
/// element that Vorma writes, as a browser hashes the text that it builds from
/// that content.
fn to_csp_hash(content: &str) -> String {
	quote_csp_source(&csp_sha256_inline_content_hash_source(content))
}

fn quote_csp_source(source: &str) -> String {
	format!("'{source}'")
}

impl BuildSnapshot {
	/// The snapshot of a build. The critical CSS is escaped once for its
	/// `<style>` element, and its CSP hash is the hash of the text that a
	/// browser builds from the escaped text, which the document carries: each
	/// CR LF pair and each other CR become LF, and each NUL becomes U+FFFD.
	pub(crate) fn new(mut metadata: BuildMetadata) -> Self {
		metadata.critical_css = escape_style_text_content(&metadata.critical_css);
		let contract_version_header = HeaderValue::from_str(&metadata.declarations_hash)
			.unwrap_or_else(|_| HeaderValue::from_static("unknown"));
		Self {
			page_csp_sources: Arc::new(read_csp_sources(&metadata)),
			contract_version_header,
			metadata,
		}
	}
}

fn read_csp_sources(metadata: &BuildMetadata) -> CspSources {
	let own_origin = || vec!["'self'".to_owned()];
	let mut sources = CspSources {
		script_src: own_origin(),
		style_src: own_origin(),
		connect_src: own_origin(),
		img_src: own_origin(),
		font_src: own_origin(),
		worker_src: Vec::new(),
	};
	if !metadata.critical_css.is_empty() {
		sources.style_src.push(to_csp_hash(&metadata.critical_css));
	}
	for html in [
		&metadata.dev_head_html,
		&metadata.dev_body_prepend_html,
		&metadata.dev_body_html,
	]
	.into_iter()
	.flatten()
	{
		// The hashes of the inline script and style contents of the
		// development HTML that `vorma-build` and Vorma generate.
		let inline = csp_sha256_inline_hash_sources(html);
		sources.script_src.extend(
			inline
				.script_src
				.iter()
				.map(|source| quote_csp_source(source)),
		);
		sources.style_src.extend(
			inline
				.style_src
				.iter()
				.map(|source| quote_csp_source(source)),
		);
	}
	if let Some(dev_csp) = &metadata.dev_csp {
		if let Some(origin) = dev_csp.module_server_origin.as_deref()
			&& !origin.is_empty()
		{
			for list in [
				&mut sources.script_src,
				&mut sources.style_src,
				&mut sources.img_src,
				&mut sources.font_src,
			] {
				list.push(origin.to_owned());
			}
		}
		if !dev_csp.events_origin.is_empty() {
			sources.connect_src.push(dev_csp.events_origin.clone());
		}
		if let Some(nonce) = &dev_csp.nonce {
			let source = format!("'nonce-{nonce}'");
			sources.script_src.push(source.clone());
			sources.style_src.push(source);
		}
	}
	for module in std::iter::once(&metadata.client_entry).chain(metadata.client_views.values()) {
		for script_url in std::iter::once(&module.import_url).chain(module.dep_urls.iter()) {
			if let Some(origin) = extract_external_csp_source(script_url) {
				push_unique_csp_source(&mut sources.script_src, origin);
			}
		}
		for style_url in &module.css_bundle_urls {
			if let Some(origin) = extract_external_csp_source(style_url) {
				push_unique_csp_source(&mut sources.style_src, origin);
			}
		}
		for asset_url in &module.referenced_static_public_asset_urls {
			record_static_public_asset_csp_source(&mut sources, asset_url);
		}
	}
	let mut static_asset_entries: Vec<(&str, &str)> = metadata
		.static_public_asset_urls
		.0
		.iter()
		.map(|(key, url)| (key.as_str(), url.as_str()))
		.collect();
	static_asset_entries.sort_unstable_by(|left, right| left.0.cmp(right.0));
	for (_, asset_url) in static_asset_entries {
		record_static_public_asset_csp_source(&mut sources, asset_url);
	}
	sources
}

fn push_unique_csp_source(sources: &mut Vec<String>, candidate: String) {
	if !sources.iter().any(|existing| existing == &candidate) {
		sources.push(candidate);
	}
}

fn extract_external_csp_source(url: &str) -> Option<String> {
	if let Some((scheme, rest)) = url.split_once("://") {
		if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
			return None;
		}
		let authority = extract_host_authority(rest)?;
		return Some(format!("{}://{authority}", scheme.to_ascii_lowercase()));
	}
	if let Some(rest) = url.strip_prefix("//") {
		let authority = extract_host_authority(rest)?;
		return Some(authority.to_owned());
	}
	None
}

fn extract_host_authority(rest: &str) -> Option<&str> {
	let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
	let host_port = authority
		.rsplit_once('@')
		.map_or(authority, |(_, host_port)| host_port);
	(!host_port.is_empty()).then_some(host_port)
}

fn record_static_public_asset_csp_source(sources: &mut CspSources, url: &str) {
	let Some(origin) = extract_external_csp_source(url) else {
		return;
	};
	match crate::payload::static_public_asset_destination(url) {
		Some(crate::payload::StaticPublicAssetDestination::Font) => {
			push_unique_csp_source(&mut sources.font_src, origin);
		}
		Some(crate::payload::StaticPublicAssetDestination::Image) => {
			push_unique_csp_source(&mut sources.img_src, origin);
		}
		None => {
			let path = url.split(['?', '#']).next().unwrap_or(url);
			let extension = path.rsplit_once('.').map_or("", |(_, extension)| extension);
			if extension.eq_ignore_ascii_case("css") {
				push_unique_csp_source(&mut sources.style_src, origin);
			} else if extension.eq_ignore_ascii_case("js") || extension.eq_ignore_ascii_case("mjs")
			{
				push_unique_csp_source(&mut sources.script_src, origin);
			}
		}
	}
}

/// The build output is missing or unreadable.
#[derive(Debug)]
pub(crate) struct BuildOutputError {
	pub(crate) message: String,
	pub(crate) source: Option<Box<dyn std::error::Error + Send + Sync>>,
}

impl fmt::Display for BuildOutputError {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str(&self.message)
	}
}

impl std::error::Error for BuildOutputError {
	fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
		self.source
			.as_deref()
			.map(|source| source as &(dyn std::error::Error + 'static))
	}
}

/// The build directory and its current build.
pub(crate) struct BuildOutput {
	source: BuildSource,
}

enum BuildSource {
	Prod {
		public_dir: PathBuf,
		snapshot: Arc<BuildSnapshot>,
	},
	Dev {
		metadata_path: PathBuf,
		public_dir: PathBuf,
		current: Mutex<DevBuild>,
		read_sequence: AtomicU64,
	},
	InMemory {
		snapshot: Arc<BuildSnapshot>,
	},
}

struct ParsedBuild {
	bytes: Vec<u8>,
	snapshot: Arc<BuildSnapshot>,
}

/// A rejected observation retains the last parsed build and its exact failure.
enum DevBuild {
	Ready {
		current: Arc<ParsedBuild>,
	},
	Rejected {
		current: Arc<ParsedBuild>,
		bytes: Vec<u8>,
		error: Arc<BuildOutputError>,
	},
}

impl DevBuild {
	fn current(&self) -> &Arc<ParsedBuild> {
		match self {
			Self::Ready { current } | Self::Rejected { current, .. } => current,
		}
	}
}

impl BuildOutput {
	/// Reads the build output that the build directory holds.
	pub(crate) async fn load(
		build_dir: &Path,
	) -> Result<(Self, Arc<BuildSnapshot>), BuildOutputError> {
		let metadata_path = build_dir.join("metadata.json");
		let bytes = read_metadata_bytes(&metadata_path)
			.await
			.map_err(|error| match error {
				ReadError::Io(io_error) if io_error.kind() == ErrorKind::NotFound => {
					BuildOutputError {
						message: format!(
							"Vorma found no metadata.json in the build directory {}. Run vorma build or vorma dev before starting the application.",
							build_dir.display()
						),
						source: Some(Box::new(io_error)),
					}
				}
				other => BuildOutputError {
					message: format!("Vorma could not read {}: {other}", metadata_path.display()),
					source: Some(Box::new(other)),
				},
			})?;
		let metadata = parse_metadata(&metadata_path, &bytes)?;
		let snapshot = Arc::new(BuildSnapshot::new(metadata));
		let public_dir = build_dir.join("public");
		let source = match snapshot.metadata.runtime_mode {
			RuntimeMode::Prod => BuildSource::Prod {
				public_dir,
				snapshot: Arc::clone(&snapshot),
			},
			RuntimeMode::Dev => BuildSource::Dev {
				metadata_path,
				public_dir,
				current: Mutex::new(DevBuild::Ready {
					current: Arc::new(ParsedBuild {
						bytes,
						snapshot: Arc::clone(&snapshot),
					}),
				}),
				read_sequence: AtomicU64::new(0),
			},
		};
		Ok((Self { source }, snapshot))
	}

	/// A production build that exists only in memory. It has no build
	/// directory, so it has no file of a static public asset.
	pub(crate) fn from_snapshot(snapshot: Arc<BuildSnapshot>) -> Self {
		Self {
			source: BuildSource::InMemory { snapshot },
		}
	}

	/// The directory that holds the published static public assets.
	pub(crate) fn public_dir(&self) -> Option<&Path> {
		match &self.source {
			BuildSource::Prod { public_dir, .. } | BuildSource::Dev { public_dir, .. } => {
				Some(public_dir)
			}
			BuildSource::InMemory { .. } => None,
		}
	}

	/// Returns the monotonic read sequence for development builds, or `0` for
	/// immutable production and in-memory builds.
	pub(crate) fn current_read_sequence(&self) -> u64 {
		match &self.source {
			BuildSource::Prod { .. } | BuildSource::InMemory { .. } => 0,
			BuildSource::Dev { read_sequence, .. } => read_sequence.load(Ordering::Acquire),
		}
	}

	/// Reads the current build together with the monotonic read sequence
	/// assigned to this read.
	pub(crate) async fn read_snapshot_with_sequence(
		&self,
	) -> (u64, Result<Arc<BuildSnapshot>, Arc<BuildOutputError>>) {
		let (metadata_path, state, read_sequence) = match &self.source {
			BuildSource::Prod { snapshot, .. } | BuildSource::InMemory { snapshot } => {
				return (0, Ok(Arc::clone(snapshot)));
			}
			BuildSource::Dev {
				metadata_path,
				current,
				read_sequence,
				..
			} => (metadata_path, current, read_sequence),
		};
		let mut state = state.lock().await;
		let snapshot = read_dev_snapshot(metadata_path, &mut state).await;
		let sequence = read_sequence.fetch_add(1, Ordering::AcqRel) + 1;
		(sequence, snapshot)
	}

	/// Reads the current build and passes the result to `decide` before another
	/// read of the development build can start, so that the decisions about
	/// development builds follow the order of their reads.
	pub(crate) async fn read_snapshot_then<Decision>(
		&self,
		decide: impl FnOnce(Result<Arc<BuildSnapshot>, Arc<BuildOutputError>>) -> Decision,
	) -> Decision {
		let (metadata_path, state, read_sequence) = match &self.source {
			BuildSource::Prod { snapshot, .. } | BuildSource::InMemory { snapshot } => {
				return decide(Ok(Arc::clone(snapshot)));
			}
			BuildSource::Dev {
				metadata_path,
				current,
				read_sequence,
				..
			} => (metadata_path, current, read_sequence),
		};
		let mut state = state.lock().await;
		let snapshot = read_dev_snapshot(metadata_path, &mut state).await;
		read_sequence.fetch_add(1, Ordering::AcqRel);
		decide(snapshot)
	}
}

async fn read_metadata_bytes(path: &Path) -> Result<Vec<u8>, ReadError> {
	let mut file = tokio::fs::File::open(path).await.map_err(ReadError::Io)?;
	let mut bytes = Vec::new();
	read_to_end_async(
		&mut file,
		&mut bytes,
		ReadOptions {
			max_size: MAX_BUILD_METADATA_BYTES,
		},
	)
	.await?;
	Ok(bytes)
}

/// Reads the development build's metadata file and updates the state of the
/// development build, which the caller holds locked.
async fn read_dev_snapshot(
	metadata_path: &Path,
	state: &mut DevBuild,
) -> Result<Arc<BuildSnapshot>, Arc<BuildOutputError>> {
	let bytes = match read_metadata_bytes(metadata_path).await {
		Ok(bytes) => bytes,
		Err(error) => {
			return Err(report_build_output_error(BuildOutputError {
				message: format!("Vorma could not read {}", metadata_path.display()),
				source: Some(Box::new(error)),
			}));
		}
	};
	if bytes == state.current().bytes {
		let current = Arc::clone(state.current());
		let snapshot = Arc::clone(&current.snapshot);
		*state = DevBuild::Ready { current };
		return Ok(snapshot);
	}
	if let DevBuild::Rejected {
		bytes: failed_bytes,
		error,
		..
	} = &*state
		&& *failed_bytes == bytes
	{
		return Err(Arc::clone(error));
	}
	let metadata = parse_metadata(metadata_path, &bytes).and_then(|metadata| {
		if metadata.runtime_mode != RuntimeMode::Dev {
			return Err(BuildOutputError {
				message: format!(
					"{} holds a production build in a development process",
					metadata_path.display()
				),
				source: None,
			});
		}
		if metadata.declarations_hash != state.current().snapshot.metadata.declarations_hash {
			return Err(BuildOutputError {
				message: format!(
					"{} was built for different server declarations",
					metadata_path.display()
				),
				source: None,
			});
		}
		Ok(metadata)
	});
	match metadata {
		Ok(metadata) => {
			let snapshot = Arc::new(BuildSnapshot::new(metadata));
			*state = DevBuild::Ready {
				current: Arc::new(ParsedBuild {
					bytes,
					snapshot: Arc::clone(&snapshot),
				}),
			};
			Ok(snapshot)
		}
		Err(error) => {
			let error = report_build_output_error(error);
			*state = DevBuild::Rejected {
				current: Arc::clone(state.current()),
				bytes,
				error: Arc::clone(&error),
			};
			Err(error)
		}
	}
}

fn report_build_output_error(error: BuildOutputError) -> Arc<BuildOutputError> {
	tracing::error!(
		error = &error as &(dyn std::error::Error + 'static),
		"Vorma could not read the build"
	);
	Arc::new(error)
}

/// The only field that every format of the metadata file shares.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MetadataFormat {
	format_version: Option<u32>,
}

/// The client build ID of a metadata file, as text.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MetadataClientBuildId {
	client_build_id: String,
}

fn parse_metadata(path: &Path, bytes: &[u8]) -> Result<BuildMetadata, BuildOutputError> {
	let not_metadata = |error: JsonError| BuildOutputError {
		message: format!("{} is not Vorma build metadata", path.display()),
		source: Some(Box::new(error)),
	};
	let version_mismatch = |found: Option<u32>| {
		let found = found.map_or_else(|| "none".to_owned(), |version| version.to_string());
		BuildOutputError {
			message: format!(
				"{} has build metadata format version {found}, but this version of the vorma crate reads format version {BUILD_METADATA_FORMAT_VERSION}. Rebuild with matching versions of the vorma package and the vorma crate.",
				path.display()
			),
			source: None,
		}
	};
	// Fast path: deserialize the complete metadata in a single JSON pass.
	let metadata: BuildMetadata = match deserialize_slice(bytes, BUILD_METADATA_JSON_LIMITS) {
		Ok(metadata) => metadata,
		Err(error) => {
			if let Ok(format) =
				deserialize_slice::<MetadataFormat>(bytes, BUILD_METADATA_JSON_LIMITS)
				&& format.format_version != Some(BUILD_METADATA_FORMAT_VERSION)
			{
				return Err(version_mismatch(format.format_version));
			}
			// A client build ID that cannot be a header value is named in the message.
			return Err(
				match deserialize_slice::<MetadataClientBuildId>(bytes, BUILD_METADATA_JSON_LIMITS)
					.map(|metadata| ClientBuildId::parse(metadata.client_build_id))
				{
					Ok(Err(problem)) => BuildOutputError {
						message: format!("{} is invalid: {problem}", path.display()),
						source: None,
					},
					Ok(Ok(_)) | Err(_) => not_metadata(error),
				},
			);
		}
	};
	if metadata.format_version != Some(BUILD_METADATA_FORMAT_VERSION) {
		return Err(version_mismatch(metadata.format_version));
	}
	if let Some(nonce) = metadata
		.dev_csp
		.as_ref()
		.and_then(|csp| csp.nonce.as_deref())
		&& !check_csp_nonce(nonce)
	{
		return Err(BuildOutputError {
			message: format!(
				"{} is invalid: devCsp.nonce must be nonempty visible ASCII without quotes, commas, semicolons, or backslashes",
				path.display()
			),
			source: None,
		});
	}
	for file_name in &metadata.static_public_asset_file_names {
		if !check_static_public_asset_file_name(file_name) {
			return Err(BuildOutputError {
				message: format!(
					"{} is invalid: staticPublicAssetFileNames contains an invalid relative path {file_name:?}",
					path.display()
				),
				source: None,
			});
		}
	}
	for file_name in &metadata.root_public_file_names {
		if !check_static_public_asset_file_name(file_name) {
			return Err(BuildOutputError {
				message: format!(
					"{} is invalid: rootPublicFileNames contains an invalid relative path {file_name:?}",
					path.display()
				),
				source: None,
			});
		}
	}
	Ok(metadata)
}

fn check_csp_nonce(nonce: &str) -> bool {
	!nonce.is_empty()
		&& nonce.bytes().all(|byte| {
			byte.is_ascii_graphic() && !matches!(byte, b'\'' | b'"' | b';' | b',' | b'\\')
		})
}

fn check_static_public_asset_file_name(file_name: &str) -> bool {
	!file_name.is_empty()
		&& file_name.split('/').all(|segment| {
			!segment.is_empty()
				&& segment != "."
				&& segment != ".."
				&& !segment.contains(['\\', ':', '\0'])
		})
}

#[cfg(test)]
mod tests {
	use super::*;

	fn valid_metadata_json(extra_dev_csp: &str, asset_names: &str) -> String {
		format!(
			r#"{{
				"formatVersion": {BUILD_METADATA_FORMAT_VERSION},
				"clientBuildId": "test-build",
				"declarationsHash": "abc",
				"runtimeMode": "dev",
				"staticPublicAssetsServeUrlPathPrefix": "/public/",
				"staticPublicAssetFileNames": {asset_names},
				"staticPublicAssetUrls": {{}},
				"criticalCss": "",
				"clientEntry": {{"importUrl": "/entry.js", "depUrls": [], "cssBundleUrls": [], "referencedStaticPublicAssetUrls": []}},
				"clientViews": {{}}
				{extra_dev_csp}
			}}"#
		)
	}

	#[test]
	fn parse_metadata_rejects_excessive_nesting_depth() {
		let mut deeply_nested = String::from(r#"{"formatVersion":1,"nested":"#);
		deeply_nested.push_str(&"[".repeat(MAX_BUILD_METADATA_DEPTH + 1));
		deeply_nested.push_str(&"]".repeat(MAX_BUILD_METADATA_DEPTH + 1));
		deeply_nested.push('}');

		let Err(error) = parse_metadata(Path::new("dist/metadata.json"), deeply_nested.as_bytes())
		else {
			panic!("deeply nested metadata must fail");
		};
		assert_eq!(
			error.message,
			"dist/metadata.json is not Vorma build metadata"
		);
	}

	#[test]
	fn parse_metadata_rejects_invalid_dev_csp_nonces_and_accepts_valid_ones() {
		for bad in [
			"",
			"bad'nonce",
			"bad;nonce",
			"bad nonce",
			"bad\nnonce",
			"bad,nonce",
		] {
			let raw = valid_metadata_json(
				&format!(
					r#","devCsp":{{"moduleServerOrigin":"http://127.0.0.1:5173","webSocketOrigin":"ws://127.0.0.1:5173","nonce":{}}}"#,
					serde_json::to_string(bad).unwrap()
				),
				"[]",
			);
			let err = parse_metadata(Path::new("dist/metadata.json"), raw.as_bytes()).unwrap_err();
			assert!(
				err.message.contains("devCsp.nonce"),
				"{bad:?}: {}",
				err.message
			);
		}
		let valid = valid_metadata_json(
			r#","devCsp":{"moduleServerOrigin":"http://127.0.0.1:5173","webSocketOrigin":"ws://127.0.0.1:5173","nonce":"abc123-_+/="}"#,
			"[]",
		);
		assert!(parse_metadata(Path::new("dist/metadata.json"), valid.as_bytes()).is_ok());
	}

	#[test]
	fn parse_metadata_validates_static_public_asset_file_name_segments() {
		for bad in [
			"",
			".",
			"..",
			"../secret.txt",
			"images/../logo.png",
			"images/./logo.png",
			"/leading.png",
			"trailing/",
			"double//slash.png",
			r"win\path.png",
			"drive:file.png",
			"nul\0byte.png",
		] {
			let raw = valid_metadata_json("", &serde_json::to_string(&[bad]).unwrap());
			let err = parse_metadata(Path::new("dist/metadata.json"), raw.as_bytes()).unwrap_err();
			assert!(
				err.message.contains("staticPublicAssetFileNames"),
				"{bad:?}: {}",
				err.message
			);
		}
		let valid = valid_metadata_json("", r#"["logo.png","images/icons/app-123.svg"]"#);
		assert!(parse_metadata(Path::new("dist/metadata.json"), valid.as_bytes()).is_ok());
	}
}
