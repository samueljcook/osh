//! Explicit configuration types and declarative `vorma.toml` loading for `vorma-build`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use rolldown_plugin::__inner::SharedPluginable;
use serde::Deserialize;

use crate::error::BuildError;

/// Default URL path prefix under which immutable hashed build outputs are served.
pub const DEFAULT_ASSET_URL_PREFIX: &str = "/_vorma/";

/// Which build pipeline mode is executing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildMode {
	/// Minified production build written atomically to `<dist_dir>/prod`.
	Prod,
	/// Unminified development build written to `<dist_dir>/dev`.
	Dev,
}

/// How `vorma-build` obtains the server application's declaration contract.
#[derive(Clone, Debug)]
pub enum ContractSource {
	/// Declaration contract JSON produced directly in-process via
	/// `vorma::App::export_contract_json`.
	InlineJson(String),
	/// Executable and arguments executed without a shell from `root_dir`.
	///
	/// If any element equals `"{contract_file}"`, `vorma-build` replaces that
	/// element with the temporary contract output path; otherwise `vorma-build`
	/// appends the temporary contract output path as the final argument.
	ServerCommand(Vec<String>),
}

/// How Rolldown's native OXC transformer compiles JSX in client source files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JsxMode {
	/// Automatic JSX runtime with `react/jsx-runtime` (and `react/jsx-dev-runtime` in dev).
	React,
	/// Automatic JSX runtime with `preact/jsx-runtime` (and `preact/jsx-dev-runtime` in dev).
	Preact,
	/// Custom automatic or classic JSX configuration.
	Custom {
		/// `"automatic"` or `"classic"`.
		runtime: String,
		/// Module import source for `"automatic"` runtime.
		import_source: Option<String>,
		/// Pragma factory for `"classic"` runtime.
		pragma: Option<String>,
		/// Fragment factory for `"classic"` runtime.
		pragma_frag: Option<String>,
	},
	/// Disable JSX compilation (for pure TypeScript renderers such as `@effect/ui`).
	None,
}

/// Source map emission strategy for client JavaScript bundles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourcemapMode {
	/// Emit no source maps in either mode.
	None,
	/// Emit external `.js.map` files in development and omit them in production.
	DevOnly,
	/// Emit external `.js.map` files alongside chunks in both modes.
	File,
	/// Embed source maps inline as data URLs.
	Inline,
	/// Emit external `.js.map` files without `sourceMappingURL` comments.
	Hidden,
}

/// Static public asset source directory, published URL prefix, root files, and
/// optional dynamic-asset map directories.
#[derive(Clone, Debug)]
pub struct StaticPublicAssetsConfig {
	/// Directory containing static public asset source files, resolved relative
	/// to [`VormaBuildConfig::root_dir`] when relative.
	pub src_dir: PathBuf,
	/// URL path prefix under which immutable hashed build outputs are served
	/// (for example `"/_vorma/"` or `"/static/"`). Must begin and end with `'/'`.
	pub serve_url_path_prefix: String,
	/// Optional unhashed files inside `src_dir` (for example `"favicon.ico"` or
	/// `"robots.txt"`) that are also published and served at `/<name>`.
	pub root_files: Vec<String>,
	/// Optional subdirectories inside `src_dir` (for example `"icons/flags"`)
	/// exposed as frozen hashed URL maps via `@public-map/<dir>` ESM imports.
	pub dynamic_asset_dirs: Vec<PathBuf>,
}

impl StaticPublicAssetsConfig {
	/// Creates a static public assets configuration for `src_dir` using
	/// [`DEFAULT_ASSET_URL_PREFIX`] (`"/_vorma/"`), no root files, and no
	/// dynamic asset directories.
	pub fn new(src_dir: impl Into<PathBuf>) -> Self {
		Self {
			src_dir: src_dir.into(),
			serve_url_path_prefix: DEFAULT_ASSET_URL_PREFIX.to_owned(),
			root_files: Vec::new(),
			dynamic_asset_dirs: Vec::new(),
		}
	}
}

