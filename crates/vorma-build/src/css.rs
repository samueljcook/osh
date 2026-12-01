//! LightningCSS bundling, CSS Modules, `@public/` URL rewriting, and Rolldown CSS plugin.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::anyhow;
use lightningcss::bundler::{Bundler as CssBundler, FileProvider};
use lightningcss::css_modules;
use lightningcss::stylesheet::{MinifyOptions, ParserOptions, PrinterOptions};
use lightningcss::values::url::Url as CssUrl;
use lightningcss::visit_types;
use lightningcss::visitor::{Visit, VisitTypes, Visitor};
use rolldown_common::{ModuleType, side_effects::HookSideEffects};
use rolldown_plugin::{
	HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs, HookResolveIdOutput,
	HookResolveIdReturn, HookUsage, Plugin, PluginContext, SharedLoadPluginContext,
};

use crate::error::BuildError;
use crate::public_assets::{StaticPublicAssetProjection, to_published_file_url};

/// Specifier prefix for build-time static public asset imports and CSS `url(...)` references.
pub(crate) const PUBLIC_ASSET_SPECIFIER_PREFIX: &str = "@public/";

/// Virtual module ID prefix for side-effect plain CSS files (per-importer IDs).
pub(crate) const VIRTUAL_CSS_PREFIX: &str = "\0vorma-css:";

/// Virtual module ID prefix for CSS Module files (`*.module.css`).
pub(crate) const VIRTUAL_CSS_MOD_PREFIX: &str = "\0vorma-css-mod:";

/// Query suffix separating canonical CSS path from per-importer hash in plain CSS virtual IDs.
pub(crate) const VIRTUAL_CSS_FROM_QUERY: &str = "?from=";

/// Result of compiling one CSS entrypoint with LightningCSS.
#[derive(Clone, Debug)]
pub(crate) struct BundledCss {
	pub(crate) code: String,
	pub(crate) exports: BTreeMap<String, String>,
	pub(crate) sources: BTreeSet<PathBuf>,
	pub(crate) referenced_public_urls: BTreeSet<String>,
}

/// One emitted CSS file recorded by [`VormaCssPlugin`].
#[derive(Clone, Debug)]
pub(crate) struct CompiledCssArtifact {
	pub(crate) file_name: String,
	pub(crate) url: String,
	pub(crate) hash_hex: String,
	pub(crate) referenced_public_urls: BTreeSet<String>,
}

/// Shared state accumulated by [`VormaCssPlugin`] during one Rolldown build pass.
#[derive(Debug, Default)]
pub(crate) struct CssBuildTracker {
	/// Static imports in source order for each parsed module.
	pub(crate) imports: BTreeMap<String, Vec<String>>,
	/// Canonical CSS path -> compiled output CSS artifact.
	pub(crate) compiled: BTreeMap<String, CompiledCssArtifact>,
	/// Watched CSS source files encountered during bundling.
	pub(crate) watched_files: BTreeSet<PathBuf>,
}

struct PublicUrlRewriter<'a> {
	urls_by_key: &'a BTreeMap<String, String>,
	referenced_public_urls: BTreeSet<String>,
}

impl<'i> Visitor<'i> for PublicUrlRewriter<'_> {
	type Error = String;

	fn visit_types(&self) -> VisitTypes {
		visit_types!(URLS)
	}

	fn visit_url(&mut self, url: &mut CssUrl<'i>) -> Result<(), Self::Error> {
		if let Some(rest) = url.url.strip_prefix(PUBLIC_ASSET_SPECIFIER_PREFIX) {
			let (encoded_key, suffix) = split_url_suffix(rest);
			let decoded_key = decode_public_url_key(encoded_key)?;
			let published = self.urls_by_key.get(&decoded_key).ok_or_else(|| {
				format!("unknown @public asset referenced in CSS: {decoded_key:?}")
			})?;
			self.referenced_public_urls.insert(published.clone());
			let rewritten = if suffix.is_empty() {
				published.clone()
			} else {
				format!("{published}{suffix}")
			};
			url.url = rewritten.into();
		}
		Ok(())
	}
}

