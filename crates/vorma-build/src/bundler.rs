//! Rolldown browser bundling, `@public/*` ESM asset resolution, OXC static
//! `clientLoader` detection, and per-route chunk projection.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::anyhow;
use oxc_ast::ast::{
	Expression, ImportDeclarationSpecifier, ObjectPropertyKind, PropertyKey, Statement,
};
use primitives_rs::fs::WriteMode;
use rolldown::{
	Bundler, BundlerOptions, BundlerTransformOptions, ChunkFilenamesOutputOption,
	InlineConstConfig, InlineConstMode, InlineConstOption, InputItem, IsExternal,
	OptimizationOption, OutputFormat, Platform, RawMinifyOptions, SourceMapType,
};
use rolldown_common::{
	AssetFilenamesOutputOption, Either, JsxOptions, ModuleType, Output, OutputChunk,
	RawCompressOptions, RawMangleOptions, RawMinifyOptionsDetailed, ResolveOptions,
	side_effects::HookSideEffects,
};
use rolldown_plugin::{
	HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs, HookResolveIdOutput,
	HookResolveIdReturn, HookUsage, Plugin, PluginContext, SharedLoadPluginContext,
};

use crate::config::{BuildMode, ClientConfig, JsxMode, SourcemapMode};
use crate::contract::{
	CLIENT_ENTRY_CHUNK_NAME, ClientModuleMetadata, EFFECT_UI_ADAPTER_MODULE_SPECIFIER,
	NOT_FOUND_VIEW_CHUNK_NAME, PUBLIC_ASSET_SPECIFIER_PREFIX, PUBLIC_ASSETS_PLUGIN_NAME,
	REACT_ADAPTER_MODULE_SPECIFIER, RESOLVE_CONDITION_DEVELOPMENT, RESOLVE_CONDITION_PRODUCTION,
	VIEW_CLIENT_LOADER_PROP_NAME, VIEW_FACTORY_EXPORT_NAME, VIEW_LOADERS_PLUGIN_NAME,
	VIEW_PATTERN_PROP_NAME, VIRTUAL_PUBLIC_PREFIX,
};
use crate::css::{CssBuildTracker, VormaCssPlugin, css_module_path, static_chunk_imports};
use crate::error::BuildError;
use crate::metadata::PublishedOutputFile;
use crate::public_assets::{StaticPublicAssetProjection, to_published_file_url};
use crate::publication::write_file_atomically;

/// Rolldown plugin resolving `@public/<key>` ESM imports to side-effect-free
/// modules.
///
/// Multi-pass `inline_const` inlines `@public/<key>` string literals directly
/// into importing chunks with zero extra shared URL chunks, which also prevents
/// denied `@public/*` URLs from leaking through barrel-re-exported shared chunks.
#[derive(Debug)]
struct VormaPublicAssetPlugin {
	public_assets: Arc<StaticPublicAssetProjection>,
}

