//! Rolldown browser bundling, `@public/*` and `@public-map/*` ESM asset
//! resolution, OXC static `clientLoader` detection, and per-route chunk projection.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::anyhow;
use oxc_allocator::Allocator;
use oxc_ast::ast::{
	Argument, ArrayExpressionElement, BindingPattern, ExportDefaultDeclarationKind, Expression,
	ObjectPropertyKind, PropertyKey, Statement,
};
use oxc_parser::Parser;
use oxc_span::SourceType;
use rolldown::{
	Bundler, BundlerOptions, BundlerTransformOptions, ChunkFilenamesOutputOption,
	InlineConstConfig, InlineConstMode, InlineConstOption, InputItem, IsExternal,
	OptimizationOption, OutputFormat, Platform, RawMinifyOptions, SourceMapType,
};
use rolldown_common::{
	AssetFilenamesOutputOption, Either, JsxOptions, ModuleType, Output, OutputChunk,
	side_effects::HookSideEffects,
};
use rolldown_plugin::{
	HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs, HookResolveIdOutput,
	HookResolveIdReturn, HookUsage, Plugin, PluginContext, SharedLoadPluginContext,
};

use crate::config::{BuildMode, ClientConfig, JsxMode, SourcemapMode};
use crate::css::{
	CssBuildTracker, PUBLIC_ASSET_SPECIFIER_PREFIX, VIRTUAL_CSS_FROM_QUERY, VIRTUAL_CSS_MOD_PREFIX,
	VIRTUAL_CSS_PREFIX, VormaCssPlugin,
};
use crate::error::BuildError;
use crate::metadata::{ClientModuleMetadata, PublishedOutputFile};
use crate::public_assets::{StaticPublicAssetProjection, to_published_file_url};

const VIRTUAL_PUBLIC_PREFIX: &str = "\0vorma-public:";
const PUBLIC_MAP_SPECIFIER_PREFIX: &str = "@public-map/";
const VIRTUAL_PUBLIC_MAP_PREFIX: &str = "\0vorma-public-map:";

/// Rolldown plugin resolving `@public/<key>` and `@public-map/<dir>` ESM
/// imports to side-effect-free modules.
///
/// Multi-pass `inline_const` inlines `@public/<key>` string literals directly
/// into importing chunks with zero extra shared URL chunks.
#[derive(Debug)]
struct VormaPublicAssetPlugin {
	public_assets: Arc<StaticPublicAssetProjection>,
	direct_public_urls: Arc<Mutex<BTreeSet<String>>>,
}