/// Generic external command hook executed before bundling (and re-run on watched
/// changes during `dev`).
///
/// Use this escape hatch for external tools such as `@tailwindcss/cli`, icon
/// spriters, or code generators without coupling `vorma-build` to any specific tool.
#[derive(Clone, Debug)]
pub struct CommandHook {
	/// Executable and arguments run directly without a shell.
	pub cmd: Vec<String>,
	/// Optional working directory (defaults to [`VormaBuildConfig::root_dir`]).
	pub cwd: Option<PathBuf>,
	/// Extra environment variables supplied to the command.
	pub env: BTreeMap<String, String>,
	/// Files or directories that re-trigger this hook during `dev`.
	pub watch_paths: Vec<PathBuf>,
}

/// Client bundling, JSX, CSS, and generated TypeScript configuration.
#[derive(Clone, Debug)]
pub struct ClientConfig {
	/// Browser entry module (for example `"client/main.tsx"`).
	pub entry_file: PathBuf,
	/// Destination path for generated TypeScript contracts (for example
	/// `"client/vorma.gen.ts"`). Must not lie inside `dist_dir` or
	/// `static_public_assets.src_dir`.
	pub ts_gen_out_file: PathBuf,
	/// Optional critical CSS entrypoint bundled and inlined into `<head>`.
	pub critical_css_file: Option<PathBuf>,
	/// Optional explicit client view mapping (`pattern -> file path`) merged
	/// with any `client_view_file` paths declared in the Rust contract.
	///
	/// Explicit entries override contract entries for the same pattern, which
	/// allows one shared Rust server to build multiple renderer clients.
	pub client_views: BTreeMap<String, PathBuf>,
	/// Native OXC JSX mode (`React`, `Preact`, `Custom`, or `None`).
	pub jsx: JsxMode,
	/// Source map emission mode.
	pub sourcemap: SourcemapMode,
	/// Optional ES/browser target string for OXC lowering (for example `"es2022"`).
	pub target: Option<String>,
	/// Compile-time constant replacements passed to Rolldown's `define`.
	pub define: BTreeMap<String, String>,
	/// Module specifiers treated as external by Rolldown.
	pub external: Vec<String>,
	/// Optional additional Rust Rolldown plugins for advanced build customization.
	pub extra_rolldown_plugins: Vec<SharedPluginable>,
}

/// Action triggered by a matching [`DevOnChangeRule`] in development mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DevAction {
	/// Ask connected browsers to revalidate active route loader data without a full reload.
	RevalidateClientData,
	/// Ask connected browsers to perform a full document reload.
	HardBrowserReload,
	/// Rebuild and restart the application's Rust server process.
	RestartServer,
}

/// File watch rule mapping glob patterns to one or more [`DevAction`] values.
#[derive(Clone, Debug)]
pub struct DevOnChangeRule {
	/// Glob patterns relative to [`VormaBuildConfig::root_dir`]. A leading `'!'`
	/// excludes matching files from earlier patterns in the same rule.
	pub triggers: Vec<String>,
	/// Actions requested when a matching file changes.
	pub actions: Vec<DevAction>,
}

/// Development server compilation and supervision settings.
#[derive(Clone, Debug)]
pub struct DevServerConfig {
	/// Path to the application server's `Cargo.toml`, resolved relative to `root_dir`.
	pub cargo_manifest_file: PathBuf,
	/// Name of the Cargo binary target to build and run.
	pub cargo_bin: String,
	/// Extra arguments passed to `cargo build`.
	pub cargo_args: Vec<String>,
	/// Extra arguments passed to the compiled server executable when serving HTTP traffic.
	pub bin_args: Vec<String>,
	/// Arguments passed to the compiled server executable to export its
	/// declaration contract file (for example `["--export-contract"]`).
	///
	/// `vorma-build` replaces `"{contract_file}"` if present or appends the
	/// temporary contract file path as the final argument.
	pub export_contract_args: Vec<String>,
	/// First local TCP port probed when selecting a free port for the server.
	pub preferred_port: u16,
	/// Extra environment variables passed to the development server process.
	pub env: BTreeMap<String, String>,
}

/// Development orchestration settings used by [`crate::dev`].
#[derive(Clone, Debug)]
pub struct DevConfig {
	/// Rust server compilation and supervision settings.
	pub server: DevServerConfig,
	/// Optional extra file-change rules for non-Rust, non-client assets read at runtime.
	pub on_change: Vec<DevOnChangeRule>,
}