impl Plugin for VormaPublicAssetPlugin {
	fn name(&self) -> Cow<'static, str> {
		Cow::Borrowed(PUBLIC_ASSETS_PLUGIN_NAME)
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
		Ok(None)
	}

	async fn load(&self, _ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
		if let Some(key) = args.id.strip_prefix(VIRTUAL_PUBLIC_PREFIX) {
			let url =
				self.public_assets.urls_by_key.get(key).ok_or_else(|| {
					anyhow!("missing static public asset key during load: {key:?}")
				})?;
			let code = format!("export default {};\n", serde_json::to_string(url)?);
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

/// Reads each view's parsed module once, after application plugins have transformed it.
#[derive(Debug, Default)]
struct VormaViewLoaderPlugin {
	views_without_loaders: Arc<Mutex<BTreeMap<String, BTreeSet<String>>>>,
}

impl Plugin for VormaViewLoaderPlugin {
	fn name(&self) -> Cow<'static, str> {
		Cow::Borrowed(VIEW_LOADERS_PLUGIN_NAME)
	}
	fn register_hook_usage(&self) -> HookUsage {
		HookUsage::TransformAst
	}
	async fn transform_ast(
		&self,
		_ctx: &PluginContext,
		args: rolldown_plugin::HookTransformAstArgs<'_>,
	) -> rolldown_plugin::HookTransformAstReturn {
		if args.is_user_defined_entry {
			let absent = views_without_client_loaders(args.ast.program());
			if !absent.is_empty() {
				self.views_without_loaders
					.lock()
					.expect("view loader lock is not poisoned")
					.insert(args.id.to_owned(), absent);
			}
		}
		Ok(args.ast)
	}
	fn transform_ast_meta(&self) -> Option<rolldown_plugin::PluginHookMeta> {
		Some(rolldown_plugin::PluginHookMeta {
			order: Some(rolldown_plugin::PluginOrder::Post),
		})
	}
}

/// Complete output of one Rolldown + LightningCSS client bundle pass.
#[derive(Clone, Debug)]
pub(crate) struct ClientBundleOutput {
	pub(crate) client_entry: ClientModuleMetadata,
	pub(crate) client_views: BTreeMap<String, ClientModuleMetadata>,
	pub(crate) not_found_view: Option<ClientModuleMetadata>,
	pub(crate) emitted_files: Vec<PublishedOutputFile>,
	pub(crate) watched_files: BTreeSet<PathBuf>,
}

/// Bundles `entry_file` and every unique view file in `view_files_by_pattern`
/// (plus any dedicated `not_found_view_file`) into `out_public_dir` with
/// Rolldown and LightningCSS.
pub(crate) async fn bundle_client(
	input: BundleClientInput<'_>,
) -> Result<ClientBundleOutput, BuildError> {
	let minify = input.mode == BuildMode::Prod;
	let css_tracker = Arc::new(Mutex::new(CssBuildTracker::default()));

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
	let not_found_entry_name = match input.not_found_view_file {
		Some(file_path) => {
			let canonical = std::fs::canonicalize(file_path).map_err(|err| {
				BuildError::InvalidConfig(format!(
					"not-found client view file does not exist at {}: {err}",
					file_path.display()
				))
			})?;
			let entry_name = unique_view_files
				.entry(canonical)
				.or_insert_with(|| NOT_FOUND_VIEW_CHUNK_NAME.to_owned())
				.clone();
			Some(entry_name)
		}
		None => None,
	};

	let entry_canonical = std::fs::canonicalize(input.entry_file)
		.map_err(|err| BuildError::io(input.entry_file, err))?;

	let mut inputs = Vec::with_capacity(1 + unique_view_files.len());
	inputs.push(InputItem {
		name: Some(CLIENT_ENTRY_CHUNK_NAME.to_owned()),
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

	let resolve_condition = match input.mode {
		BuildMode::Prod => RESOLVE_CONDITION_PRODUCTION,
		BuildMode::Dev => RESOLVE_CONDITION_DEVELOPMENT,
	};

	let minify_options = if minify {
		// Match `oxc_minifier`'s release-mode pass ceiling explicitly (`11` passes
		// after iteration `0`) so debug-profile build binaries do not panic on
		// `oxc_minifier`'s `iteration > 10` debug assertion when `max_iterations`
		// is `None`.
		RawMinifyOptions::Object(RawMinifyOptionsDetailed {
			mangle: Some(RawMangleOptions::default()),
			mangle_properties: None,
			compress: Some(RawCompressOptions {
				max_iterations: Some(11),
				..RawCompressOptions::default()
			}),
			remove_whitespace: true,
			ascii_only: false,
		})
	} else {
		RawMinifyOptions::Bool(false)
	};

	let options = BundlerOptions {
		input: Some(inputs),
		cwd: Some(input.root_dir.to_path_buf()),
		dir: Some(input.out_public_dir.to_string_lossy().into_owned()),
		platform: Some(Platform::Browser),
		format: Some(OutputFormat::Esm),
		resolve: Some(ResolveOptions {
			condition_names: Some(vec![resolve_condition.to_owned()]),
			..Default::default()
		}),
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
		minify: Some(minify_options),
		optimization: Some(OptimizationOption {
			// Inlining `@public/*` constants across re-exports prevents denied
			// public asset URLs from leaking through barrel-re-exported shared chunks.
			inline_const: Some(InlineConstOption::Config(InlineConstConfig {
				mode: Some(InlineConstMode::All),
				pass: 3,
			})),
			..Default::default()
		}),
		transform: Some(transform),
		..Default::default()
	};

	let mut plugins = Vec::with_capacity(3 + input.client.extra_rolldown_plugins.len());
	plugins.push(VormaPublicAssetPlugin::new_shared(VormaPublicAssetPlugin {
		public_assets: Arc::clone(input.public_assets),
	}));
	plugins.push(VormaCssPlugin::new_shared(VormaCssPlugin {
		public_assets: Arc::clone(input.public_assets),
		serve_url_path_prefix: input.serve_url_path_prefix.to_owned(),
		minify,
		tracker: Arc::clone(&css_tracker),
	}));
	plugins.extend(input.client.extra_rolldown_plugins.iter().cloned());
	let views_without_loaders = Arc::default();
	plugins.push(VormaViewLoaderPlugin::new_shared(VormaViewLoaderPlugin {
		views_without_loaders: Arc::clone(&views_without_loaders),
	}));

	let mut bundler = Bundler::with_plugins(options, plugins)
		.map_err(|errs| BuildError::Bundle(format!("{errs:?}")))?;
	let bundle_output = bundler
		.write()
		.await
		.map_err(|errs| BuildError::Bundle(format!("{errs:?}")))?;

	let mut chunks: Vec<Arc<OutputChunk>> = Vec::new();
	let mut emitted_files: Vec<PublishedOutputFile> = Vec::new();
	let is_hidden_sourcemap = input.client.sourcemap == SourcemapMode::Hidden;
	let mut hidden_sourcemaps: BTreeSet<String> = BTreeSet::new();
	if is_hidden_sourcemap {
		for asset in &bundle_output.assets {
			if let Output::Chunk(chunk) = asset
				&& let Some(map_filename) = &chunk.sourcemap_filename
			{
				hidden_sourcemaps.insert(map_filename.clone());
			}
		}
	}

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
					if is_hidden_sourcemap {
						move_hidden_sourcemap(
							input.out_public_dir,
							input.out_sourcemaps_dir,
							map_filename,
						)?;
					} else {
						let map_path = input.out_public_dir.join(map_filename);
						let bytes = std::fs::read(&map_path)
							.map_err(|err| BuildError::io(&map_path, err))?;
						emitted_files.push(PublishedOutputFile {
							file_name: map_filename.clone(),
							url: to_published_file_url(input.serve_url_path_prefix, map_filename),
							hash_hex: blake3::hash(&bytes).to_hex().to_string(),
						});
					}
				}
				chunks.push(chunk);
			}
			Output::Asset(file) => {
				let file_name = file.filename.to_string();
				if hidden_sourcemaps.contains(&file_name) {
					continue;
				}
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
	let css_files: BTreeMap<_, _> = chunks
		.iter()
		.flat_map(|chunk| chunk.modules.keys.iter())
		.filter_map(|id| css_module_path(id.as_str()).and_then(|path| tracker.compiled.get(path)))
		.map(|artifact| (&artifact.file_name, artifact))
		.collect();
	for (file_name, artifact) in css_files {
		write_file_atomically(
			&input.out_public_dir.join(file_name),
			artifact.code.as_bytes(),
			WriteMode::IfChanged,
			BuildError::Publication,
		)?;
		emitted_files.push(PublishedOutputFile {
			file_name: file_name.clone(),
			url: artifact.url.clone(),
			hash_hex: artifact.hash_hex.clone(),
		});
	}
	let watched_files = tracker.watched_files.clone();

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
			input.serve_url_path_prefix,
		);
		entry_modules_by_name.insert(chunk.name.to_string(), module_meta);
	}

	let client_entry = entry_modules_by_name
		.remove(CLIENT_ENTRY_CHUNK_NAME)
		.ok_or_else(|| BuildError::Bundle("Rolldown did not emit client entry chunk".to_owned()))?;

	let views_without_loaders = views_without_loaders
		.lock()
		.expect("view loader lock is not poisoned");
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
		module_meta.has_client_loader = !views_without_loaders
			.get(source_path.to_string_lossy().as_ref())
			.is_some_and(|patterns| patterns.contains(pattern));
		client_views.insert(pattern.clone(), module_meta);
	}

	let not_found_view = match not_found_entry_name {
		Some(entry_name) => {
			let mut module_meta = entry_modules_by_name
				.get(&entry_name)
				.ok_or_else(|| {
					BuildError::Bundle(format!(
						"Rolldown did not emit entry chunk {entry_name:?} for not-found view"
					))
				})?
				.clone();
			module_meta.has_client_loader = false;
			Some(module_meta)
		}
		None => None,
	};

	Ok(ClientBundleOutput {
		client_entry,
		client_views,
		not_found_view,
		emitted_files,
		watched_files,
	})
}

