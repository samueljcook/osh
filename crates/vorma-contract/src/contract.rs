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

/// Development browser control ES module path served by `vorma`.
pub const DEV_CLIENT_SCRIPT_PATH: &str = "/.vorma/dev-client.js";

/// Development rebuild overlay stylesheet path served by `vorma`.
pub const DEV_OVERLAY_CSS_PATH: &str = "/.vorma/dev-overlay.css";

/// Loopback SSE path served by `vorma dev` for browser live updates.
pub const DEV_EVENTS_PATH: &str = "/.vorma/events";

/// SSE event `kind` sent while `vorma dev` is rebuilding.
pub const DEV_EVENT_REBUILDING: &str = "rebuilding";

/// SSE event `kind` requesting a full browser reload.
pub const DEV_EVENT_RELOAD: &str = "reload";

/// SSE event `kind` requesting in-place client loader revalidation.
pub const DEV_EVENT_REVALIDATE: &str = "revalidate";

/// SSE event `kind` requesting an in-place critical CSS swap.
pub const DEV_EVENT_CSS: &str = "css";

/// SSE event `kind` requesting in-place stylesheet `<link>` swaps.
pub const DEV_EVENT_CSS_LINKS: &str = "css-links";

/// SSE event `kind` reporting a development build or server error.
pub const DEV_EVENT_ERROR: &str = "error";

/// SSE event `kind` reporting that the development server is ready.
pub const DEV_EVENT_READY: &str = "ready";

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

/// `Cache-Control` header value for content-hashed static assets in both
/// development and production.
pub const IMMUTABLE_CACHE_CONTROL: &str = "public, max-age=31536000, immutable";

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

/// `Content-Type` header value for UTF-8 JavaScript modules.
pub const JAVASCRIPT_CONTENT_TYPE: &str = "text/javascript; charset=utf-8";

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

/// Element `id` of the JSON development configuration `<script>` element.
pub const DEV_CONFIG_ELEMENT_ID: &str = "vorma-dev-config";

/// Content-Security-Policy source token denying all sources for a directive.
pub const CSP_SOURCE_NONE: &str = "'none'";

/// Content-Security-Policy source token permitting same-origin sources for a directive.
pub const CSP_SOURCE_SELF: &str = "'self'";

/// Content-Security-Policy `default-src` directive name.
pub const CSP_DIRECTIVE_DEFAULT_SRC: &str = "default-src";

/// Content-Security-Policy `script-src` directive name.
pub const CSP_DIRECTIVE_SCRIPT_SRC: &str = "script-src";

/// Content-Security-Policy `style-src` directive name.
pub const CSP_DIRECTIVE_STYLE_SRC: &str = "style-src";

/// Content-Security-Policy `connect-src` directive name.
pub const CSP_DIRECTIVE_CONNECT_SRC: &str = "connect-src";

/// Content-Security-Policy `img-src` directive name.
pub const CSP_DIRECTIVE_IMG_SRC: &str = "img-src";

/// Content-Security-Policy `font-src` directive name.
pub const CSP_DIRECTIVE_FONT_SRC: &str = "font-src";

/// Content-Security-Policy `worker-src` directive name.
pub const CSP_DIRECTIVE_WORKER_SRC: &str = "worker-src";

/// Content-Security-Policy `base-uri` directive name.
pub const CSP_DIRECTIVE_BASE_URI: &str = "base-uri";

/// Content-Security-Policy `frame-ancestors` directive name.
pub const CSP_DIRECTIVE_FRAME_ANCESTORS: &str = "frame-ancestors";

/// Content-Security-Policy `form-action` directive name.
pub const CSP_DIRECTIVE_FORM_ACTION: &str = "form-action";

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

/// Global `Symbol.for(...)` registry key on `globalThis` holding registered Vorma host hooks
/// (`loadStyledModule`, `onDevRevalidate`, `onDevCssLinks`).
pub const HOST_HOOKS_SYMBOL_KEY: &str = "@vorma/client/hostHooks";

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