impl Plugin for VormaPublicAssetPlugin {
	fn name(&self) -> Cow<'static, str> {
		Cow::Borrowed("vorma-public-assets")
	}

	fn register_hook_usage(&self) -> HookUsage {
		HookUsage::ResolveId | HookUsage::Load
	}

	async fn resolve_id(
		&self,
		_ctx: &PluginContext,
		args: &HookResolveIdArgs<'_>,
	) -> HookResolveIdReturn {
		if let Some(key) = args.specifier.strip_prefix(PUBLIC_ASSET_SPECIFIER_PREFIX) {
			if !self.public_assets.urls_by_key.contains_key(key) {
				return Err(anyhow!(
					"unknown static public asset imported as {:?}; check files under static_public_assets.src_dir",
					args.specifier
				));
			}
			return Ok(Some(HookResolveIdOutput {
				id: format!("{VIRTUAL_PUBLIC_PREFIX}{key}").into(),
				side_effects: Some(HookSideEffects::False),
				..Default::default()
			}));
		}
		if let Some(dir) = args.specifier.strip_prefix(PUBLIC_MAP_SPECIFIER_PREFIX) {
			if !self.public_assets.dynamic_asset_maps.contains_key(dir) {
				return Err(anyhow!(
					"unknown dynamic asset map {:?}; declare {dir:?} in static_public_assets.dynamic_asset_dirs",
					args.specifier
				));
			}
			return Ok(Some(HookResolveIdOutput {
				id: format!("{VIRTUAL_PUBLIC_MAP_PREFIX}{dir}").into(),
				side_effects: Some(HookSideEffects::False),
				..Default::default()
			}));
		}
		Ok(None)
	}

	async fn load(&self, _ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
		if let Some(key) = args.id.strip_prefix(VIRTUAL_PUBLIC_PREFIX) {
			let url =
				self.public_assets.urls_by_key.get(key).ok_or_else(|| {
					anyhow!("missing static public asset key during load: {key:?}")
				})?;
			self.direct_public_urls
				.lock()
				.expect("direct public URLs lock is not poisoned")
				.insert(url.clone());
			let code = format!("export default {};\n", serde_json::to_string(url)?);
			return Ok(Some(HookLoadOutput {
				code: code.into(),
				side_effects: Some(HookSideEffects::False),
				module_type: Some(ModuleType::Js),
				..Default::default()
			}));
		}
		if let Some(dir) = args.id.strip_prefix(VIRTUAL_PUBLIC_MAP_PREFIX) {
			let entries = self
				.public_assets
				.dynamic_asset_maps
				.get(dir)
				.ok_or_else(|| {
					anyhow!("missing dynamic asset map directory during load: {dir:?}")
				})?;
			let code = format!(
				"export default Object.freeze({});\n",
				serde_json::to_string(entries)?
			);
			return Ok(Some(HookLoadOutput {
				code: code.into(),
				side_effects: Some(HookSideEffects::False),
				module_type: Some(ModuleType::Js),
				..Default::default()
			}));
		}
		Ok(None)
	}
}

/// Complete output of one Rolldown + LightningCSS client bundle pass.
#[derive(Clone, Debug)]
pub(crate) struct ClientBundleOutput {
	pub(crate) client_entry: ClientModuleMetadata,
	pub(crate) client_views: BTreeMap<String, ClientModuleMetadata>,
	pub(crate) emitted_files: Vec<PublishedOutputFile>,
	pub(crate) watched_files: BTreeSet<PathBuf>,
}