/// Parameters for [`bundle_client`].
pub(crate) struct BundleClientInput<'a> {
	pub(crate) root_dir: &'a Path,
	pub(crate) out_public_dir: &'a Path,
	pub(crate) out_sourcemaps_dir: &'a Path,
	pub(crate) serve_url_path_prefix: &'a str,
	pub(crate) entry_file: &'a Path,
	pub(crate) view_files_by_pattern: &'a BTreeMap<String, PathBuf>,
	pub(crate) not_found_view_file: Option<&'a Path>,
	pub(crate) client: &'a ClientConfig,
	pub(crate) public_assets: &'a Arc<StaticPublicAssetProjection>,
	pub(crate) mode: BuildMode,
}

fn move_hidden_sourcemap(
	out_public_dir: &Path,
	out_sourcemaps_dir: &Path,
	map_filename: &str,
) -> Result<(), BuildError> {
	let source = out_public_dir.join(map_filename);
	let destination = out_sourcemaps_dir.join(map_filename);
	if let Some(parent) = destination.parent() {
		std::fs::create_dir_all(parent).map_err(|err| BuildError::io(parent, err))?;
	}
	if std::fs::rename(&source, &destination).is_err() {
		let bytes = std::fs::read(&source).map_err(|err| BuildError::io(&source, err))?;
		std::fs::write(&destination, &bytes).map_err(|err| BuildError::io(&destination, err))?;
		std::fs::remove_file(&source).map_err(|err| BuildError::io(&source, err))?;
	}
	Ok(())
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
	serve_url_path_prefix: &str,
) -> ClientModuleMetadata {
	let entry_filename = entry_chunk.filename.as_str();
	let visited_order = static_chunk_imports(entry_filename, |file| {
		chunks_by_filename
			.get(file)
			.into_iter()
			.flat_map(|chunk| chunk.imports.iter().map(|id| id.as_str()))
	});
	let import_url = to_published_file_url(serve_url_path_prefix, entry_filename);
	let mut dep_urls = Vec::new();
	let mut included_modules = BTreeSet::new();

	for filename in visited_order {
		let Some(chunk) = chunks_by_filename.get(filename) else {
			continue;
		};
		if filename != entry_filename {
			dep_urls.push(to_published_file_url(serve_url_path_prefix, filename));
		}
		if let Some((url, importers)) = &tracker.lazy_runtime
			&& importers.contains(&chunk.preliminary_filename)
			&& !dep_urls.contains(url)
		{
			dep_urls.push(url.clone());
		}
		included_modules.extend(chunk.modules.keys.iter().map(|id| id.as_str()));
	}

	let stylesheets = tracker.entry_stylesheets(
		entry_chunk.facade_module_id.as_ref().map(|id| id.as_str()),
		&included_modules,
	);
	let css_bundle_urls = stylesheets.iter().map(|css| css.url.clone()).collect();

	ClientModuleMetadata {
		import_url,
		dep_urls,
		css_bundle_urls,
		has_client_loader: false,
	}
}

