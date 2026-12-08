//! Shared protocol constants, filename validation, and wire types for Vorma crates.

/// Format version of the declaration contract exported by `vorma` and read by `vorma-build`.
pub const CONTRACT_FORMAT_VERSION: u32 = 1;

/// Format version of `metadata.json` written by `vorma-build` and read by `vorma`.
pub const BUILD_METADATA_FORMAT_VERSION: u32 = 1;

/// Environment variable that `vorma dev` sets to the configured build output directory.
/// Its presence identifies a process started by `vorma dev`.
pub const DEV_DIST_DIR_ENV_VAR: &str = "__VORMA_DEV_DIST_DIR";

/// Environment variable that `vorma dev` sets to the selected TCP port.
pub const DEV_SERVER_PORT_ENV_VAR: &str = "PORT";

/// Default CLI flag that requests a server binary to export its declaration contract JSON.
pub const EXPORT_CONTRACT_ARG: &str = "--export-contract";

/// Prefix of a dynamic segment in Vorma's route patterns, such as `/users/:user_id`.
pub const DYNAMIC_PARAM_PREFIX: char = ':';

/// Complete splat segment in Vorma's route patterns, such as `/files/*`.
pub const SPLAT_SEGMENT: char = '*';

/// Complete final segment that identifies a view pattern's index, such as `/_index`.
pub const INDEX_SEGMENT: &str = "_index";

/// Reserved wire identity for an application's dedicated in-layout not-found view.
///
/// Every normal Vorma route pattern starts with `/`, so this identifier is
/// disjoint from every route pattern and never enters `ViewPattern` or route
/// matching.
pub const NOT_FOUND_VIEW_PATTERN: &str = "not-found";

/// Build subdirectory under `dist_dir` that `vorma build` writes.
pub const PROD_BUILD_DIR_NAME: &str = "prod";

/// Build subdirectory under `dist_dir` that `vorma dev` writes.
pub const DEV_BUILD_DIR_NAME: &str = "dev";

/// Metadata filename written inside a build directory.
pub const BUILD_METADATA_FILE_NAME: &str = "metadata.json";

/// Public asset subdirectory inside a build directory.
pub const BUILD_PUBLIC_DIR_NAME: &str = "public";

/// Default URL path prefix under which immutable hashed build outputs are served.
pub const DEFAULT_ASSET_URL_PREFIX: &str = "/_vorma/";

/// Development readiness probe path answered by `vorma` with HTTP 200 and its build ID.
pub const DEV_READINESS_PATH: &str = "/.vorma/healthz";

/// Development critical CSS stylesheet path served by `vorma` for live CSS reloads.
pub const DEV_CRITICAL_CSS_PATH: &str = "/.vorma/critical.css";

/// Loopback SSE path served by `vorma dev` for browser live updates.
pub const DEV_EVENTS_PATH: &str = "/.vorma/events";

/// Query parameter key through which the browser requests a navigation payload and names its build.
pub const VIEW_PAYLOAD_QUERY_KEY: &str = "vorma-json";

/// Value of [`VIEW_PAYLOAD_QUERY_KEY`] that requests a navigation payload without naming a build.
pub const UNNAMED_BUILD_QUERY_VALUE: &str = "_";

/// HTTP header carrying the client or server build identifier.
pub const CLIENT_BUILD_ID_HEADER_NAME: &str = "x-vorma-client-build-id";

/// HTTP response header carrying the server declarations hash.
pub const CONTRACT_VERSION_HEADER_NAME: &str = "x-vorma-contract-version";

/// HTTP response header marking a build-skew response.
pub const BUILD_SKEW_HEADER_NAME: &str = "x-vorma-build-skew";

/// HTTP response header carrying a client-handled redirect destination.
pub const CLIENT_REDIRECT_HEADER_NAME: &str = "x-vorma-redirect";

/// HTTP response header carrying the HTTP status code of a client-handled redirect.
pub const CLIENT_REDIRECT_STATUS_HEADER_NAME: &str = "x-vorma-redirect-status";

/// HTTP response header marking an endpoint success that declares no output body.
pub const NO_OUTPUT_HEADER_NAME: &str = "x-vorma-no-output";

