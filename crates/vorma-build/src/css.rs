//! LightningCSS bundling, CSS Modules, `@public/` URL rewriting, and Rolldown CSS plugin.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::anyhow;
use lightningcss::bundler::{Bundler as CssBundler, FileProvider};
use lightningcss::css_modules;
use lightningcss::properties::custom::{Function as CssFunction, Token as CssToken, TokenOrValue};
use lightningcss::stylesheet::{MinifyOptions, ParserOptions, PrinterOptions};
use lightningcss::values::image::Image as CssImage;
use lightningcss::values::url::Url as CssUrl;
use lightningcss::visit_types;
use lightningcss::visitor::{Visit, VisitTypes, Visitor};
use oxc_ast_visit::Visit as VisitJs;
use rolldown_common::{ModuleType, side_effects::HookSideEffects};
use rolldown_plugin::{
	HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs, HookResolveIdOutput,
	HookResolveIdReturn, HookUsage, Plugin, PluginContext, SharedLoadPluginContext,
};

use crate::contract::{
	CSS_FILE_SUFFIX, CSS_MODULE_FILE_SUFFIX, CSS_PLUGIN_NAME, LAZY_STYLES_FILE_PREFIX,
	PUBLIC_ASSET_SPECIFIER_PREFIX, VIRTUAL_CSS_FROM_QUERY, VIRTUAL_CSS_MOD_PREFIX,
	VIRTUAL_CSS_PREFIX,
};
use crate::error::BuildError;
use crate::public_assets::{StaticPublicAssetProjection, to_published_file_url};

mod lazy;

/// Result of compiling one CSS entrypoint with LightningCSS.
#[derive(Clone, Debug)]
struct BundledCss {
	code: String,
	exports: BTreeMap<String, String>,
	sources: BTreeSet<PathBuf>,
}

/// One emitted CSS file recorded by [`VormaCssPlugin`].
#[derive(Clone, Debug)]
pub(crate) struct CompiledCssArtifact {
	pub(crate) file_name: String,
	pub(crate) url: String,
	pub(crate) hash_hex: String,
	pub(crate) code: String,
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
	/// Importing chunk names and the shared stylesheet loader, when multiple chunks use dynamic imports.
	pub(crate) lazy_runtime: Option<(String, BTreeSet<String>)>,
}

/// Returns reachable static chunks in preload order. Dynamic imports begin a separate graph.
pub(crate) fn static_chunk_imports<'a, I: IntoIterator<Item = &'a str>>(
	entry: &'a str,
	imports: impl Fn(&'a str) -> I,
) -> Vec<&'a str> {
	let mut seen = BTreeSet::from([entry]);
	let mut queue = VecDeque::from([entry]);
	let mut ordered = Vec::new();
	while let Some(id) = queue.pop_front() {
		ordered.push(id);
		for child in imports(id) {
			if seen.insert(child) {
				queue.push_back(child);
			}
		}
	}
	ordered
}

pub(crate) fn css_module_path(id: &str) -> Option<&str> {
	id.strip_prefix(VIRTUAL_CSS_MOD_PREFIX).or_else(|| {
		id.strip_prefix(VIRTUAL_CSS_PREFIX)?
			.rsplit_once(VIRTUAL_CSS_FROM_QUERY)
			.map(|(path, _)| path)
	})
}

impl CssBuildTracker {
	/// Follow source import order to preserve the cascade, independently of chunk placement.
	pub(crate) fn entry_stylesheets<'a>(
		&'a self,
		entry: Option<&'a str>,
		included: &BTreeSet<&str>,
	) -> Vec<&'a CompiledCssArtifact> {
		let mut pending: Vec<_> = entry.into_iter().collect();
		let mut visited = BTreeSet::new();
		let mut seen_urls = BTreeSet::new();
		let mut styles = Vec::new();
		while let Some(id) = pending.pop() {
			if !visited.insert(id) {
				continue;
			}
			if let Some(path) = css_module_path(id) {
				if included.contains(id)
					&& let Some(artifact) = self.compiled.get(path)
					&& seen_urls.insert(&artifact.url)
				{
					styles.push(artifact);
				}
			} else if let Some(imports) = self.imports.get(id) {
				pending.extend(imports.iter().rev().map(String::as_str));
			}
		}
		styles
	}
}