/// Only literal definitions establish that a view has no client loader. Application code
/// can attach a loader to a named object before exporting it.
fn views_without_client_loaders(program: &oxc_ast::ast::Program<'_>) -> BTreeSet<String> {
	let mut view_factories = BTreeSet::new();
	let mut default_expr: Option<&Expression<'_>> = None;

	for stmt in &program.body {
		match stmt {
			Statement::ImportDeclaration(import)
				if matches!(
					import.source.value.as_str(),
					Some(REACT_ADAPTER_MODULE_SPECIFIER | EFFECT_UI_ADAPTER_MODULE_SPECIFIER)
				) =>
			{
				for spec in import.specifiers.iter().flatten() {
					if let ImportDeclarationSpecifier::ImportSpecifier(named) = spec
						&& named.imported.name() == VIEW_FACTORY_EXPORT_NAME
					{
						view_factories.insert(named.local.name.as_str());
					}
				}
			}
			Statement::ExportDefaultDeclaration(export) => {
				default_expr = export.declaration.as_expression();
			}
			_ => {}
		}
	}

	let Some(expr) = default_expr else {
		return BTreeSet::new();
	};
	let mut known = BTreeMap::new();
	let mut add = |entry| match extract_view_entry(entry, &view_factories) {
		ViewEntryAnalysis::Static {
			pattern,
			has_client_loader,
		} => {
			*known.entry(pattern.to_owned()).or_insert(false) |= has_client_loader;
			true
		}
		ViewEntryAnalysis::Unknown => false,
	};
	let complete = match unwrap_ts_and_parens(expr) {
		Expression::ArrayExpression(array) => array
			.elements
			.iter()
			.all(|element| element.as_expression().is_some_and(&mut add)),
		other => add(other),
	};
	if !complete {
		return BTreeSet::new();
	}
	known
		.into_iter()
		.filter_map(|(pattern, present)| (!present).then_some(pattern))
		.collect()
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

enum ViewEntryAnalysis<'a> {
	Static {
		pattern: &'a str,
		has_client_loader: bool,
	},
	Unknown,
}