/// Bundles `entry_file` and every unique view file in `view_files_by_pattern`
/// into `out_public_dir` with Rolldown and LightningCSS.
pub(crate) async fn bundle_client(
	input: BundleClientInput<'_>,
) -> Result<ClientBundleOutput, BuildError> {
	let minify = input.mode == BuildMode::Prod;
	let css_tracker = Arc::new(Mutex::new(CssBuildTracker::default()));
	let direct_public_urls = Arc::new(Mutex::new(BTreeSet::new()));

	// Deduplicate view files so multiple patterns pointing to one array-view file
	// produce one shared entry chunk without duplicate Rolldown inputs.
	let mut unique_view_files: BTreeMap<PathBuf, String> = BTreeMap::new();
	let mut pattern_to_entry_name: BTreeMap<String, (String, PathBuf)> = BTreeMap::new();
	for (pattern, file_path) in input.view_files_by_pattern {
		let canonical = std::fs::canonicalize(file_path).map_err(|err| {
			BuildError::InvalidConfig(format!(
				"client view file for pattern {pattern:?} does not exist at {}: {err}",
				file_path.display()
			))
		})?;
		let next_index = unique_view_files.len();
		let entry_name = unique_view_files
			.entry(canonical.clone())
			.or_insert_with(|| format!("view-{next_index}"))
			.clone();
		pattern_to_entry_name.insert(pattern.clone(), (entry_name, canonical));
	}

	let entry_canonical = std::fs::canonicalize(input.entry_file)
		.map_err(|err| BuildError::io(input.entry_file, err))?;

	let mut inputs = Vec::with_capacity(1 + unique_view_files.len());
	inputs.push(InputItem {
		name: Some("entry".to_owned()),
		import: entry_canonical.to_string_lossy().into_owned(),
	});
	for (file_path, entry_name) in &unique_view_files {
		inputs.push(InputItem {
			name: Some(entry_name.clone()),
			import: file_path.to_string_lossy().into_owned(),
		});
	}

	let transform = build_transform_options(input.client, input.mode);
	let mode_name = match input.mode {
		BuildMode::Prod => "\"production\"",
		BuildMode::Dev => "\"development\"",
	};
	let (dev_flag, prod_flag) = match input.mode {
		BuildMode::Prod => ("false", "true"),
		BuildMode::Dev => ("true", "false"),
	};
	let mut merged_define: BTreeMap<String, String> = BTreeMap::from([
		("process.env.NODE_ENV".to_owned(), mode_name.to_owned()),
		("import.meta.env.MODE".to_owned(), mode_name.to_owned()),
		("import.meta.env.DEV".to_owned(), dev_flag.to_owned()),
		("import.meta.env.PROD".to_owned(), prod_flag.to_owned()),
	]);
	for (key, value) in &input.client.define {
		merged_define.insert(key.clone(), value.clone());
	}
	let define = Some(merged_define.into_iter().collect());
	let external = (!input.client.external.is_empty())
		.then(|| IsExternal::from(input.client.external.clone()));
	let sourcemap = match (input.client.sourcemap, input.mode) {
		(SourcemapMode::None, _) | (SourcemapMode::DevOnly, BuildMode::Prod) => None,
		(SourcemapMode::DevOnly, BuildMode::Dev) | (SourcemapMode::File, _) => {
			Some(SourceMapType::File)
		}
		(SourcemapMode::Inline, _) => Some(SourceMapType::Inline),
		(SourcemapMode::Hidden, _) => Some(SourceMapType::Hidden),
	};

	let options = BundlerOptions {
		input: Some(inputs),
		cwd: Some(input.root_dir.to_path_buf()),
		dir: Some(input.out_public_dir.to_string_lossy().into_owned()),
		platform: Some(Platform::Browser),
		format: Some(OutputFormat::Esm),
		entry_filenames: Some(ChunkFilenamesOutputOption::String(
			"[name]-[hash].js".to_owned(),
		)),
		chunk_filenames: Some(ChunkFilenamesOutputOption::String(
			"[name]-[hash].js".to_owned(),
		)),
		asset_filenames: Some(AssetFilenamesOutputOption::String(
			"[name]-[hash][extname]".to_owned(),
		)),
		sourcemap_filenames: Some(ChunkFilenamesOutputOption::String(
			"[name]-[chunkhash].js.map".to_owned(),
		)),
		sourcemap,
		define,
		external,
		minify: Some(RawMinifyOptions::Bool(minify)),
		optimization: Some(OptimizationOption {
			inline_const: Some(InlineConstOption::Config(InlineConstConfig {
				mode: Some(InlineConstMode::All),
				pass: 3,
			})),
			..Default::default()
		}),
		transform: Some(transform),
		..Default::default()
	};

	let mut plugins = Vec::with_capacity(2 + input.client.extra_rolldown_plugins.len());
	plugins.push(VormaPublicAssetPlugin::new_shared(VormaPublicAssetPlugin {
		public_assets: Arc::clone(input.public_assets),
		direct_public_urls: Arc::clone(&direct_public_urls),
	}));
	plugins.push(VormaCssPlugin::new_shared(VormaCssPlugin {
		public_assets: Arc::clone(input.public_assets),
		out_public_dir: input.out_public_dir.to_path_buf(),
		serve_url_path_prefix: input.serve_url_path_prefix.to_owned(),
		minify,
		tracker: Arc::clone(&css_tracker),
	}));
	plugins.extend(input.client.extra_rolldown_plugins.iter().cloned());

	let mut bundler = Bundler::with_plugins(options, plugins)
		.map_err(|errs| BuildError::Bundle(format_rolldown_diagnostics(&errs)))?;
	let bundle_output = bundler
		.write()
		.await
		.map_err(|errs| BuildError::Bundle(format_rolldown_diagnostics(&errs)))?;

	let mut chunks: Vec<Arc<OutputChunk>> = Vec::new();
	let mut emitted_files: Vec<PublishedOutputFile> = Vec::new();
	let mut watched_files: BTreeSet<PathBuf> = BTreeSet::new();

	for asset in bundle_output.assets {
		match asset {
			Output::Chunk(chunk) => {
				let file_name = chunk.filename.to_string();
				let url = to_published_file_url(input.serve_url_path_prefix, &file_name);
				let hash_hex = blake3::hash(chunk.code.as_bytes()).to_hex().to_string();
				emitted_files.push(PublishedOutputFile {
					file_name: file_name.clone(),
					url,
					hash_hex,
				});
				if let Some(map_filename) = &chunk.sourcemap_filename {
					let map_path = input.out_public_dir.join(map_filename);
					if let Ok(bytes) = std::fs::read(&map_path) {
						emitted_files.push(PublishedOutputFile {
							file_name: map_filename.clone(),
							url: to_published_file_url(input.serve_url_path_prefix, map_filename),
							hash_hex: blake3::hash(&bytes).to_hex().to_string(),
						});
					}
				}
				for mod_id in &chunk.modules.keys {
					let raw = mod_id.as_str();
					if !raw.starts_with('\0') {
						let path = PathBuf::from(raw);
						if path.is_file() {
							watched_files.insert(path);
						}
					}
				}
				chunks.push(chunk);
			}
			Output::Asset(file) => {
				let file_name = file.filename.to_string();
				let url = to_published_file_url(input.serve_url_path_prefix, &file_name);
				let hash_hex = blake3::hash(file.source.as_bytes()).to_hex().to_string();
				emitted_files.push(PublishedOutputFile {
					file_name,
					url,
					hash_hex,
				});
			}
		}
	}

	let tracker = css_tracker
		.lock()
		.expect("CSS tracker lock is not poisoned");
	let direct_urls = direct_public_urls
		.lock()
		.expect("direct public URLs lock is not poisoned");
	for artifact in tracker.compiled.values() {
		emitted_files.push(PublishedOutputFile {
			file_name: artifact.file_name.clone(),
			url: artifact.url.clone(),
			hash_hex: artifact.hash_hex.clone(),
		});
	}
	watched_files.extend(tracker.watched_files.iter().cloned());

	let chunks_by_filename: BTreeMap<String, Arc<OutputChunk>> = chunks
		.iter()
		.map(|chunk| (chunk.filename.to_string(), Arc::clone(chunk)))
		.collect();

	let mut entry_modules_by_name: BTreeMap<String, ClientModuleMetadata> = BTreeMap::new();
	for chunk in &chunks {
		if !chunk.is_entry {
			continue;
		}
		let module_meta = project_entry_chunk(
			chunk,
			&chunks_by_filename,
			&tracker,
			&direct_urls,
			input.serve_url_path_prefix,
		);
		entry_modules_by_name.insert(chunk.name.to_string(), module_meta);
	}

	let client_entry = entry_modules_by_name
		.remove("entry")
		.ok_or_else(|| BuildError::Bundle("Rolldown did not emit client entry chunk".to_owned()))?;

	let mut source_cache: BTreeMap<PathBuf, String> = BTreeMap::new();
	let mut client_views = BTreeMap::new();
	for (pattern, (entry_name, source_path)) in &pattern_to_entry_name {
		let mut module_meta = entry_modules_by_name
			.get(entry_name)
			.ok_or_else(|| {
				BuildError::Bundle(format!(
					"Rolldown did not emit entry chunk {entry_name:?} for route pattern {pattern:?}"
				))
			})?
			.clone();
		let source = match source_cache.get(source_path) {
			Some(cached) => cached.as_str(),
			None => {
				let read = std::fs::read_to_string(source_path)
					.map_err(|err| BuildError::io(source_path, err))?;
				source_cache.insert(source_path.clone(), read);
				source_cache
					.get(source_path)
					.map(String::as_str)
					.unwrap_or("")
			}
		};
		module_meta.has_client_loader = detect_has_client_loader(source_path, source, pattern);
		client_views.insert(pattern.clone(), module_meta);
	}

	Ok(ClientBundleOutput {
		client_entry,
		client_views,
		emitted_files,
		watched_files,
	})
}