/// Splits any trailing `?query` or `#fragment` from an `@public/...` CSS URL.
fn split_url_suffix(rest: &str) -> (&str, &str) {
	match rest.find(['?', '#']) {
		Some(index) => (&rest[..index], &rest[index..]),
		None => (rest, ""),
	}
}

/// Decodes `%25`, `%3F`, and `%23` (and general percent-escapes) in a CSS `@public/` key.
fn decode_public_url_key(encoded: &str) -> Result<String, String> {
	let bytes = encoded.as_bytes();
	let mut out = Vec::with_capacity(bytes.len());
	let mut index = 0;
	while index < bytes.len() {
		if bytes[index] == b'%' {
			if index + 2 >= bytes.len() {
				return Err(format!(
					"invalid percent-encoding in @public URL: {encoded:?}"
				));
			}
			let hi = decode_hex_nibble(bytes[index + 1])
				.ok_or_else(|| format!("invalid percent-encoding in @public URL: {encoded:?}"))?;
			let lo = decode_hex_nibble(bytes[index + 2])
				.ok_or_else(|| format!("invalid percent-encoding in @public URL: {encoded:?}"))?;
			out.push((hi << 4) | lo);
			index += 3;
		} else {
			out.push(bytes[index]);
			index += 1;
		}
	}
	String::from_utf8(out)
		.map_err(|_| format!("invalid UTF-8 in percent-decoded @public URL: {encoded:?}"))
}

fn decode_hex_nibble(byte: u8) -> Option<u8> {
	match byte {
		b'0'..=b'9' => Some(byte - b'0'),
		b'a'..=b'f' => Some(byte - b'a' + 10),
		b'A'..=b'F' => Some(byte - b'A' + 10),
		_ => None,
	}
}

/// Compiles one CSS file with LightningCSS, resolving `@import`, rewriting
/// `url("@public/...")` references, optionally enabling CSS Modules, and
/// optionally minifying the output.
pub(crate) fn bundle_css_file(
	entry: &Path,
	is_module: bool,
	minify: bool,
	public_assets: &StaticPublicAssetProjection,
) -> Result<BundledCss, BuildError> {
	let fs_provider = FileProvider::new();
	let parser_options = ParserOptions {
		css_modules: is_module.then(css_modules::Config::default),
		..ParserOptions::default()
	};
	let mut bundler = CssBundler::new(&fs_provider, None, parser_options);
	let mut stylesheet = bundler.bundle(entry).map_err(|err| BuildError::Css {
		path: entry.to_path_buf(),
		message: err.to_string(),
	})?;

	let mut rewriter = PublicUrlRewriter {
		urls_by_key: &public_assets.urls_by_key,
		referenced_public_urls: BTreeSet::new(),
	};
	stylesheet
		.visit(&mut rewriter)
		.map_err(|err| BuildError::Css {
			path: entry.to_path_buf(),
			message: err,
		})?;
	let referenced_public_urls = rewriter.referenced_public_urls;

	if minify {
		stylesheet
			.minify(MinifyOptions::default())
			.map_err(|err| BuildError::Css {
				path: entry.to_path_buf(),
				message: err.to_string(),
			})?;
	}

	let printed = stylesheet
		.to_css(PrinterOptions {
			minify,
			..PrinterOptions::default()
		})
		.map_err(|err| BuildError::Css {
			path: entry.to_path_buf(),
			message: err.to_string(),
		})?;

	let mut exports = BTreeMap::new();
	if let Some(css_exports) = printed.exports {
		for (local, export) in css_exports {
			let mut names = vec![export.name];
			for reference in export.composes {
				match reference {
					css_modules::CssModuleReference::Local { name }
					| css_modules::CssModuleReference::Global { name } => names.push(name),
					css_modules::CssModuleReference::Dependency { specifier, name } => {
						return Err(BuildError::Css {
							path: entry.to_owned(),
							message: format!(
								"unresolved composed class {name:?} from {specifier:?}"
							),
						});
					}
				}
			}
			exports.insert(local, names.join(" "));
		}
	}

	Ok(BundledCss {
		code: printed.code,
		sources: stylesheet.sources.iter().map(PathBuf::from).collect(),
		exports,
		referenced_public_urls,
	})
}