/// Top-level explicit configuration for `vorma-build`.
#[derive(Clone, Debug)]
pub struct VormaBuildConfig {
	/// Base directory against which every relative path in this configuration resolves.
	pub root_dir: PathBuf,
	/// Directory containing `prod/` and `dev/` build outputs.
	pub dist_dir: PathBuf,
	/// Static public asset source directory and published URL prefix.
	pub static_public_assets: StaticPublicAssetsConfig,
	/// How the build reads the Rust application's declaration contract.
	pub contract: ContractSource,
	/// Optional server command executed to verify the staged production build
	/// before promoting it into `<dist_dir>/prod`.
	///
	/// `vorma-build` replaces `"{build_dir}"` if present or appends the staged
	/// build directory path as the final argument.
	pub verify_server_cmd: Option<Vec<String>>,
	/// Client entry, views, JSX, CSS, and TypeScript generation settings.
	pub client: ClientConfig,
	/// Generic external command hooks executed before each build.
	pub pre_build_hooks: Vec<CommandHook>,
	/// Development server and watch settings (required only for [`crate::dev`]).
	pub dev: Option<DevConfig>,
}

/// Validated absolute paths derived from [`VormaBuildConfig`].
#[derive(Clone, Debug)]
pub(crate) struct ResolvedLayout {
	pub(crate) root_dir: PathBuf,
	pub(crate) dist_dir: PathBuf,
	pub(crate) build_dir: PathBuf,
	pub(crate) public_dir: PathBuf,
	pub(crate) metadata_path: PathBuf,
	pub(crate) static_public_assets_src_dir: PathBuf,
	pub(crate) serve_url_path_prefix: String,
	pub(crate) root_files: Vec<String>,
	pub(crate) dynamic_asset_dirs: Vec<String>,
	pub(crate) entry_file: PathBuf,
	pub(crate) ts_gen_out_file: PathBuf,
	pub(crate) critical_css_file: Option<PathBuf>,
}

impl VormaBuildConfig {
	/// Replaces [`VormaBuildConfig::contract`] with an in-process declaration
	/// contract JSON string (for example from `vorma::App::export_contract_json`).
	pub fn with_inline_contract(mut self, json: String) -> Self {
		self.contract = ContractSource::InlineJson(json);
		self
	}

	/// Parses declarative `vorma.toml` text using `default_root_dir` as the base
	/// directory unless the TOML document specifies `root_dir`.
	pub fn from_toml_str(
		toml_str: &str,
		default_root_dir: impl Into<PathBuf>,
	) -> Result<Self, BuildError> {
		Self::from_toml_str_inner(toml_str, default_root_dir.into(), None)
	}

	/// Reads and parses a declarative `vorma.toml` file from disk, resolving
	/// relative paths against the directory that contains the TOML file unless
	/// the file overrides `root_dir`.
	pub fn from_toml_file(path: impl AsRef<Path>) -> Result<Self, BuildError> {
		let path = path.as_ref();
		let raw = fs::read_to_string(path).map_err(|err| BuildError::io(path, err))?;
		let base_dir = path
			.parent()
			.filter(|parent| !parent.as_os_str().is_empty())
			.unwrap_or_else(|| Path::new("."))
			.to_path_buf();
		Self::from_toml_str_inner(&raw, base_dir, None)
	}

	/// Reads and parses a declarative `vorma.toml` file from disk and attaches
	/// an explicit [`ContractSource`] (such as `ContractSource::InlineJson`
	/// linked directly from the application's Rust route declarations).
	pub fn from_toml_file_with_contract(
		path: impl AsRef<Path>,
		contract: ContractSource,
	) -> Result<Self, BuildError> {
		let path = path.as_ref();
		let raw = fs::read_to_string(path).map_err(|err| BuildError::io(path, err))?;
		let base_dir = path
			.parent()
			.filter(|parent| !parent.as_os_str().is_empty())
			.unwrap_or_else(|| Path::new("."))
			.to_path_buf();
		Self::from_toml_str_inner(&raw, base_dir, Some(contract))
	}