/// Parameters for [`bundle_client`].
pub(crate) struct BundleClientInput<'a> {
	pub(crate) root_dir: &'a Path,
	pub(crate) out_public_dir: &'a Path,
	pub(crate) serve_url_path_prefix: &'a str,
	pub(crate) entry_file: &'a Path,
	pub(crate) view_files_by_pattern: &'a BTreeMap<String, PathBuf>,
	pub(crate) client: &'a ClientConfig,
	pub(crate) public_assets: &'a Arc<StaticPublicAssetProjection>,
	pub(crate) mode: BuildMode,
}

fn build_transform_options(client: &ClientConfig, mode: BuildMode) -> BundlerTransformOptions {
	let is_dev = mode == BuildMode::Dev;
	let jsx = match &client.jsx {
		JsxMode::React => Some(Either::Right(JsxOptions {
			runtime: Some("automatic".to_owned()),
			import_source: Some("react".to_owned()),
			development: Some(is_dev),
			..Default::default()
		})),
		JsxMode::Preact => Some(Either::Right(JsxOptions {
			runtime: Some("automatic".to_owned()),
			import_source: Some("preact".to_owned()),
			development: Some(is_dev),
			..Default::default()
		})),
		JsxMode::Custom {
			runtime,
			import_source,
			pragma,
			pragma_frag,
		} => Some(Either::Right(JsxOptions {
			runtime: Some(runtime.clone()),
			import_source: import_source.clone(),
			pragma: pragma.clone(),
			pragma_frag: pragma_frag.clone(),
			development: Some(is_dev),
			..Default::default()
		})),
		JsxMode::None => None,
	};
	BundlerTransformOptions {
		jsx,
		target: client.target.clone().map(Either::Left),
		..Default::default()
	}
}