/// HTTP request header indicating that the browser client accepts Vorma redirect responses.
pub const ACCEPTS_CLIENT_REDIRECT_HEADER_NAME: &str = "x-vorma-accepts-client-redirect";

/// Flag value used by boolean Vorma protocol HTTP headers (such as build skew, no-output, and client redirect acceptance).
pub const HEADER_FLAG_VALUE: &str = "1";

/// Default `Cache-Control` header value for dynamic Vorma responses (views,
/// navigation payloads, and API endpoints) when the handler does not set one.
pub const VIEW_CACHE_CONTROL: &str = "private, max-age=0, must-revalidate, no-cache";

/// `Cache-Control` header value for immutable hashed static assets in production.
pub const IMMUTABLE_CACHE_CONTROL: &str = "public, max-age=31536000, immutable";

/// `Cache-Control` header value for static public assets in development.
pub const DEV_CACHE_CONTROL: &str = "no-cache";

/// `Cache-Control` header value disabling caching for non-cacheable framework responses.
pub const NO_STORE_CACHE_CONTROL: &str = "no-store";

/// `Content-Type` header value for UTF-8 JSON framework responses.
pub const JSON_CONTENT_TYPE: &str = "application/json; charset=utf-8";

/// `Content-Type` header value for UTF-8 HTML documents.
pub const HTML_CONTENT_TYPE: &str = "text/html; charset=utf-8";

/// `Content-Type` header value for UTF-8 plain-text framework responses.
pub const TEXT_CONTENT_TYPE: &str = "text/plain; charset=utf-8";

/// `Content-Type` header value for UTF-8 CSS stylesheets.
pub const CSS_CONTENT_TYPE: &str = "text/css; charset=utf-8";

/// `Content-Type` header value for files without a registered media type.
pub const UNKNOWN_CONTENT_TYPE: &str = "application/octet-stream";

/// `Accept-Ranges` header value advertised on static public asset responses.
pub const ACCEPT_RANGES_BYTES: &str = "bytes";

/// `X-Content-Type-Options` header value emitted by default on Vorma responses.
pub const X_CONTENT_TYPE_OPTIONS_NOSNIFF: &str = "nosniff";

/// JSON response body returned on build-skew navigation and endpoint responses.
pub const BUILD_SKEW_BODY: &str = r#"{"ok":true}"#;

/// Plain-text response body returned by the development readiness probe.
pub const DEV_READINESS_BODY: &str = "ok";

/// Escape prefix character in Vorma's URL search parameter wire grammar.
pub const SEARCH_ESCAPE_PREFIX: char = '~';

/// Dotted key-path separator character in Vorma's URL search parameter wire grammar.
pub const SEARCH_KEY_SEPARATOR: char = '.';

/// Escaped tilde sequence inside a search parameter key segment.
pub const SEARCH_ESCAPED_TILDE: &str = "~0";

/// Escaped dot sequence inside a search parameter key segment.
pub const SEARCH_ESCAPED_KEY_SEPARATOR: &str = "~1";

/// Encoded empty search parameter key segment.
pub const SEARCH_EMPTY_KEY_SEGMENT: &str = "~2";

/// Wire marker spelling JSON `null` in a search parameter value.
pub const SEARCH_NULL_MARKER: &str = "~n";

/// Wire marker spelling an empty array in a search parameter value.
pub const SEARCH_EMPTY_ARRAY_MARKER: &str = "~a";

/// Wire marker spelling an empty object in a search parameter value.
pub const SEARCH_EMPTY_OBJECT_MARKER: &str = "~o";

/// Wire prefix for a scalar value that starts with a tilde, or for the empty string alone.
pub const SEARCH_ESCAPED_SCALAR_PREFIX: &str = "~s";

/// Tracing span and report handler name for task middleware execution.
pub const SPAN_TASK_MIDDLEWARE: &str = "vorma.task_middleware";

/// Tracing span and report handler name for view loader execution.
pub const SPAN_VIEW_LOADER: &str = "vorma.view_loader";

/// Tracing span and report handler name for API endpoint execution.
pub const SPAN_API_ENDPOINT: &str = "vorma.api_endpoint";

/// Tracing span field name carrying the matched route pattern.
pub const SPAN_PATTERN_FIELD: &str = "vorma.pattern";