	fn from_toml_str_inner(
		toml_str: &str,
		default_root_dir: PathBuf,
		override_contract: Option<ContractSource>,
	) -> Result<Self, BuildError> {
		let doc: TomlConfigDoc = toml::from_str(toml_str).map_err(|err| {
			BuildError::InvalidConfig(format!("failed to parse vorma.toml: {err}"))
		})?;
		let root_dir = match doc.root_dir {
			Some(dir) => resolve_path(&default_root_dir, &dir),
			None => default_root_dir,
		};
		let contract = match override_contract {
			Some(source) => source,
			None => {
				let Some(contract_doc) = doc.contract else {
					return Err(BuildError::InvalidConfig(
						"vorma.toml must define [contract] with server_cmd unless a ContractSource is supplied in Rust"
							.to_owned(),
					));
				};
				ContractSource::ServerCommand(contract_doc.server_cmd)
			}
		};
		let jsx = match doc.client.jsx {
			TomlJsx::Short(name) => match name.as_str() {
				"react" => JsxMode::React,
				"preact" => JsxMode::Preact,
				"none" => JsxMode::None,
				other => {
					return Err(BuildError::InvalidConfig(format!(
						"invalid client.jsx value {other:?}; expected \"react\", \"preact\", \"none\", or a custom JSX table"
					)));
				}
			},
			TomlJsx::Custom {
				runtime,
				import_source,
				pragma,
				pragma_frag,
			} => JsxMode::Custom {
				runtime,
				import_source,
				pragma,
				pragma_frag,
			},
		};
		let sourcemap = match doc.client.sourcemap.as_deref() {
			None | Some("dev-only") => SourcemapMode::DevOnly,
			Some("none") => SourcemapMode::None,
			Some("file") => SourcemapMode::File,
			Some("inline") => SourcemapMode::Inline,
			Some("hidden") => SourcemapMode::Hidden,
			Some(other) => {
				return Err(BuildError::InvalidConfig(format!(
					"invalid client.sourcemap value {other:?}; expected \"none\", \"dev-only\", \"file\", \"inline\", or \"hidden\""
				)));
			}
		};
		let dev = match doc.dev {
			None => None,
			Some(dev_doc) => {
				let mut on_change = Vec::with_capacity(dev_doc.on_change.len());
				for rule in dev_doc.on_change {
					let mut actions = Vec::with_capacity(rule.actions.len());
					for action in rule.actions {
						let parsed = match action.as_str() {
							"revalidate-client-data" => DevAction::RevalidateClientData,
							"hard-browser-reload" => DevAction::HardBrowserReload,
							"restart-server" => DevAction::RestartServer,
							other => {
								return Err(BuildError::InvalidConfig(format!(
									"invalid dev.on_change action {other:?}; expected \"revalidate-client-data\", \"hard-browser-reload\", or \"restart-server\""
								)));
							}
						};
						actions.push(parsed);
					}
					on_change.push(DevOnChangeRule {
						triggers: rule.triggers,
						actions,
					});
				}
				Some(DevConfig {
					server: DevServerConfig {
						cargo_manifest_file: dev_doc.server.cargo_manifest_file,
						cargo_bin: dev_doc.server.cargo_bin,
						cargo_args: dev_doc.server.cargo_args,
						bin_args: dev_doc.server.bin_args,
						export_contract_args: dev_doc
							.server
							.export_contract_args
							.unwrap_or_else(|| vec!["--export-contract".to_owned()]),
						preferred_port: dev_doc.server.preferred_port.unwrap_or(8080),
						env: dev_doc.server.env,
					},
					on_change,
				})
			}
		};

		Ok(Self {
			root_dir,
			dist_dir: doc.dist_dir.unwrap_or_else(|| PathBuf::from("dist")),
			static_public_assets: StaticPublicAssetsConfig {
				src_dir: doc.static_public_assets.src_dir,
				serve_url_path_prefix: doc
					.static_public_assets
					.serve_url_path_prefix
					.unwrap_or_else(|| DEFAULT_ASSET_URL_PREFIX.to_owned()),
				root_files: doc.static_public_assets.root_files,
				dynamic_asset_dirs: doc.static_public_assets.dynamic_asset_dirs,
			},
			contract,
			verify_server_cmd: doc.verify_server_cmd,
			client: ClientConfig {
				entry_file: doc.client.entry_file,
				ts_gen_out_file: doc.client.ts_gen_out_file,
				critical_css_file: doc.client.critical_css_file,
				client_views: doc.client.client_views,
				jsx,
				sourcemap,
				target: doc.client.target,
				define: doc.client.define,
				external: doc.client.external,
				extra_rolldown_plugins: Vec::new(),
			},
			pre_build_hooks: doc
				.pre_build_hooks
				.into_iter()
				.map(|hook| CommandHook {
					cmd: hook.cmd,
					cwd: hook.cwd,
					env: hook.env,
					watch_paths: hook.watch_paths,
				})
				.collect(),
			dev,
		})
	}