fn project_entry_chunk(
	entry_chunk: &OutputChunk,
	chunks_by_filename: &BTreeMap<String, Arc<OutputChunk>>,
	tracker: &CssBuildTracker,
	direct_public_urls: &BTreeSet<String>,
	serve_url_path_prefix: &str,
) -> ClientModuleMetadata {
	// Walk only static chunk imports (never dynamic_imports).
	let mut visited_order = Vec::new();
	let mut visited_set = BTreeSet::new();
	let mut queue = VecDeque::new();

	let entry_filename = entry_chunk.filename.to_string();
	visited_set.insert(entry_filename.clone());
	queue.push_back(entry_filename.clone());

	while let Some(filename) = queue.pop_front() {
		visited_order.push(filename.clone());
		if let Some(chunk) = chunks_by_filename.get(&filename) {
			for import_file in &chunk.imports {
				let dep_name = import_file.to_string();
				if chunks_by_filename.contains_key(&dep_name)
					&& visited_set.insert(dep_name.clone())
				{
					queue.push_back(dep_name);
				}
			}
		}
	}

	let import_url = to_published_file_url(serve_url_path_prefix, &entry_filename);
	let mut dep_urls = Vec::new();
	let mut included_modules = BTreeSet::new();
	let mut referenced_public_urls = BTreeSet::new();

	for filename in &visited_order {
		if filename != &entry_filename {
			dep_urls.push(to_published_file_url(serve_url_path_prefix, filename));
		}
		let Some(chunk) = chunks_by_filename.get(filename) else {
			continue;
		};
		// Surviving content-hashed `@public/*` URLs present in emitted JS chunk code.
		for public_url in direct_public_urls {
			if chunk.code.contains(public_url.as_str()) {
				referenced_public_urls.insert(public_url.clone());
			}
		}
		included_modules.extend(chunk.modules.keys.iter().map(|id| id.as_str()));
	}

	// Rolldown can inline modules and split a route across chunks. Walk the entry's static imports
	// in source order so that content hashes and chunk placement cannot change the CSS cascade,
	// while emitting only CSS virtual modules that survived tree-shaking in `included_modules`.
	let mut css_bundle_urls = Vec::new();
	let mut seen_css = BTreeSet::new();
	let mut visited = BTreeSet::new();
	let mut pending = Vec::new();
	if let Some(entry) = &entry_chunk.facade_module_id {
		pending.push(entry.as_str());
	}
	while let Some(id) = pending.pop() {
		let css = id
			.strip_prefix(VIRTUAL_CSS_PREFIX)
			.or_else(|| id.strip_prefix(VIRTUAL_CSS_MOD_PREFIX));
		if let Some(raw) = css {
			let path = raw
				.split_once(VIRTUAL_CSS_FROM_QUERY)
				.map_or(raw, |(path, _)| path);
			if included_modules.contains(id)
				&& let Some(artifact) = tracker.compiled.get(path)
				&& seen_css.insert(&artifact.url)
			{
				css_bundle_urls.push(artifact.url.clone());
				referenced_public_urls.extend(artifact.referenced_public_urls.iter().cloned());
			}
		} else if visited.insert(id)
			&& let Some(imports) = tracker.imports.get(id)
		{
			pending.extend(imports.iter().rev().map(String::as_str));
		}
	}

	ClientModuleMetadata {
		import_url,
		dep_urls,
		css_bundle_urls,
		referenced_static_public_asset_urls: referenced_public_urls.into_iter().collect(),
		has_client_loader: false,
	}
}