/// Element `id` of the application mount container in the initial HTML document.
pub const ROOT_ELEMENT_ID: &str = "vorma-root";

/// Element `id` of the JSON bootstrap script element in the initial HTML document.
pub const DATA_ELEMENT_ID: &str = "vorma-data-json";

/// Element `id` of the inline critical CSS `<style>` element.
pub const CRITICAL_CSS_ELEMENT_ID: &str = "vorma-critical-css";

/// Element `id` of the development rebuild status overlay element.
pub const DEV_OVERLAY_ELEMENT_ID: &str = "vorma-rebuilding-overlay";

/// HTML attribute marking an active Vorma-managed stylesheet link element.
pub const CSS_BUNDLE_ATTR: &str = "data-vorma-css-bundle";

/// HTML attribute marking a preloaded Vorma stylesheet link element before commit.
pub const CSS_PRELOAD_ATTR: &str = "data-vorma-css-preload";

/// `name` attribute of `<meta>` elements that mark managed head regions.
pub const HEAD_MARKER_NAME: &str = "vorma-head";

/// `content` value of the head marker for the managed head items region.
pub const HEAD_REGION_ITEMS: &str = "items";

/// `content` value of the head marker for the assets region.
pub const HEAD_REGION_ASSETS: &str = "assets";

/// Opening HTML comment prefix that precedes a raw HTML head item key.
pub const RAW_HTML_MARKER_START: &str = "vorma-raw:";

/// Closing HTML comment prefix that precedes a raw HTML head item key.
pub const RAW_HTML_MARKER_END: &str = "/vorma-raw:";

/// Global `Symbol.for(...)` registry key on a `<link>` element holding the pending lazy stylesheet promise.
pub const LAZY_STYLESHEET_SYMBOL_KEY: &str = "@vorma/client/lazyStylesheet";

/// Global `Symbol.for(...)` registry key on a `<link>` element holding the callback that applies a prepared stylesheet.
pub const APPLY_PREPARED_STYLESHEET_SYMBOL_KEY: &str = "@vorma/client/applyPreparedStylesheet";

/// Browser `window` event name dispatched by `vorma dev` to trigger client revalidation.
pub const DEV_REVALIDATE_EVENT: &str = "vorma:revalidate";

/// Browser `window` event name dispatched by `vorma dev` after swapping plain stylesheet `<link>`
/// elements so that the client retires cached route outputs referencing pre-edit CSS URLs.
pub const DEV_CSS_LINKS_EVENT: &str = "vorma:css-links";

/// Module specifier augmented in generated `vorma.gen.ts` files.
pub const GENERATED_TYPES_MODULE_SPECIFIER: &str = "@vorma/client";

/// Interface name augmented inside [`GENERATED_TYPES_MODULE_SPECIFIER`].
pub const GENERATED_TYPES_INTERFACE_NAME: &str = "VormaGeneratedTypes";

/// Module specifier for the first-party React renderer adapter.
pub const REACT_ADAPTER_MODULE_SPECIFIER: &str = "@vorma/client/react";

/// Module specifier for the first-party Effect UI renderer adapter.
pub const EFFECT_UI_ADAPTER_MODULE_SPECIFIER: &str = "@vorma/client/effect-ui";

/// Build-time import and CSS `url(...)` specifier prefix for static public assets.
pub const PUBLIC_ASSET_SPECIFIER_PREFIX: &str = "@public/";

/// Returns whether `file_name` is a valid slash-separated relative published asset path.
pub fn is_valid_published_file_name(file_name: &str) -> bool {
	!file_name.is_empty()
		&& file_name.split('/').all(|segment| {
			!segment.is_empty()
				&& segment != "."
				&& segment != ".."
				&& !segment.contains(['\\', ':', '\0'])
		})
}

mod wire_types {
	use std::collections::{BTreeMap, BTreeSet};

	use serde::de::{Deserializer, IgnoredAny};
	use serde::{Deserialize, Serialize, Serializer};

	/// Placeholder for an omitted URL search-shape field in build-only declaration contracts.
	///
	/// Deserializing accepts and discards any JSON value so `vorma-build` can load
	/// JSON contract files into the same typed struct that `vorma::App::export_contract`
	/// returns in-process.
	#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
	pub struct IgnoredSearchShape;