struct PublicUrlRewriter<'a> {
	urls_by_key: &'a BTreeMap<String, String>,
}

impl PublicUrlRewriter<'_> {
	fn rewrite_public_ref(&mut self, raw: &str) -> Result<Option<String>, String> {
		if let Some(rest) = raw.strip_prefix(PUBLIC_ASSET_SPECIFIER_PREFIX) {
			let (encoded_key, suffix) = split_url_suffix(rest);
			let decoded_key = vorma_path_wire::decode_percent_str(encoded_key).map_err(|err| {
				format!("invalid percent-encoding in @public URL {encoded_key:?}: {err}")
			})?;
			let published = self.urls_by_key.get(&decoded_key).ok_or_else(|| {
				format!("unknown @public asset referenced in CSS: {decoded_key:?}")
			})?;
			let rewritten = if suffix.is_empty() {
				published.clone()
			} else {
				format!("{published}{suffix}")
			};
			return Ok(Some(rewritten));
		}
		if raw.contains(PUBLIC_ASSET_SPECIFIER_PREFIX) {
			return Err(format!(
				"unreplaced static public asset reference {raw:?} in CSS; write {}<key> as the entire URL of url() or as an image in image-set()",
				PUBLIC_ASSET_SPECIFIER_PREFIX,
			));
		}
		Ok(None)
	}
}

impl<'i> Visitor<'i> for PublicUrlRewriter<'_> {
	type Error = String;

	fn visit_types(&self) -> VisitTypes {
		visit_types!(URLS | IMAGES | FUNCTIONS)
	}

	fn visit_url(&mut self, url: &mut CssUrl<'i>) -> Result<(), Self::Error> {
		if let Some(rewritten) = self.rewrite_public_ref(url.url.as_ref())? {
			url.url = rewritten.into();
		}
		Ok(())
	}

	fn visit_image(&mut self, image: &mut CssImage<'i>) -> Result<(), Self::Error> {
		// `ImageSetOption::image` carries `#[skip_type]` in LightningCSS, so
		// `ImageSet::CHILD_TYPES` omits `URLS`/`IMAGES`; traverse `ImageSet`
		// options explicitly.
		match image {
			CssImage::Url(url) => self.visit_url(url),
			CssImage::ImageSet(set) => {
				for option in &mut set.options {
					self.visit_image(&mut option.image)?;
				}
				Ok(())
			}
			_ => image.visit_children(self),
		}
	}

	fn visit_function(&mut self, function: &mut CssFunction<'i>) -> Result<(), Self::Error> {
		if function.name.0.eq_ignore_ascii_case("image-set")
			|| function.name.0.eq_ignore_ascii_case("-webkit-image-set")
		{
			for token in &mut function.arguments.0 {
				if let TokenOrValue::Token(CssToken::String(value)) = token
					&& let Some(rewritten) = self.rewrite_public_ref(value.as_ref())?
				{
					*value = rewritten.into();
				}
			}
		}
		function.visit_children(self)
	}
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CssParenKind {
	UrlOrImageSet,
	Other,
}