/// Statically determines whether a client view module defines a `clientLoader`
/// for `target_pattern`.
///
/// Conservative on unrecognized or spread constructs (returns `true` whenever a
/// `clientLoader` cannot be ruled out statically) so that valid client loaders
/// always receive `compiledPattern` on the wire.
pub(crate) fn detect_has_client_loader(
	file_path: &Path,
	source: &str,
	target_pattern: &str,
) -> bool {
	let Ok(source_type) = SourceType::from_path(file_path) else {
		return true;
	};
	let allocator = Allocator::default();
	let parsed = Parser::new(&allocator, source, source_type).parse();
	if !parsed.diagnostics.is_empty() {
		return true;
	}

	let mut top_level_inits: BTreeMap<&str, &Expression<'_>> = BTreeMap::new();
	let mut default_expr: Option<&Expression<'_>> = None;

	for stmt in &parsed.program.body {
		match stmt {
			Statement::VariableDeclaration(decl) => {
				for declarator in &decl.declarations {
					if let BindingPattern::BindingIdentifier(ident) = &declarator.id
						&& let Some(init) = &declarator.init
					{
						top_level_inits.insert(ident.name.as_str(), init);
					}
				}
			}
			Statement::ExportDefaultDeclaration(export) => {
				default_expr = export.declaration.as_expression();
				if default_expr.is_none() {
					return match &export.declaration {
						ExportDefaultDeclarationKind::FunctionDeclaration(_)
						| ExportDefaultDeclarationKind::ClassDeclaration(_)
						| ExportDefaultDeclarationKind::TSInterfaceDeclaration(_) => true,
						_ => true,
					};
				}
			}
			_ => {}
		}
	}

	let Some(expr) = default_expr else {
		return true;
	};
	let mut depth = 0usize;
	expr_has_client_loader(expr, target_pattern, &top_level_inits, &mut depth)
}

fn unwrap_ts_and_parens<'a>(mut expr: &'a Expression<'a>) -> &'a Expression<'a> {
	loop {
		match expr {
			Expression::ParenthesizedExpression(inner) => expr = &inner.expression,
			Expression::TSAsExpression(inner) => expr = &inner.expression,
			Expression::TSSatisfiesExpression(inner) => expr = &inner.expression,
			Expression::TSNonNullExpression(inner) => expr = &inner.expression,
			Expression::TSTypeAssertion(inner) => expr = &inner.expression,
			_ => return expr,
		}
	}
}

fn resolve_expr<'a>(
	expr: &'a Expression<'a>,
	bindings: &BTreeMap<&'a str, &'a Expression<'a>>,
	depth: &mut usize,
) -> &'a Expression<'a> {
	let unwrapped = unwrap_ts_and_parens(expr);
	if *depth >= 8 {
		return unwrapped;
	}
	if let Expression::Identifier(ident) = unwrapped
		&& let Some(bound) = bindings.get(ident.name.as_str())
	{
		*depth += 1;
		return resolve_expr(bound, bindings, depth);
	}
	unwrapped
}