	impl<'de> Deserialize<'de> for IgnoredSearchShape {
		fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
			let _ = IgnoredAny::deserialize(deserializer)?;
			Ok(Self)
		}
	}

	impl Serialize for IgnoredSearchShape {
		fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
			serializer.serialize_unit()
		}
	}

	fn is_false(value: &bool) -> bool {
		!*value
	}

	/// Runtime mode recorded in `metadata.json`.
	#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
	#[serde(rename_all = "lowercase")]
	pub enum RuntimeMode {
		/// Minified production build.
		Prod,
		/// Live development build.
		Dev,
	}

	/// How the browser treats an endpoint call. After a successful mutation,
	/// Vorma refreshes the current page's data.
	#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
	#[serde(rename_all = "lowercase")]
	pub enum ApiEndpointKind {
		/// A call that reads.
		Query,
		/// A call that changes something.
		Mutation,
	}

	/// Where an endpoint's input arrives.
	#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
	#[serde(rename_all = "kebab-case")]
	pub enum ApiEndpointInputKind {
		/// The endpoint reads no input and Vorma does not read the body.
		None,
		/// A `GET` endpoint reads the URL's search parameters.
		Search,
		/// The body is a JSON value.
		Json,
		/// The body is a form.
		FormData,
	}

	/// One browser module's metadata projection in `metadata.json`.
	#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
	#[serde(rename_all = "camelCase")]
	pub struct ClientModuleMetadata {
		/// Published URL path of the module entry chunk.
		pub import_url: String,
		/// Published URL paths of static chunk dependencies to preload.
		#[serde(default, skip_serializing_if = "Vec::is_empty")]
		pub dep_urls: Vec<String>,
		/// Published URL paths of CSS bundles required by this module.
		#[serde(default, skip_serializing_if = "Vec::is_empty")]
		pub css_bundle_urls: Vec<String>,
		/// Whether the client view module defines a `clientLoader`.
		#[serde(default, skip_serializing_if = "is_false")]
		pub has_client_loader: bool,
	}

	/// Development-only Content-Security-Policy settings written to `metadata.json`.
	#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
	#[serde(rename_all = "camelCase")]
	pub struct DevCspMetadata {
		/// Origin of the loopback development event stream (`connect-src`).
		pub events_origin: String,
	}

	/// Serialized representation of `metadata.json` shared by `vorma-build` and `vorma`.
	#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
	#[serde(rename_all = "camelCase")]
	pub struct BuildMetadataDocument {
		/// Format version of this metadata document.
		pub format_version: u32,
		/// Deterministic identifier of the built client bundle set.
		pub client_build_id: String,
		/// BLAKE3 hash of the server declaration contract used for this build.
		pub declarations_hash: String,
		/// Whether this build targets production or development.
		pub runtime_mode: RuntimeMode,
		/// URL path prefix under which hashed static public assets are served.
		pub static_public_assets_serve_url_path_prefix: String,
		/// Relative filenames inside `public/` served under the asset prefix.
		pub static_public_asset_file_names: Vec<String>,
		/// Mapping from source asset key to published URL path.
		pub static_public_asset_urls: BTreeMap<String, String>,
		/// Compiled critical CSS text inlined into the document head.
		pub critical_css: String,
		/// Optional development HTML injected at the end of `<head>`.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub dev_head_html: Option<String>,
		/// Optional development HTML injected at the end of `<body>`.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub dev_body_html: Option<String>,
		/// Optional development CSP metadata.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub dev_csp: Option<DevCspMetadata>,
		/// Browser entry module metadata.
		pub client_entry: ClientModuleMetadata,
		/// View module metadata keyed by route pattern.
		pub client_views: BTreeMap<String, ClientModuleMetadata>,
		/// Optional bundled module metadata for the declared not-found view.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub not_found_view: Option<ClientModuleMetadata>,
	}

	/// One TypeScript type expression and the named declarations that it references directly.
	#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
	pub struct TypeTextContract {
		/// Rendered TypeScript type expression.
		pub text: String,
		/// Directly referenced type declaration names.
		#[serde(default)]
		pub references: BTreeSet<String>,
	}

	/// One handler's TypeScript input, output, and declared error types.
	#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
	pub struct TypesContract {
		/// Input type, or `None` when the handler takes no input.
		pub input: Option<TypeTextContract>,
		/// Output type, or `None` when the handler produces no output.
		pub output: Option<TypeTextContract>,
		/// Declared error type, or `None` when the handler declares no error.
		pub error: Option<TypeTextContract>,
	}

	/// One named TypeScript declaration exported by the server's `TsGen` registry.
	#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
	pub struct TypeDeclarationContract {
		/// Declared TypeScript type name.
		pub name: String,
		/// Complete module-local `type` statement text.
		pub declaration: String,
		/// Directly referenced type declaration names.
		#[serde(default)]
		pub references: BTreeSet<String>,
	}

	/// One server view loader declaration in the declaration contract.
	#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
	#[serde(
		rename_all = "camelCase",
		bound(deserialize = "Search: Deserialize<'de>")
	)]
	pub struct ViewLoaderContract<Search = ()> {
		/// Source location string for diagnostics.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub location: Option<String>,
		/// View route pattern.
		pub pattern: String,
		/// Optional client view source file path relative to the build root.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub client_view_file: Option<String>,
		/// Optional URL search parameter shape for server-parsed search input.
		#[serde(default)]
		pub search_shape: Option<Search>,
		/// Optional URL search parameter shape for browser-only search input.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub client_only_search_shape: Option<Search>,
		/// Optional TypeScript type text for browser-only search input.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub client_only_search_type: Option<TypeTextContract>,
		/// Handler TypeScript input, output, and declared error types.
		pub types: TypesContract,
	}

	/// One client-only view declaration in the declaration contract.
	#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
	#[serde(
		rename_all = "camelCase",
		bound(deserialize = "Search: Deserialize<'de>")
	)]
	pub struct ClientViewContract<Search = ()> {
		/// Source location string for diagnostics.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub location: Option<String>,
		/// View route pattern.
		pub pattern: String,
		/// Client view source file path relative to the build root.
		pub client_view_file: String,
		/// Optional URL search parameter shape for browser-only search input.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub client_only_search_shape: Option<Search>,
		/// Optional TypeScript type text for browser-only search input.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub client_only_search_type: Option<TypeTextContract>,
	}

	/// Dedicated in-layout not-found view declaration in the declaration contract.
	#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
	#[serde(rename_all = "camelCase")]
	pub struct NotFoundViewContract {
		/// Source location string for diagnostics.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub location: Option<String>,
		/// Optional client view source file path relative to the build root.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub client_view_file: Option<String>,
		/// Server loader output and declared error types, absent for a client-only not-found view.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub types: Option<TypesContract>,
	}

	/// One API endpoint declaration in the declaration contract.
	#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
	#[serde(
		rename_all = "camelCase",
		bound(deserialize = "Search: Deserialize<'de>")
	)]
	pub struct ApiEndpointContract<Search = ()> {
		/// Source location string for diagnostics.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub location: Option<String>,
		/// Whether this endpoint is a query or a mutation.
		pub api_endpoint_kind: ApiEndpointKind,
		/// Uppercase HTTP method name.
		pub method: String,
		/// API route pattern.
		pub pattern: String,
		/// Where the endpoint's input arrives.
		pub api_endpoint_input_kind: ApiEndpointInputKind,
		/// Optional URL search parameter shape for query endpoints.
		#[serde(default)]
		pub search_shape: Option<Search>,
		/// Handler TypeScript input, output, and declared error types.
		pub types: TypesContract,
	}

	/// Declaration contract body hashed into `declarations_hash`.
	#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
	#[serde(
		rename_all = "camelCase",
		bound(deserialize = "Search: Deserialize<'de>")
	)]
	pub struct DeclarationContractBody<Search = ()> {
		/// Declaration contract format version.
		pub format_version: u32,
		/// Named TypeScript declarations referenced by handler types, sorted by name.
		#[serde(default)]
		pub type_declarations: Vec<TypeDeclarationContract>,
		/// Server view loader declarations sorted by pattern.
		#[serde(default)]
		pub view_loaders: Vec<ViewLoaderContract<Search>>,
		/// Client-only view declarations sorted by pattern.
		#[serde(default)]
		pub client_views: Vec<ClientViewContract<Search>>,
		/// Optional dedicated in-layout not-found view declaration.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub not_found_view: Option<Box<NotFoundViewContract>>,
		/// API endpoint declarations sorted by method and pattern.
		#[serde(default)]
		pub api_endpoints: Vec<ApiEndpointContract<Search>>,
	}

	impl<Search: Clone> DeclarationContractBody<Search> {
		/// Returns a copy of this contract body with all source `location`
		/// diagnostics cleared for canonical hashing.
		pub fn without_locations(&self) -> Self {
			Self {
				format_version: self.format_version,
				type_declarations: self.type_declarations.clone(),
				view_loaders: self
					.view_loaders
					.iter()
					.map(|loader| ViewLoaderContract {
						location: None,
						..loader.clone()
					})
					.collect(),
				client_views: self
					.client_views
					.iter()
					.map(|view| ClientViewContract {
						location: None,
						..view.clone()
					})
					.collect(),
				not_found_view: self.not_found_view.as_deref().map(|view| {
					Box::new(NotFoundViewContract {
						location: None,
						..view.clone()
					})
				}),
				api_endpoints: self
					.api_endpoints
					.iter()
					.map(|endpoint| ApiEndpointContract {
						location: None,
						..endpoint.clone()
					})
					.collect(),
			}
		}
	}

	/// Complete declaration contract JSON document exchanged between `vorma` and `vorma-build`.
	#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
	#[serde(
		rename_all = "camelCase",
		bound(deserialize = "Search: Deserialize<'de>")
	)]
	pub struct DeclarationContractFile<Search = ()> {
		/// BLAKE3 hash of the canonical contract body without source locations.
		pub declarations_hash: String,
		/// Flattened contract body.
		#[serde(flatten)]
		pub contract: DeclarationContractBody<Search>,
	}

	/// Build-ready declaration contract without runtime URL search shapes.
	pub type DeclarationContract = DeclarationContractFile<IgnoredSearchShape>;

	impl<Search> DeclarationContractFile<Search> {
		/// Drops runtime URL search shapes to produce a build-ready [`DeclarationContract`]
		/// without serializing or reparsing JSON.
		pub fn into_build_contract(self) -> DeclarationContract {
			DeclarationContractFile {
				declarations_hash: self.declarations_hash,
				contract: DeclarationContractBody {
					format_version: self.contract.format_version,
					type_declarations: self.contract.type_declarations,
					view_loaders: self
						.contract
						.view_loaders
						.into_iter()
						.map(|loader| ViewLoaderContract {
							location: loader.location,
							pattern: loader.pattern,
							client_view_file: loader.client_view_file,
							search_shape: loader.search_shape.map(|_| IgnoredSearchShape),
							client_only_search_shape: loader
								.client_only_search_shape
								.map(|_| IgnoredSearchShape),
							client_only_search_type: loader.client_only_search_type,
							types: loader.types,
						})
						.collect(),
					client_views: self
						.contract
						.client_views
						.into_iter()
						.map(|view| ClientViewContract {
							location: view.location,
							pattern: view.pattern,
							client_view_file: view.client_view_file,
							client_only_search_shape: view
								.client_only_search_shape
								.map(|_| IgnoredSearchShape),
							client_only_search_type: view.client_only_search_type,
						})
						.collect(),
					not_found_view: self.contract.not_found_view,
					api_endpoints: self
						.contract
						.api_endpoints
						.into_iter()
						.map(|endpoint| ApiEndpointContract {
							location: endpoint.location,
							api_endpoint_kind: endpoint.api_endpoint_kind,
							method: endpoint.method,
							pattern: endpoint.pattern,
							api_endpoint_input_kind: endpoint.api_endpoint_input_kind,
							search_shape: endpoint.search_shape.map(|_| IgnoredSearchShape),
							types: endpoint.types,
						})
						.collect(),
				},
			}
		}
	}
}

pub use wire_types::{
	ApiEndpointContract, ApiEndpointInputKind, ApiEndpointKind, BuildMetadataDocument,
	ClientModuleMetadata, ClientViewContract, DeclarationContract, DeclarationContractBody,
	DeclarationContractFile, DevCspMetadata, IgnoredSearchShape, NotFoundViewContract, RuntimeMode,
	TypeDeclarationContract, TypeTextContract, TypesContract, ViewLoaderContract,
};