/// Checks that no `@public/` reference survived CSS rewriting inside `url()`,
/// `image-set()`, `-webkit-image-set()`, or unquoted CSS tokens, while
/// permitting ordinary CSS string literals (such as `content: "@public/note"`)
/// and CSS comments.
fn check_no_unreplaced_public_references(css: &str) -> Result<(), String> {
	let bytes = css.as_bytes();
	let mut index = 0usize;
	let mut parens: Vec<CssParenKind> = Vec::new();
	let mut unquoted = String::new();

	while index < bytes.len() {
		// Skip CSS block comments `/* ... */`.
		if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
			index += 2;
			while index + 1 < bytes.len() && !(bytes[index] == b'*' && bytes[index + 1] == b'/') {
				index += 1;
			}
			index = (index + 2).min(bytes.len());
			unquoted.push(' ');
			continue;
		}

		// Parse quoted CSS string literals (`"..."` or `'...'`).
		if bytes[index] == b'"' || bytes[index] == b'\'' {
			let quote = bytes[index];
			let start = index + 1;
			index += 1;
			while index < bytes.len() {
				if bytes[index] == b'\\' {
					index = (index + 2).min(bytes.len());
					continue;
				}
				if bytes[index] == quote {
					break;
				}
				index += 1;
			}
			let content = &css[start..index.min(bytes.len())];
			if index < bytes.len() {
				index += 1;
			}
			if parens.last() == Some(&CssParenKind::UrlOrImageSet) {
				let decoded = decode_css_escapes(content);
				if decoded.contains(PUBLIC_ASSET_SPECIFIER_PREFIX) {
					return Err(format!(
						"unreplaced static public asset reference {decoded:?} in CSS; write {}<key> as the entire URL of url() or as an image in image-set()",
						PUBLIC_ASSET_SPECIFIER_PREFIX,
					));
				}
			}
			unquoted.push(' ');
			continue;
		}

		if bytes[index] == b'(' {
			let kind = if ends_with_url_or_image_set_fn(&css[..index]) {
				CssParenKind::UrlOrImageSet
			} else {
				CssParenKind::Other
			};
			parens.push(kind);
			unquoted.push('(');
			index += 1;
			continue;
		}

		if bytes[index] == b')' {
			parens.pop();
			unquoted.push(')');
			index += 1;
			continue;
		}

		let ch = css[index..].chars().next().expect("valid UTF-8");
		unquoted.push(ch);
		index += ch.len_utf8();
	}

	let decoded_unquoted = decode_css_escapes(&unquoted);
	if let Some(pos) = decoded_unquoted.find(PUBLIC_ASSET_SPECIFIER_PREFIX) {
		let token_start = decoded_unquoted[..pos]
			.rfind(|ch: char| ch.is_whitespace() || matches!(ch, ';' | '{' | '}' | ',' | '(' | ')'))
			.map_or(0, |idx| idx + 1);
		let token_end = decoded_unquoted[pos..]
			.find(|ch: char| ch.is_whitespace() || matches!(ch, ';' | '{' | '}' | ',' | '(' | ')'))
			.map_or(decoded_unquoted.len(), |offset| pos + offset);
		let token = &decoded_unquoted[token_start..token_end];
		return Err(format!(
			"unreplaced static public asset reference {token:?} in CSS; write {}<key> as the entire URL of url() or as an image in image-set()",
			PUBLIC_ASSET_SPECIFIER_PREFIX,
		));
	}
	Ok(())
}

fn ends_with_url_or_image_set_fn(before_paren: &str) -> bool {
	const NAMES: &[&str] = &["url", "image-set", "-webkit-image-set"];
	for name in NAMES {
		if before_paren.len() >= name.len() {
			let start = before_paren.len() - name.len();
			if before_paren.is_char_boundary(start)
				&& before_paren[start..].eq_ignore_ascii_case(name)
			{
				let preceded_by_ident = before_paren[..start]
					.chars()
					.next_back()
					.is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-');
				if !preceded_by_ident {
					return true;
				}
			}
		}
	}
	false
}