fn expr_has_client_loader<'a>(
	expr: &'a Expression<'a>,
	target_pattern: &str,
	bindings: &BTreeMap<&'a str, &'a Expression<'a>>,
	depth: &mut usize,
) -> bool {
	let resolved = resolve_expr(expr, bindings, depth);
	match resolved {
		Expression::ArrayExpression(array) => {
			let mut matched_pattern = false;
			for elem in &array.elements {
				let Some(item_expr) = array_element_expr(elem) else {
					// Spread or hole in exported view array: stay conservative.
					return true;
				};
				match extract_view_entry(item_expr, bindings, depth) {
					ViewEntryAnalysis::Static {
						pattern,
						has_client_loader,
					} => {
						if pattern == target_pattern {
							if has_client_loader {
								return true;
							}
							matched_pattern = true;
						}
					}
					ViewEntryAnalysis::Unknown => return true,
				}
			}
			!matched_pattern
		}
		_ => match extract_view_entry(resolved, bindings, depth) {
			ViewEntryAnalysis::Static {
				has_client_loader, ..
			} => has_client_loader,
			ViewEntryAnalysis::Unknown => true,
		},
	}
}

fn array_element_expr<'a>(elem: &'a ArrayExpressionElement<'a>) -> Option<&'a Expression<'a>> {
	match elem {
		ArrayExpressionElement::SpreadElement(_) | ArrayExpressionElement::Elision(_) => None,
		_ => elem.as_expression(),
	}
}

enum ViewEntryAnalysis<'a> {
	Static {
		pattern: &'a str,
		has_client_loader: bool,
	},
	Unknown,
}

fn extract_view_entry<'a>(
	expr: &'a Expression<'a>,
	bindings: &BTreeMap<&'a str, &'a Expression<'a>>,
	depth: &mut usize,
) -> ViewEntryAnalysis<'a> {
	let resolved = resolve_expr(expr, bindings, depth);
	match resolved {
		Expression::CallExpression(call) => {
			if !is_create_view_callee(&call.callee) {
				return ViewEntryAnalysis::Unknown;
			}
			// Supports `createView(pattern, options)` and `createView({ pattern, ... })`.
			match call.arguments.as_slice() {
				[Argument::StringLiteral(pat), options_arg] => {
					let Some(pattern) = pat.value.as_str() else {
						return ViewEntryAnalysis::Unknown;
					};
					let Some(options_expr) = options_arg.as_expression() else {
						return ViewEntryAnalysis::Unknown;
					};
					let Some(has_client_loader) =
						object_has_client_loader(options_expr, bindings, depth)
					else {
						return ViewEntryAnalysis::Unknown;
					};
					ViewEntryAnalysis::Static {
						pattern,
						has_client_loader,
					}
				}
				[options_arg] => {
					let Some(options_expr) = options_arg.as_expression() else {
						return ViewEntryAnalysis::Unknown;
					};
					analyze_view_object(options_expr, bindings, depth)
				}
				_ => ViewEntryAnalysis::Unknown,
			}
		}
		Expression::ObjectExpression(_) => analyze_view_object(resolved, bindings, depth),
		_ => ViewEntryAnalysis::Unknown,
	}
}

fn is_create_view_callee(callee: &Expression<'_>) -> bool {
	match unwrap_ts_and_parens(callee) {
		Expression::Identifier(ident) => {
			matches!(ident.name.as_str(), "createView" | "defineView" | "view")
		}
		Expression::StaticMemberExpression(member) => matches!(
			member.property.name.as_str(),
			"createView" | "defineView" | "view"
		),
		_ => false,
	}
}