/// Named export exposed by every synthesized immediate transition pack module.
pub const PACK_VIEWS_EXPORT_NAME: &str = "views";

/// Wire and generated-type value for blocking navigation transitions.
pub const TRANSITION_MODE_BLOCKING: &str = "blocking";

/// Wire and generated-type value for immediate navigation transitions.
pub const TRANSITION_MODE_IMMEDIATE: &str = "immediate";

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

/// Returns whether `scope` is a valid non-empty printable visibility-scope identifier.
pub fn is_valid_visibility_scope(scope: &str) -> bool {
	!scope.is_empty()
		&& scope
			.bytes()
			.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':'))
}

/// Returns whether `id` is a valid non-empty immediate-pack identifier suitable for
/// published chunk filenames.
pub fn is_valid_immediate_pack_id(id: &str) -> bool {
	!id.is_empty()
		&& id
			.bytes()
			.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

mod wire_types {
	use std::collections::{BTreeMap, BTreeSet};

	use primitives_rs::path_matcher::Segment;
	use serde::{Deserialize, Serialize};

	use crate::search::SearchShape;

	fn is_false(value: &bool) -> bool {
		!*value
	}

	fn default_true() -> bool {
		true
	}

	/// Navigation transition mode declared for a view route.
	///
	/// Choose [`Self::Blocking`] (the default) for document-style routes where
	/// views should render only after all loader data and managed stylesheets
	/// are ready, with zero loading boilerplate and zero layout shift.
	///
	/// Choose [`Self::Immediate`] for interactive screens that should commit
	/// synchronously at `t = 0 ms` on revisits and (when bundled into an
	/// `immediate_pack` on the web or registered as a bundled view on desktop
	/// or mobile) on unprepared cold first visits.
	#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
	#[serde(rename_all = "lowercase")]
	pub enum TransitionMode {
		/// Waits for server loaders, client loaders, view modules, and managed
		/// stylesheets before committing the next route.
		///
		/// In TypeScript, blocking views receive ready `serverOutput` and
		/// `clientOutput` values directly. To skip the server round trip on a
		/// cached revisit, every view in the matched route chain must declare
		/// `staleTimeMillis` (Vorma uses the minimum window across the chain).
		#[default]
		Blocking,
		/// Commits the route synchronously at `t = 0 ms` whenever its view
		/// module is resident and reconciles server and client loader data
		/// asynchronously in place.
		///
		/// In TypeScript, immediate views receive `LayerDataState<T, E>`
		/// (`pending`, `ready` with `revalidating`, or `error` with `retryFn`)
		/// for their `serverOutput` and `clientOutput` props. A client-only
		/// immediate route commits with zero server requests and works offline.
		/// On the web, unprepared cold first visits require bundling the route
		/// into an `immediate_pack` under an enclosing shell layout; without a
		/// pack, only cached revisits transition at `t = 0 ms`.
		///
		/// During background reconciliation, a server redirect replaces the
		/// optimistic history entry so that navigating Back does not loop, a
		/// declared error or not-found response transitions into the nearest
		/// hierarchical error boundary, a build-skew response triggers a full
		/// document reload, and a superseding navigation interrupts the older
		/// background work.
		Immediate,
	}

	impl TransitionMode {
		/// Returns whether this mode is [`TransitionMode::Blocking`].
		pub fn is_blocking(&self) -> bool {
			*self == Self::Blocking
		}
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

	/// Owned compiled nested path matcher pattern stored in build metadata.
	#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
	pub struct CompiledPatternMetadata {
		/// Present when matcher encoding changed the authored pattern spelling or for
		/// standalone shadow patterns.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub pattern: Option<String>,
		/// Compiled path matcher segments in route order.
		pub segments: Vec<Segment>,
	}

	/// One route entry inside an authorized immediate transition pack in `metadata.json`.
	#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
	#[serde(rename_all = "camelCase")]
	pub struct ImmediatePackRouteMetadata {
		/// Declared route pattern.
		pub pattern: String,
		/// Compiled path matcher representation for local pack matching.
		pub compiled_pattern: CompiledPatternMetadata,
		/// Whether this route runs a Rust server loader.
		#[serde(default, skip_serializing_if = "is_false")]
		pub has_server_loader: bool,
		/// Whether this route's client view defines a `clientLoader`.
		#[serde(default, skip_serializing_if = "is_false")]
		pub has_client_loader: bool,
		/// Server-owned URL search parameter shape when declared.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub search_shape: Option<SearchShape>,
		/// Client-owned URL search parameter shape when declared.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub client_only_search_shape: Option<SearchShape>,
	}

	/// One authorized, layout-scoped immediate transition pack in `metadata.json`.
	#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
	#[serde(rename_all = "camelCase")]
	pub struct ImmediatePackMetadata {
		/// Unique pack identifier.
		pub id: String,
		/// Shell layout route pattern whose successful commit authorizes this pack.
		pub shell_pattern: String,
		/// Published URL path of the co-bundled pack ES module entry chunk.
		pub import_url: String,
		/// Published URL paths of static chunk dependencies to preload for this pack.
		#[serde(default, skip_serializing_if = "Vec::is_empty")]
		pub dep_urls: Vec<String>,
		/// Published URL paths of CSS bundles required by this pack in cascade order.
		#[serde(default, skip_serializing_if = "Vec::is_empty")]
		pub css_bundle_urls: Vec<String>,
		/// Sorted, deduplicated visibility scopes shared by the shell and every route in the pack.
		#[serde(default, skip_serializing_if = "Vec::is_empty")]
		pub visibility_scopes: Vec<String>,
		/// Immediate routes bundled into this pack.
		pub routes: Vec<ImmediatePackRouteMetadata>,
		/// Registered more-specific sibling patterns outside the pack that can shadow
		/// a dynamic or splat route inside this pack.
		#[serde(default, skip_serializing_if = "Vec::is_empty")]
		pub shadow_patterns: Vec<CompiledPatternMetadata>,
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
		/// Bundled immediate transition packs keyed by pack identifier.
		#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
		pub immediate_packs: BTreeMap<String, ImmediatePackMetadata>,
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
	#[serde(rename_all = "camelCase")]
	pub struct ViewLoaderContract {
		/// Source location string for diagnostics.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub location: Option<String>,
		/// View route pattern.
		pub pattern: String,
		/// Optional client view source file path relative to the build root.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub client_view_file: Option<String>,
		/// Sorted, deduplicated visibility scopes required to access this view.
		#[serde(default, skip_serializing_if = "Vec::is_empty")]
		pub visibility_scopes: Vec<String>,
		/// Navigation transition mode declared for this view.
		#[serde(default, skip_serializing_if = "TransitionMode::is_blocking")]
		pub transition_mode: TransitionMode,
		/// Whether this view executes a Rust server loader (`true` for server view loaders).
		#[serde(default = "default_true")]
		pub has_server_loader: bool,
		/// Optional URL search parameter shape for server-parsed search input.
		#[serde(default)]
		pub search_shape: Option<SearchShape>,
		/// Optional URL search parameter shape for browser-only search input.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub client_only_search_shape: Option<SearchShape>,
		/// Optional TypeScript type text for browser-only search input.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub client_only_search_type: Option<TypeTextContract>,
		/// Handler TypeScript input, output, and declared error types.
		pub types: TypesContract,
	}

	/// One client-only view declaration in the declaration contract.
	#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
	#[serde(rename_all = "camelCase")]
	pub struct ClientViewContract {
		/// Source location string for diagnostics.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub location: Option<String>,
		/// View route pattern.
		pub pattern: String,
		/// Client view source file path relative to the build root.
		pub client_view_file: String,
		/// Sorted, deduplicated visibility scopes required to access this view.
		#[serde(default, skip_serializing_if = "Vec::is_empty")]
		pub visibility_scopes: Vec<String>,
		/// Navigation transition mode declared for this view.
		#[serde(default, skip_serializing_if = "TransitionMode::is_blocking")]
		pub transition_mode: TransitionMode,
		/// Whether this view executes a Rust server loader (`false` for client-only views).
		#[serde(default)]
		pub has_server_loader: bool,
		/// Optional URL search parameter shape for browser-only search input.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub client_only_search_shape: Option<SearchShape>,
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
		/// Sorted, deduplicated visibility scopes required to access this not-found view.
		#[serde(default, skip_serializing_if = "Vec::is_empty")]
		pub visibility_scopes: Vec<String>,
		/// Server loader output and declared error types, absent for a client-only not-found view.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub types: Option<TypesContract>,
	}

	/// One authorized, layout-scoped immediate transition pack in the declaration contract.
	#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
	#[serde(rename_all = "camelCase")]
	pub struct ImmediatePackContract {
		/// Unique pack identifier.
		pub id: String,
		/// Shell layout route pattern whose successful commit authorizes this pack.
		pub shell_pattern: String,
		/// Sorted, deduplicated immediate route patterns bundled into this pack.
		pub route_patterns: Vec<String>,
		/// Sorted, deduplicated visibility scopes shared by the shell and every route in the pack.
		#[serde(default, skip_serializing_if = "Vec::is_empty")]
		pub visibility_scopes: Vec<String>,
	}

	/// One API endpoint declaration in the declaration contract.
	#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
	#[serde(rename_all = "camelCase")]
	pub struct ApiEndpointContract {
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
		pub search_shape: Option<SearchShape>,
		/// Handler TypeScript input, output, and declared error types.
		pub types: TypesContract,
	}

	/// Declaration contract body hashed into `declarations_hash`.
	#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
	#[serde(rename_all = "camelCase")]
	pub struct DeclarationContractBody {
		/// Declaration contract format version.
		pub format_version: u32,
		/// Named TypeScript declarations referenced by handler types, sorted by name.
		#[serde(default)]
		pub type_declarations: Vec<TypeDeclarationContract>,
		/// Server view loader declarations sorted by pattern.
		#[serde(default)]
		pub view_loaders: Vec<ViewLoaderContract>,
		/// Client-only view declarations sorted by pattern.
		#[serde(default)]
		pub client_views: Vec<ClientViewContract>,
		/// Optional dedicated in-layout not-found view declaration.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pub not_found_view: Option<Box<NotFoundViewContract>>,
		/// Authorized immediate transition pack declarations sorted by pack ID.
		#[serde(default, skip_serializing_if = "Vec::is_empty")]
		pub immediate_packs: Vec<ImmediatePackContract>,
		/// API endpoint declarations sorted by method and pattern.
		#[serde(default)]
		pub api_endpoints: Vec<ApiEndpointContract>,
	}

	impl DeclarationContractBody {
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
				immediate_packs: self.immediate_packs.clone(),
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
	#[serde(rename_all = "camelCase")]
	pub struct DeclarationContractFile {
		/// BLAKE3 hash of the canonical contract body without source locations.
		pub declarations_hash: String,
		/// Flattened contract body.
		#[serde(flatten)]
		pub contract: DeclarationContractBody,
	}

	/// Declaration contract exchanged between `vorma` and `vorma-build`.
	pub type DeclarationContract = DeclarationContractFile;
}

pub use wire_types::{
	ApiEndpointContract, ApiEndpointInputKind, ApiEndpointKind, BuildMetadataDocument,
	ClientModuleMetadata, ClientViewContract, CompiledPatternMetadata, DeclarationContract,
	DeclarationContractBody, DeclarationContractFile, DevCspMetadata, ImmediatePackContract,
	ImmediatePackMetadata, ImmediatePackRouteMetadata, NotFoundViewContract, RuntimeMode,
	TransitionMode, TypeDeclarationContract, TypeTextContract, TypesContract, ViewLoaderContract,
};