/// Decodes CSS backslash escape sequences (hex escapes, escaped newlines, and
/// escaped punctuation) inside a CSS token or string.
fn decode_css_escapes(value: &str) -> String {
	let mut out = String::with_capacity(value.len());
	let mut chars = value.chars().peekable();
	while let Some(ch) = chars.next() {
		if ch != '\\' {
			out.push(ch);
			continue;
		}
		match chars.peek().copied() {
			None => out.push('\\'),
			Some('\n' | '\x0C') => {
				chars.next();
			}
			Some('\r') => {
				chars.next();
				if chars.peek() == Some(&'\n') {
					chars.next();
				}
			}
			Some(first) if first.is_ascii_hexdigit() => {
				let mut hex = String::with_capacity(6);
				while hex.len() < 6
					&& let Some(&digit) = chars.peek()
					&& digit.is_ascii_hexdigit()
				{
					hex.push(digit);
					chars.next();
				}
				// CSS consumes one optional trailing whitespace after a hex escape.
				match chars.peek().copied() {
					Some('\r') => {
						chars.next();
						if chars.peek() == Some(&'\n') {
							chars.next();
						}
					}
					Some(' ' | '\t' | '\n' | '\x0C') => {
						chars.next();
					}
					_ => {}
				}
				let decoded = u32::from_str_radix(&hex, 16)
					.ok()
					.filter(|&cp| cp != 0 && cp <= 0x10_FFFF && !(0xD800..=0xDFFF).contains(&cp))
					.and_then(char::from_u32)
					.unwrap_or('\u{FFFD}');
				out.push(decoded);
			}
			Some(escaped) => {
				chars.next();
				out.push(escaped);
			}
		}
	}
	out
}

/// Splits any trailing `?query` or `#fragment` from an `@public/...` CSS URL.
fn split_url_suffix(rest: &str) -> (&str, &str) {
	match rest.find(['?', '#']) {
		Some(index) => (&rest[..index], &rest[index..]),
		None => (rest, ""),
	}
}

/// Compiles one CSS file with LightningCSS, resolving `@import`, rewriting
/// `url("@public/...")` references, optionally enabling CSS Modules, and
/// optionally minifying the output.
fn bundle_css_file(
	entry: &Path,
	is_module: bool,
	minify: bool,
	urls_by_key: &BTreeMap<String, String>,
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

	let mut rewriter = PublicUrlRewriter { urls_by_key };
	stylesheet
		.visit(&mut rewriter)
		.map_err(|err| BuildError::Css {
			path: entry.to_path_buf(),
			message: err,
		})?;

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

	check_no_unreplaced_public_references(&printed.code).map_err(|message| BuildError::Css {
		path: entry.to_path_buf(),
		message,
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
	})
}

/// Compiles optional `critical.css` for inline `<style>` embedding in `<head>`.
pub(crate) fn bundle_critical_css(
	critical_css_file: Option<&Path>,
	minify: bool,
	urls_by_key: &BTreeMap<String, String>,
) -> Result<(String, BTreeSet<PathBuf>), BuildError> {
	let Some(path) = critical_css_file else {
		return Ok(Default::default());
	};
	let bundled = bundle_css_file(path, false, minify, urls_by_key)?;
	Ok((bundled.code, bundled.sources))
}

/// Rolldown plugin that compiles plain `.css` and `*.module.css` imports with
/// LightningCSS, emits content-hashed `<stem>-<hash>.css` files, and records exact
/// per-module CSS attribution without creating empty shared JS chunks.
#[derive(Debug)]
pub(crate) struct VormaCssPlugin {
	pub(crate) public_assets: Arc<StaticPublicAssetProjection>,
	pub(crate) serve_url_path_prefix: String,
	pub(crate) minify: bool,
	pub(crate) tracker: Arc<Mutex<CssBuildTracker>>,
}

#[derive(Default)]
struct DynamicImports<'a> {
	literals: Vec<(&'a str, oxc_span::Span)>,
}

impl<'a> VisitJs<'a> for DynamicImports<'a> {
	fn visit_import_expression(&mut self, expr: &oxc_ast::ast::ImportExpression<'a>) {
		if let oxc_ast::ast::Expression::StringLiteral(literal) = &expr.source
			&& let Some(value) = literal.value.as_str()
		{
			self.literals.push((value, expr.span));
		}
		oxc_ast_visit::walk::walk_import_expression(self, expr);
	}
}