fn analyze_view_object<'a>(
	expr: &'a Expression<'a>,
	bindings: &BTreeMap<&'a str, &'a Expression<'a>>,
	depth: &mut usize,
) -> ViewEntryAnalysis<'a> {
	let resolved = resolve_expr(expr, bindings, depth);
	let Expression::ObjectExpression(obj) = resolved else {
		return ViewEntryAnalysis::Unknown;
	};
	let mut pattern: Option<&'a str> = None;
	let mut has_client_loader = false;
	for prop in &obj.properties {
		match prop {
			ObjectPropertyKind::SpreadProperty(_) => return ViewEntryAnalysis::Unknown,
			ObjectPropertyKind::ObjectProperty(prop) => {
				let Some(name) = static_property_name(&prop.key, prop.computed) else {
					return ViewEntryAnalysis::Unknown;
				};
				if name == "pattern" {
					if let Expression::StringLiteral(lit) = unwrap_ts_and_parens(&prop.value)
						&& let Some(pat_str) = lit.value.as_str()
					{
						pattern = Some(pat_str);
					} else {
						return ViewEntryAnalysis::Unknown;
					}
				} else if name == "clientLoader" && !is_literal_undefined(&prop.value) {
					has_client_loader = true;
				}
			}
		}
	}
	match pattern {
		Some(pattern) => ViewEntryAnalysis::Static {
			pattern,
			has_client_loader,
		},
		None => ViewEntryAnalysis::Unknown,
	}
}

fn object_has_client_loader<'a>(
	expr: &'a Expression<'a>,
	bindings: &BTreeMap<&'a str, &'a Expression<'a>>,
	depth: &mut usize,
) -> Option<bool> {
	let resolved = resolve_expr(expr, bindings, depth);
	let Expression::ObjectExpression(obj) = resolved else {
		return None;
	};
	for prop in &obj.properties {
		match prop {
			ObjectPropertyKind::SpreadProperty(_) => return None,
			ObjectPropertyKind::ObjectProperty(prop) => {
				let name = static_property_name(&prop.key, prop.computed)?;
				if name == "clientLoader" && !is_literal_undefined(&prop.value) {
					return Some(true);
				}
			}
		}
	}
	Some(false)
}

fn static_property_name<'a>(key: &'a PropertyKey<'a>, computed: bool) -> Option<&'a str> {
	if computed {
		return match key {
			PropertyKey::StringLiteral(lit) => lit.value.as_str(),
			_ => None,
		};
	}
	match key {
		PropertyKey::StaticIdentifier(ident) => Some(ident.name.as_str()),
		PropertyKey::StringLiteral(lit) => lit.value.as_str(),
		_ => None,
	}
}

fn is_literal_undefined(expr: &Expression<'_>) -> bool {
	matches!(
		unwrap_ts_and_parens(expr),
		Expression::Identifier(ident) if ident.name.as_str() == "undefined"
	)
}

fn format_rolldown_diagnostics<E: std::fmt::Debug>(errs: &E) -> String {
	format!("{errs:?}")
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn detects_absence_and_presence_of_client_loader() {
		let path = Path::new("view.tsx");
		let no_loader = r#"
			import { createView } from "@vorma/client/react";
			export default createView("/about", {
				Component: () => <div>About</div>,
			});
		"#;
		assert!(!detect_has_client_loader(path, no_loader, "/about"));

		let with_loader = r#"
			import { createView } from "@vorma/client/react";
			export default createView("/items/:id", {
				clientLoader: async () => ({ loaded: true }),
				Component: () => <div />,
			});
		"#;
		assert!(detect_has_client_loader(path, with_loader, "/items/:id"));

		let array_views = r#"
			import { createView } from "@vorma/client/react";
			const root = createView("/", { Component: () => <div /> });
			const detail = createView("/items/:id", {
				clientLoader: () => 42,
				Component: () => <div />,
			});
			export default [root, detail];
		"#;
		assert!(!detect_has_client_loader(path, array_views, "/"));
		assert!(detect_has_client_loader(path, array_views, "/items/:id"));

		let spread_unknown = r#"
			import { createView } from "@vorma/client/react";
			export default createView("/spread", { ...sharedOptions });
		"#;
		assert!(detect_has_client_loader(path, spread_unknown, "/spread"));
	}
}