	/// Resolves and validates paths for the given [`BuildMode`].
	pub(crate) fn resolve_layout(&self, mode: BuildMode) -> Result<ResolvedLayout, BuildError> {
		if self.root_dir.as_os_str().is_empty() {
			return Err(BuildError::InvalidConfig(
				"root_dir must not be empty".to_owned(),
			));
		}
		let root_dir = if self.root_dir.is_absolute() {
			self.root_dir.clone()
		} else {
			std::env::current_dir()
				.map_err(|err| BuildError::io(".", err))?
				.join(&self.root_dir)
		};
		let dist_dir = resolve_path(&root_dir, &self.dist_dir);
		let static_src = resolve_path(&root_dir, &self.static_public_assets.src_dir);
		let entry_file = resolve_path(&root_dir, &self.client.entry_file);
		let ts_gen_out_file = resolve_path(&root_dir, &self.client.ts_gen_out_file);
		let critical_css_file = self
			.client
			.critical_css_file
			.as_ref()
			.map(|path| resolve_path(&root_dir, path));

		let prefix = &self.static_public_assets.serve_url_path_prefix;
		if !prefix.starts_with('/') || !prefix.ends_with('/') {
			return Err(BuildError::InvalidConfig(format!(
				"static_public_assets.serve_url_path_prefix must begin and end with '/', got {prefix:?}"
			)));
		}
		if prefix.contains('?') || prefix.contains('#') || prefix.contains('\\') {
			return Err(BuildError::InvalidConfig(format!(
				"static_public_assets.serve_url_path_prefix must be a clean URL path prefix, got {prefix:?}"
			)));
		}
		let mut root_files = Vec::with_capacity(self.static_public_assets.root_files.len());
		for root_file in &self.static_public_assets.root_files {
			let normalized =
				validate_clean_relative_posix(root_file, "static_public_assets.root_files")?;
			root_files.push(normalized);
		}
		let mut dynamic_asset_dirs =
			Vec::with_capacity(self.static_public_assets.dynamic_asset_dirs.len());
		for dir in &self.static_public_assets.dynamic_asset_dirs {
			let raw = dir.to_str().ok_or_else(|| {
				BuildError::InvalidConfig(format!(
					"static_public_assets.dynamic_asset_dirs entry must be valid UTF-8: {}",
					dir.display()
				))
			})?;
			let trimmed = raw.trim_end_matches('/');
			let normalized =
				validate_clean_relative_posix(trimmed, "static_public_assets.dynamic_asset_dirs")?;
			dynamic_asset_dirs.push(normalized);
		}

		if ts_gen_out_file.starts_with(&dist_dir) {
			return Err(BuildError::InvalidConfig(format!(
				"client.ts_gen_out_file ({}) must not be inside dist_dir ({})",
				ts_gen_out_file.display(),
				dist_dir.display()
			)));
		}
		if ts_gen_out_file.starts_with(&static_src) {
			return Err(BuildError::InvalidConfig(format!(
				"client.ts_gen_out_file ({}) must not be inside static_public_assets.src_dir ({})",
				ts_gen_out_file.display(),
				static_src.display()
			)));
		}
		if !entry_file.is_file() {
			return Err(BuildError::InvalidConfig(format!(
				"client.entry_file does not exist: {}",
				entry_file.display()
			)));
		}
		if let Some(critical) = &critical_css_file
			&& !critical.is_file()
		{
			return Err(BuildError::InvalidConfig(format!(
				"client.critical_css_file does not exist: {}",
				critical.display()
			)));
		}
		for hook in &self.pre_build_hooks {
			if hook.cmd.is_empty() || hook.cmd[0].is_empty() {
				return Err(BuildError::InvalidConfig(
					"pre_build_hooks command must contain a non-empty executable".to_owned(),
				));
			}
		}
		if let Some(dev) = &self.dev {
			for rule in &dev.on_change {
				if rule.actions.is_empty() {
					return Err(BuildError::InvalidConfig(
						"dev.on_change rule must declare at least one action".to_owned(),
					));
				}
				if rule.triggers.is_empty() {
					return Err(BuildError::InvalidConfig(
						"dev.on_change rule must declare at least one trigger pattern".to_owned(),
					));
				}
				let mut has_positive = false;
				for trigger in &rule.triggers {
					if trigger.is_empty() || trigger == "!" || trigger == "/" {
						return Err(BuildError::InvalidConfig(format!(
							"invalid dev.on_change trigger pattern: {trigger:?}"
						)));
					}
					if !trigger.starts_with('!') {
						has_positive = true;
					}
				}
				if !has_positive {
					return Err(BuildError::InvalidConfig(
						"dev.on_change rule must contain at least one non-exclusion trigger pattern"
							.to_owned(),
					));
				}
			}
		}

		let build_dir_name = match mode {
			BuildMode::Prod => "prod",
			BuildMode::Dev => "dev",
		};
		let build_dir = dist_dir.join(build_dir_name);
		let public_dir = build_dir.join("public");
		let metadata_path = build_dir.join("metadata.json");

		Ok(ResolvedLayout {
			root_dir,
			dist_dir,
			build_dir,
			public_dir,
			metadata_path,
			static_public_assets_src_dir: static_src,
			serve_url_path_prefix: prefix.clone(),
			root_files,
			dynamic_asset_dirs,
			entry_file,
			ts_gen_out_file,
			critical_css_file,
		})
	}
}