impl Plugin for VormaCssPlugin {
	fn name(&self) -> Cow<'static, str> {
		Cow::Borrowed(CSS_PLUGIN_NAME)
	}

	fn register_hook_usage(&self) -> HookUsage {
		HookUsage::ResolveId | HookUsage::Load | HookUsage::ModuleParsed | HookUsage::RenderChunk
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

	async fn render_chunk(
		&self,
		ctx: &PluginContext,
		args: &rolldown_plugin::HookRenderChunkArgs<'_>,
	) -> rolldown_plugin::HookRenderChunkReturn {
		if args.chunk.dynamic_imports.is_empty() {
			return Ok(None);
		}
		let mut tracker = self
			.tracker
			.lock()
			.expect("CSS tracker lock is not poisoned");
		let mut styles_by_chunk = BTreeMap::new();
		for filename in &args.chunk.dynamic_imports {
			let Some(target) = args.chunks.get(filename) else {
				continue;
			};
			let reachable = static_chunk_imports(filename.as_str(), |file| {
				args.chunks
					.get(file)
					.into_iter()
					.flat_map(|chunk| chunk.imports.iter().map(|id| id.as_str()))
			});
			let included = reachable
				.into_iter()
				.filter_map(|file| args.chunks.get(file))
				.flat_map(|chunk| chunk.modules.keys.iter().map(|id| id.as_str()))
				.collect();
			let styles = tracker.entry_stylesheets(
				target.facade_module_id.as_ref().map(|id| id.as_str()),
				&included,
			);
			if !styles.is_empty() {
				let urls: Vec<_> = styles.iter().map(|style| &style.url).collect();
				styles_by_chunk.insert(filename.as_str(), serde_json::to_string(&urls)?);
			}
		}
		if styles_by_chunk.is_empty() {
			return Ok(None);
		}
		let allocator = oxc_allocator::Allocator::default();
		let parsed =
			oxc_parser::Parser::new(&allocator, args.code.as_str(), oxc_span::SourceType::mjs())
				.parse();
		if !parsed.diagnostics.is_empty() {
			return Err(anyhow!(
				"could not locate dynamic imports in {}",
				args.chunk.filename
			));
		}
		let mut imports = DynamicImports::default();
		imports.visit_program(&parsed.program);
		let mut code = string_wizard::MagicString::new(args.code.as_str());
		let mut load_style = "__vormaLoadStyledModule".to_owned();
		while args.code.contains(&load_style) {
			load_style.push('$');
		}
		let mut rewritten = false;
		for (specifier, span) in imports.literals {
			let Some(urls) = specifier
				.strip_prefix("./")
				.and_then(|file| styles_by_chunk.get(file))
			else {
				continue;
			};
			code.prepend_right(
				span.start,
				format!(
					"{load_style}(new URL({}, import.meta.url), {urls}, () => ",
					serde_json::to_string(specifier)?
				),
			)
			.map_err(anyhow::Error::msg)?;
			code.append_left(span.end, ")")
				.map_err(anyhow::Error::msg)?;
			rewritten = true;
		}
		if !rewritten {
			return Ok(None);
		}
		if args
			.chunks
			.values()
			.filter(|chunk| !chunk.dynamic_imports.is_empty())
			.take(2)
			.count()
			== 1
		{
			code.prepend(lazy::inline_function(&load_style));
		} else {
			if tracker.lazy_runtime.is_none() {
				let lazy_module = lazy::export_module();
				let hash = blake3::hash(lazy_module.as_bytes()).to_hex();
				let filename = format!("{LAZY_STYLES_FILE_PREFIX}{}.js", &hash.as_str()[..12]);
				ctx.emit_file(
					rolldown_common::EmittedAsset {
						file_name: Some(filename.clone().into()),
						source: lazy_module.to_owned().into(),
						..Default::default()
					},
					None,
					None,
				)?;
				tracker.lazy_runtime = Some((
					to_published_file_url(&self.serve_url_path_prefix, &filename),
					BTreeSet::new(),
				));
			}
			let (url, importers) = tracker
				.lazy_runtime
				.as_mut()
				.expect("shared stylesheet loader is initialized");
			importers.insert(args.chunk.filename.to_string());
			code.prepend(format!(
				"import {load_style} from {};\n",
				serde_json::to_string(url)?
			));
		}
		Ok(Some(rolldown_plugin::HookRenderChunkOutput {
			code: code.to_string(),
			map: rolldown_plugin::HookTransformOutputMap::from_if_enabled(
				args.options.sourcemap.is_some(),
				|| {
					code.source_map(string_wizard::SourceMapOptions {
						hires: string_wizard::Hires::Boundary,
						include_content: false,
						source: Arc::from(args.chunk.filename.as_str()),
					})
				},
			),
		}))
	}

	async fn resolve_id(
		&self,
		ctx: &PluginContext,
		args: &HookResolveIdArgs<'_>,
	) -> HookResolveIdReturn {
		let Some(importer) = args.importer else {
			return Ok(None);
		};
		if args.specifier.starts_with('\0')
			|| ((args.specifier.starts_with('.') || Path::new(args.specifier).is_absolute())
				&& !args.specifier.ends_with(CSS_FILE_SUFFIX))
		{
			return Ok(None);
		}
		let resolved = ctx
			.resolve(
				args.specifier,
				Some(importer),
				Some(rolldown_plugin::PluginContextResolveOptions {
					import_kind: args.kind,
					custom: Arc::clone(&args.custom),
					attributes: args.attributes.clone(),
					..Default::default()
				}),
			)
			.await?;
		let resolved = match resolved {
			Ok(id) => id,
			Err(err) if args.specifier.ends_with(CSS_FILE_SUFFIX) => {
				return Err(anyhow!(
					"failed to resolve CSS import {:?} from {importer:?}: {err}",
					args.specifier
				));
			}
			Err(_) => return Ok(None),
		};
		if resolved.external.is_external()
			|| !resolved.id.raw_id().ends_with(CSS_FILE_SUFFIX)
			|| !Path::new(resolved.id.raw_id()).is_file()
		{
			return Ok(Some(HookResolveIdOutput::from_resolved_id(resolved)));
		}
		let canonical_str = resolved.id.raw_id();

		let is_module = canonical_str.ends_with(CSS_MODULE_FILE_SUFFIX);
		let (id, side_effects) = if is_module {
			(
				format!("{VIRTUAL_CSS_MOD_PREFIX}{canonical_str}"),
				HookSideEffects::False,
			)
		} else {
			// Plain `.css` imports use a per-importer virtual ID (`?from=<importer_hash>`) with
			// `NoTreeshake` and empty JS output so that Rolldown emits zero empty shared JS chunks
			// for shared stylesheets without dropping CSS imported by constant-only modules.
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
					rest.rsplit_once(VIRTUAL_CSS_FROM_QUERY)
						.map_or(rest, |(path, _)| path),
					false,
				)
			} else {
				return Ok(None);
			};

		let cached_plain = !is_module
			&& self
				.tracker
				.lock()
				.expect("CSS tracker lock is not poisoned")
				.compiled
				.contains_key(canonical_str);
		let mut js_code = String::new();
		if !cached_plain {
			let path = Path::new(canonical_str);
			let bundled = bundle_css_file(
				path,
				is_module,
				self.minify,
				&self.public_assets.urls_by_key,
			)
			.map_err(|err| anyhow!("{err}"))?;
			if is_module {
				js_code = format!(
					"export default {};\n",
					serde_json::to_string(&bundled.exports)?
				);
			}
			let mut tracker = self
				.tracker
				.lock()
				.expect("CSS tracker lock is not poisoned");
			tracker
				.watched_files
				.extend(bundled.sources.iter().cloned());
			tracker.compiled.insert(
				canonical_str.to_owned(),
				css_artifact(path, is_module, bundled, &self.serve_url_path_prefix),
			);
		}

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

fn css_artifact(
	source_path: &Path,
	is_module: bool,
	bundled: BundledCss,
	serve_url_path_prefix: &str,
) -> CompiledCssArtifact {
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
	let file_name = format!("{sanitized_stem}-{suffix}{CSS_FILE_SUFFIX}");
	let url = to_published_file_url(serve_url_path_prefix, &file_name);
	CompiledCssArtifact {
		file_name,
		url,
		hash_hex,
		code: bundled.code,
	}
}