/// Compiles optional `critical.css` for inline `<style>` embedding in `<head>`.
pub(crate) fn bundle_critical_css(
	critical_css_file: Option<&Path>,
	minify: bool,
	public_assets: &StaticPublicAssetProjection,
) -> Result<(String, BTreeSet<PathBuf>), BuildError> {
	let Some(path) = critical_css_file else {
		return Ok(Default::default());
	};
	let bundled = bundle_css_file(path, false, minify, public_assets)?;
	Ok((bundled.code, bundled.sources))
}

/// Rolldown plugin that compiles plain `.css` and `*.module.css` imports with
/// LightningCSS, emits content-hashed `<stem>-<hash>.css` files, and records exact
/// per-module CSS attribution without creating empty shared JS chunks.
#[derive(Debug)]
pub(crate) struct VormaCssPlugin {
	pub(crate) public_assets: Arc<StaticPublicAssetProjection>,
	pub(crate) out_public_dir: PathBuf,
	pub(crate) serve_url_path_prefix: String,
	pub(crate) minify: bool,
	pub(crate) tracker: Arc<Mutex<CssBuildTracker>>,
}

impl Plugin for VormaCssPlugin {
	fn name(&self) -> Cow<'static, str> {
		Cow::Borrowed("vorma-css")
	}

	fn register_hook_usage(&self) -> HookUsage {
		HookUsage::ResolveId | HookUsage::Load | HookUsage::ModuleParsed
	}

	async fn module_parsed(
		&self,
		_ctx: &PluginContext,
		info: Arc<rolldown_common::ModuleInfo>,
		_module: &rolldown_common::NormalModule,
	) -> rolldown_plugin::HookNoopReturn {
		let mut tracker = self
			.tracker
			.lock()
			.expect("CSS tracker lock is not poisoned");
		tracker.imports.insert(
			info.id.to_string(),
			info.imported_ids.iter().map(ToString::to_string).collect(),
		);
		let path = Path::new(info.id.as_str());
		if path.is_absolute() && path.is_file() {
			tracker.watched_files.insert(path.to_owned());
		}
		Ok(())
	}

	async fn resolve_id(
		&self,
		_ctx: &PluginContext,
		args: &HookResolveIdArgs<'_>,
	) -> HookResolveIdReturn {
		if !args.specifier.ends_with(".css") {
			return Ok(None);
		}
		let importer = args.importer.ok_or_else(|| {
			anyhow!(
				"CSS file cannot be a top-level JS entry: {}",
				args.specifier
			)
		})?;
		let resolved = if Path::new(args.specifier).is_absolute() {
			PathBuf::from(args.specifier)
		} else {
			let importer_path = Path::new(importer);
			importer_path
				.parent()
				.ok_or_else(|| anyhow!("importer has no parent directory: {importer}"))?
				.join(args.specifier)
		};
		let canonical = fs::canonicalize(&resolved).map_err(|err| {
			anyhow!(
				"failed to resolve CSS import {:?} from {:?}: {err}",
				args.specifier,
				importer
			)
		})?;
		let canonical_str = canonical.to_string_lossy().into_owned();

		let is_module = canonical_str.ends_with(".module.css");
		let (id, side_effects) = if is_module {
			(
				format!("{VIRTUAL_CSS_MOD_PREFIX}{canonical_str}"),
				HookSideEffects::False,
			)
		} else {
			let importer_hex = blake3::hash(importer.as_bytes()).to_hex();
			let importer_hash = &importer_hex.as_str()[..12];
			(
				format!(
					"{VIRTUAL_CSS_PREFIX}{canonical_str}{VIRTUAL_CSS_FROM_QUERY}{importer_hash}"
				),
				HookSideEffects::NoTreeshake,
			)
		};
		Ok(Some(HookResolveIdOutput {
			id: id.into(),
			side_effects: Some(side_effects),
			..Default::default()
		}))
	}

	async fn load(&self, _ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
		let (canonical_str, is_module) =
			if let Some(rest) = args.id.strip_prefix(VIRTUAL_CSS_MOD_PREFIX) {
				(rest, true)
			} else if let Some(rest) = args.id.strip_prefix(VIRTUAL_CSS_PREFIX) {
				(
					rest.split_once(VIRTUAL_CSS_FROM_QUERY)
						.map_or(rest, |(path, _)| path),
					false,
				)
			} else {
				return Ok(None);
			};

		let already_compiled = {
			let tracker = self
				.tracker
				.lock()
				.expect("CSS tracker lock is not poisoned");
			tracker.compiled.contains_key(canonical_str)
		};

		let js_code = if is_module {
			let path = Path::new(canonical_str);
			let bundled = bundle_css_file(path, true, self.minify, &self.public_assets)
				.map_err(|err| anyhow!("{err}"))?;
			let artifact = write_css_artifact(
				path,
				true,
				&bundled,
				&self.out_public_dir,
				&self.serve_url_path_prefix,
			)?;
			let mut tracker = self
				.tracker
				.lock()
				.expect("CSS tracker lock is not poisoned");
			tracker
				.watched_files
				.extend(bundled.sources.iter().cloned());
			tracker.compiled.insert(canonical_str.to_owned(), artifact);
			format!(
				"export default {};\n",
				serde_json::to_string(&bundled.exports)?
			)
		} else {
			if !already_compiled {
				let path = Path::new(canonical_str);
				let bundled = bundle_css_file(path, false, self.minify, &self.public_assets)
					.map_err(|err| anyhow!("{err}"))?;
				let artifact = write_css_artifact(
					path,
					false,
					&bundled,
					&self.out_public_dir,
					&self.serve_url_path_prefix,
				)?;
				let mut tracker = self
					.tracker
					.lock()
					.expect("CSS tracker lock is not poisoned");
				tracker
					.watched_files
					.extend(bundled.sources.iter().cloned());
				tracker.compiled.insert(canonical_str.to_owned(), artifact);
			}
			String::new()
		};

		let side_effects = if is_module {
			HookSideEffects::False
		} else {
			HookSideEffects::NoTreeshake
		};

		Ok(Some(HookLoadOutput {
			code: js_code.into(),
			side_effects: Some(side_effects),
			module_type: Some(ModuleType::Js),
			..Default::default()
		}))
	}
}

fn write_css_artifact(
	source_path: &Path,
	is_module: bool,
	bundled: &BundledCss,
	out_public_dir: &Path,
	serve_url_path_prefix: &str,
) -> anyhow::Result<CompiledCssArtifact> {
	let hash = blake3::hash(bundled.code.as_bytes());
	let hash_hex = hash.to_hex().to_string();
	let suffix = &hash_hex[..12];
	let raw_stem = source_path
		.file_stem()
		.and_then(|s| s.to_str())
		.unwrap_or("style");
	let stem = if is_module {
		raw_stem.trim_end_matches(".module")
	} else {
		raw_stem
	};
	let sanitized_stem: String = stem
		.chars()
		.map(|ch| {
			if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
				ch
			} else {
				'_'
			}
		})
		.collect();
	let file_name = format!("{sanitized_stem}-{suffix}.css");
	let out_path = out_public_dir.join(&file_name);
	if !out_path.exists() {
		fs::write(&out_path, bundled.code.as_bytes())?;
	}
	let url = to_published_file_url(serve_url_path_prefix, &file_name);
	Ok(CompiledCssArtifact {
		file_name,
		url,
		hash_hex,
		referenced_public_urls: bundled.referenced_public_urls.clone(),
	})
}