fn extract_view_entry<'a>(
	expr: &'a Expression<'a>,
	view_factories: &BTreeSet<&str>,
) -> ViewEntryAnalysis<'a> {
	let resolved = unwrap_ts_and_parens(expr);
	match resolved {
		Expression::CallExpression(call) => {
			let Expression::Identifier(callee) = unwrap_ts_and_parens(&call.callee) else {
				return ViewEntryAnalysis::Unknown;
			};
			if !view_factories.contains(callee.name.as_str()) {
				return ViewEntryAnalysis::Unknown;
			}
			let [options] = call.arguments.as_slice() else {
				return ViewEntryAnalysis::Unknown;
			};
			let Some(options) = options.as_expression() else {
				return ViewEntryAnalysis::Unknown;
			};
			analyze_view_object(options)
		}
		Expression::ObjectExpression(_) => analyze_view_object(resolved),
		_ => ViewEntryAnalysis::Unknown,
	}
}

fn analyze_view_object<'a>(expr: &'a Expression<'a>) -> ViewEntryAnalysis<'a> {
	let resolved = unwrap_ts_and_parens(expr);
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
				if name == VIEW_PATTERN_PROP_NAME {
					if let Expression::StringLiteral(lit) = unwrap_ts_and_parens(&prop.value)
						&& let Some(pat_str) = lit.value.as_str()
					{
						pattern = Some(pat_str);
					} else {
						return ViewEntryAnalysis::Unknown;
					}
				} else if name == "__proto__" {
					return ViewEntryAnalysis::Unknown;
				} else if name == VIEW_CLIENT_LOADER_PROP_NAME {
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