fn validate_clean_relative_posix(raw: &str, field_name: &str) -> Result<String, BuildError> {
	if raw.is_empty() || raw.starts_with('/') || raw.ends_with('/') {
		return Err(BuildError::InvalidConfig(format!(
			"{field_name} entry must be a clean relative POSIX path without leading or trailing slashes, got {raw:?}"
		)));
	}
	if raw
		.split('/')
		.any(|seg| seg.is_empty() || seg == "." || seg == ".." || seg.contains(['\\', ':', '\0']))
	{
		return Err(BuildError::InvalidConfig(format!(
			"{field_name} entry contains an invalid path segment: {raw:?}"
		)));
	}
	Ok(raw.to_owned())
}

pub(crate) fn resolve_path(root: &Path, path: &Path) -> PathBuf {
	if path.is_absolute() {
		path.to_path_buf()
	} else {
		root.join(path)
	}
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TomlConfigDoc {
	root_dir: Option<PathBuf>,
	dist_dir: Option<PathBuf>,
	static_public_assets: TomlStaticPublicAssets,
	contract: Option<TomlContract>,
	verify_server_cmd: Option<Vec<String>>,
	client: TomlClient,
	#[serde(default)]
	pre_build_hooks: Vec<TomlCommandHook>,
	dev: Option<TomlDev>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TomlStaticPublicAssets {
	src_dir: PathBuf,
	serve_url_path_prefix: Option<String>,
	#[serde(default)]
	root_files: Vec<String>,
	#[serde(default)]
	dynamic_asset_dirs: Vec<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TomlContract {
	server_cmd: Vec<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum TomlJsx {
	Short(String),
	Custom {
		runtime: String,
		import_source: Option<String>,
		pragma: Option<String>,
		pragma_frag: Option<String>,
	},
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TomlClient {
	entry_file: PathBuf,
	ts_gen_out_file: PathBuf,
	critical_css_file: Option<PathBuf>,
	#[serde(default)]
	client_views: BTreeMap<String, PathBuf>,
	jsx: TomlJsx,
	sourcemap: Option<String>,
	target: Option<String>,
	#[serde(default)]
	define: BTreeMap<String, String>,
	#[serde(default)]
	external: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TomlCommandHook {
	cmd: Vec<String>,
	cwd: Option<PathBuf>,
	#[serde(default)]
	env: BTreeMap<String, String>,
	#[serde(default)]
	watch_paths: Vec<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TomlDev {
	server: TomlDevServer,
	#[serde(default)]
	on_change: Vec<TomlDevOnChangeRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TomlDevServer {
	cargo_manifest_file: PathBuf,
	cargo_bin: String,
	#[serde(default)]
	cargo_args: Vec<String>,
	#[serde(default)]
	bin_args: Vec<String>,
	export_contract_args: Option<Vec<String>>,
	preferred_port: Option<u16>,
	#[serde(default)]
	env: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TomlDevOnChangeRule {
	triggers: Vec<String>,
	actions: Vec<String>,
}
