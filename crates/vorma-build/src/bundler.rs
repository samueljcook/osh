//! Rolldown browser bundling, `@public/*` ESM asset resolution, OXC static
//! `clientLoader` detection, and per-route chunk projection.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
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
	AssetFilenamesOutputOption, CodeSplittingMode, Either, JsxOptions, ManualCodeSplittingOptions,
	MatchGroup, MatchGroupName, ModuleType, Output, OutputChunk, RawCompressOptions,
	RawMangleOptions, RawMinifyOptionsDetailed, ResolveOptions, RollupRenderedChunk,
	side_effects::HookSideEffects,
};
use rolldown_plugin::{
	HookAugmentChunkHashReturn, HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs,
	HookResolveIdOutput, HookResolveIdReturn, HookTransformArgs, HookTransformReturn, HookUsage,
	Plugin, PluginContext, PluginHookMeta, PluginOrder, SharedLoadPluginContext,
	SharedTransformPluginContext,
};
use vorma_contract::search::SearchShape;

use crate::config::{ClientConfig, JsxMode, ProdSourcemapMode};
use crate::contract::{
	CLIENT_ENTRY_CHUNK_NAME, ClientModuleMetadata, CompiledPatternMetadata, ImmediatePackMetadata,
	ImmediatePackRouteMetadata, NOT_FOUND_VIEW_CHUNK_NAME, PACK_CHUNK_NAME_PREFIX,
	PACK_PLUGIN_NAME, PACK_VIEWS_EXPORT_NAME, PUBLIC_ASSET_SPECIFIER_PREFIX,
	PUBLIC_ASSETS_PLUGIN_NAME, PUBLIC_SCOPE_CHUNK_NAME, RESOLVE_CONDITION_DEVELOPMENT,
	RESOLVE_CONDITION_PRODUCTION, RuntimeMode, SCOPE_CHUNK_NAME_PREFIX, SOURCEMAP_HASH_PLUGIN_NAME,
	VIEW_CLIENT_LOADER_PROP_NAME, VIEW_FACTORY_EXPORT_NAME, VIEW_LOADERS_PLUGIN_NAME,
	VIEW_PATTERN_PROP_NAME, VIRTUAL_CSS_MOD_PREFIX, VIRTUAL_CSS_PREFIX, VIRTUAL_PACK_PREFIX,
	VIRTUAL_PUBLIC_PREFIX,
};
use crate::css::{CssBuildTracker, VormaCssPlugin, css_module_path, static_chunk_imports};
use crate::declaration_contract::DeclarationContractFile;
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
	fn transform_ast_meta(&self) -> Option<PluginHookMeta> {
		Some(PluginHookMeta {
			order: Some(PluginOrder::Post),
		})
	}
}

/// Folds each module's pre-transform source digest into its emitted chunk hash
/// when client-visible sourcemaps (`File` or `Inline`) are enabled.
///
/// Rolldown computes chunk `[hash]` values before appending `//# sourceMappingURL=`,
/// so edits that change only TypeScript types, comments, or line numbers would
/// otherwise change the emitted chunk bytes (via an updated sourcemap URL or
/// inline map) without changing the immutable chunk filename.
#[derive(Debug, Default)]
struct VormaSourcemapHashPlugin {
	source_hashes: Arc<Mutex<BTreeMap<String, [u8; 32]>>>,
}

impl Plugin for VormaSourcemapHashPlugin {
	fn name(&self) -> Cow<'static, str> {
		Cow::Borrowed(SOURCEMAP_HASH_PLUGIN_NAME)
	}

	fn register_hook_usage(&self) -> HookUsage {
		HookUsage::Transform | HookUsage::AugmentChunkHash
	}

	fn transform_meta(&self) -> Option<PluginHookMeta> {
		Some(PluginHookMeta {
			order: Some(PluginOrder::Pre),
		})
	}

	async fn transform(
		&self,
		_ctx: SharedTransformPluginContext,
		args: &HookTransformArgs<'_>,
	) -> HookTransformReturn {
		let hash = *blake3::hash(args.code.as_bytes()).as_bytes();
		self.source_hashes
			.lock()
			.expect("sourcemap source hash lock is not poisoned")
			.insert(args.id.to_owned(), hash);
		Ok(None)
	}

	async fn augment_chunk_hash(
		&self,
		_ctx: &PluginContext,
		chunk: Arc<RollupRenderedChunk>,
	) -> HookAugmentChunkHashReturn {
		let hashes = self
			.source_hashes
			.lock()
			.expect("sourcemap source hash lock is not poisoned");
		let mut module_ids: Vec<&str> = chunk.modules.keys.iter().map(|id| id.as_str()).collect();
		module_ids.sort_unstable();
		let mut hasher = blake3::Hasher::new();
		for id in module_ids {
			if let Some(digest) = hashes.get(id) {
				hasher.update(&(id.len() as u64).to_le_bytes());
				hasher.update(id.as_bytes());
				hasher.update(digest);
			}
		}
		Ok(Some(hasher.finalize().to_hex().to_string()))
	}
}

/// Rolldown plugin resolving synthesized `\0vorma-pack:<id>` virtual entry modules
/// for declared immediate transition packs.
#[derive(Debug)]
struct VormaImmediatePackPlugin {
	modules_by_id: BTreeMap<String, String>,
}

impl Plugin for VormaImmediatePackPlugin {
	fn name(&self) -> Cow<'static, str> {
		Cow::Borrowed(PACK_PLUGIN_NAME)
	}

	fn register_hook_usage(&self) -> HookUsage {
		HookUsage::ResolveId | HookUsage::Load
	}

	async fn resolve_id(
		&self,
		_ctx: &PluginContext,
		args: &HookResolveIdArgs<'_>,
	) -> HookResolveIdReturn {
		if self.modules_by_id.contains_key(args.specifier) {
			return Ok(Some(HookResolveIdOutput {
				id: args.specifier.into(),
				side_effects: Some(HookSideEffects::False),
				..Default::default()
			}));
		}
		Ok(None)
	}

	async fn load(&self, _ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
		if let Some(code) = self.modules_by_id.get(args.id) {
			return Ok(Some(HookLoadOutput {
				code: code.clone().into(),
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
	pub(crate) not_found_view: Option<ClientModuleMetadata>,
	pub(crate) immediate_packs: BTreeMap<String, ImmediatePackMetadata>,
	pub(crate) emitted_files: Vec<PublishedOutputFile>,
	pub(crate) watched_files: BTreeSet<PathBuf>,
}

struct ViewContractInfo {
	visibility_scopes: BTreeSet<String>,
	has_server_loader: bool,
	search_shape: Option<SearchShape>,
	client_only_search_shape: Option<SearchShape>,
}

struct PreparedImmediatePack {
	id: String,
	chunk_name: String,
	virtual_module_id: String,
	shell_pattern: String,
	visibility_scopes: BTreeSet<String>,
	route_patterns: Vec<String>,
}

/// Bundles `entry_file`, every unique view file in `view_files_by_pattern`,
/// any dedicated `not_found_view_file`, and every declared `immediate_pack`
/// into `out_public_dir` with Rolldown and LightningCSS, then verifies
/// visibility-scope disclosure invariants across all emitted chunks and CSS.
pub(crate) async fn bundle_client(
	input: BundleClientInput<'_>,
) -> Result<ClientBundleOutput, BuildError> {
	let minify = input.mode == RuntimeMode::Prod;
	let css_tracker = Arc::new(Mutex::new(CssBuildTracker::default()));

	let mut view_info_by_pattern: BTreeMap<String, ViewContractInfo> = BTreeMap::new();
	let mut ordered_view_patterns: Vec<String> = Vec::new();
	for view in &input.contract.contract.view_loaders {
		ordered_view_patterns.push(view.pattern.clone());
		view_info_by_pattern.insert(
			view.pattern.clone(),
			ViewContractInfo {
				visibility_scopes: view.visibility_scopes.iter().cloned().collect(),
				has_server_loader: view.has_server_loader,
				search_shape: view.search_shape.clone(),
				client_only_search_shape: view.client_only_search_shape.clone(),
			},
		);
	}
	for view in &input.contract.contract.client_views {
		ordered_view_patterns.push(view.pattern.clone());
		view_info_by_pattern.insert(
			view.pattern.clone(),
			ViewContractInfo {
				visibility_scopes: view.visibility_scopes.iter().cloned().collect(),
				has_server_loader: view.has_server_loader,
				search_shape: None,
				client_only_search_shape: view.client_only_search_shape.clone(),
			},
		);
	}
	let mut compiled_view_patterns = Vec::with_capacity(ordered_view_patterns.len());
	for pattern in &ordered_view_patterns {
		let compiled = vorma_contract::compile_view_pattern(pattern).map_err(|err| {
			BuildError::InvalidConfig(format!("invalid declared view pattern {pattern:?}: {err}"))
		})?;
		compiled_view_patterns.push(compiled);
	}
	let view_chains = vorma_contract::view_ancestor_chains(compiled_view_patterns.iter());
	let view_index_by_pattern: BTreeMap<&str, usize> = ordered_view_patterns
		.iter()
		.enumerate()
		.map(|(index, pattern)| (pattern.as_str(), index))
		.collect();

	// Deduplicate view files so multiple patterns pointing to one array-view file
	// produce one shared entry chunk without duplicate Rolldown inputs, while
	// forbidding routes with distinct visibility scopes from sharing one file.
	let mut unique_view_files: BTreeMap<PathBuf, String> = BTreeMap::new();
	let mut pattern_to_entry_name: BTreeMap<String, (String, PathBuf)> = BTreeMap::new();
	let mut pinned_entry_scopes: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
	let mut file_scope_owners: BTreeMap<PathBuf, (String, BTreeSet<String>)> = BTreeMap::new();

	for (pattern, file_path) in input.view_files_by_pattern {
		let canonical = std::fs::canonicalize(file_path).map_err(|err| {
			BuildError::InvalidConfig(format!(
				"client view file for pattern {pattern:?} does not exist at {}: {err}",
				file_path.display()
			))
		})?;
		let route_scopes = view_info_by_pattern
			.get(pattern)
			.map(|info| info.visibility_scopes.clone())
			.unwrap_or_default();
		if let Some((other_label, other_scopes)) = file_scope_owners.get(&canonical) {
			if other_scopes != &route_scopes {
				return Err(BuildError::Bundle(format!(
					"visibility-scope disclosure violation: client view file {} is shared by {other_label} (visibility scopes {:?}) and route {pattern:?} (visibility scopes {:?})",
					canonical.display(),
					other_scopes,
					route_scopes
				)));
			}
		} else {
			file_scope_owners.insert(
				canonical.clone(),
				(format!("route {pattern:?}"), route_scopes.clone()),
			);
			pinned_entry_scopes.insert(canonical.to_string_lossy().into_owned(), route_scopes);
		}
		let next_index = unique_view_files.len();
		let entry_name = unique_view_files
			.entry(canonical.clone())
			.or_insert_with(|| format!("view-{next_index}"))
			.clone();
		pattern_to_entry_name.insert(pattern.clone(), (entry_name, canonical));
	}

	let not_found_scopes: BTreeSet<String> = input
		.contract
		.contract
		.not_found_view
		.as_ref()
		.map(|view| view.visibility_scopes.iter().cloned().collect())
		.unwrap_or_default();
	let not_found_entry = match input.not_found_view_file {
		Some(file_path) => {
			let canonical = std::fs::canonicalize(file_path).map_err(|err| {
				BuildError::InvalidConfig(format!(
					"not-found client view file does not exist at {}: {err}",
					file_path.display()
				))
			})?;
			if let Some((other_label, other_scopes)) = file_scope_owners.get(&canonical) {
				if other_scopes != &not_found_scopes {
					return Err(BuildError::Bundle(format!(
						"visibility-scope disclosure violation: not-found client view file {} is shared with {other_label} (visibility scopes {:?} vs not-found visibility scopes {:?})",
						canonical.display(),
						other_scopes,
						not_found_scopes
					)));
				}
			} else {
				file_scope_owners.insert(
					canonical.clone(),
					("not_found_view".to_owned(), not_found_scopes.clone()),
				);
				pinned_entry_scopes.insert(
					canonical.to_string_lossy().into_owned(),
					not_found_scopes.clone(),
				);
			}
			let entry_name = unique_view_files
				.entry(canonical.clone())
				.or_insert_with(|| NOT_FOUND_VIEW_CHUNK_NAME.to_owned())
				.clone();
			Some((entry_name, canonical))
		}
		None => None,
	};

	let entry_canonical = std::fs::canonicalize(input.entry_file)
		.map_err(|err| BuildError::io(input.entry_file, err))?;
	let entry_module_id = entry_canonical.to_string_lossy().into_owned();
	if let Some((other_label, other_scopes)) = file_scope_owners.get(&entry_canonical)
		&& !other_scopes.is_empty()
	{
		return Err(BuildError::Bundle(format!(
			"visibility-scope disclosure violation: public client entry file {} is shared with {other_label} (visibility scopes {:?})",
			entry_canonical.display(),
			other_scopes
		)));
	}
	pinned_entry_scopes.insert(entry_module_id.clone(), BTreeSet::new());

	// Prepare synthesized virtual entry modules for declared immediate packs.
	let mut pack_modules_by_id: BTreeMap<String, String> = BTreeMap::new();
	let mut prepared_packs: Vec<PreparedImmediatePack> =
		Vec::with_capacity(input.contract.contract.immediate_packs.len());
	for pack in &input.contract.contract.immediate_packs {
		let pack_scopes: BTreeSet<String> = pack.visibility_scopes.iter().cloned().collect();
		let Some(&shell_idx) = view_index_by_pattern.get(pack.shell_pattern.as_str()) else {
			return Err(BuildError::InvalidConfig(format!(
				"immediate_pack {:?} references unknown shell_pattern {:?}",
				pack.id, pack.shell_pattern
			)));
		};

		// Identify pass-through layouts inside the pack so every leaf route in the
		// pack is guaranteed to have a bundled client view file.
		let mut ancestor_patterns_in_pack: BTreeSet<&str> = BTreeSet::new();
		for route_pattern in &pack.route_patterns {
			let Some(&route_idx) = view_index_by_pattern.get(route_pattern.as_str()) else {
				return Err(BuildError::InvalidConfig(format!(
					"immediate_pack {:?} references unknown route_pattern {:?}",
					pack.id, route_pattern
				)));
			};
			for &ancestor_idx in &view_chains[route_idx] {
				if ancestor_idx != route_idx {
					ancestor_patterns_in_pack.insert(ordered_view_patterns[ancestor_idx].as_str());
				}
			}
		}

		let mut patterns_to_bundle: Vec<String> = Vec::new();
		let mut seen_pack_patterns: BTreeSet<String> = BTreeSet::new();
		for route_pattern in &pack.route_patterns {
			let is_pass_through = ancestor_patterns_in_pack.contains(route_pattern.as_str());
			if !is_pass_through && !pattern_to_entry_name.contains_key(route_pattern) {
				return Err(BuildError::InvalidConfig(format!(
					"immediate_pack {:?} leaf route {:?} has no client view file",
					pack.id, route_pattern
				)));
			}
			let route_idx = view_index_by_pattern[route_pattern.as_str()];
			let shell_pos = view_chains[route_idx]
				.iter()
				.position(|&idx| idx == shell_idx)
				.ok_or_else(|| {
					BuildError::InvalidConfig(format!(
						"immediate_pack {:?} route {:?} is not inside shell_pattern {:?}'s route chain",
						pack.id, route_pattern, pack.shell_pattern
					))
				})?;
			for &chain_idx in &view_chains[route_idx][shell_pos + 1..] {
				let chain_pattern = &ordered_view_patterns[chain_idx];
				if pattern_to_entry_name.contains_key(chain_pattern)
					&& seen_pack_patterns.insert(chain_pattern.clone())
				{
					patterns_to_bundle.push(chain_pattern.clone());
				}
			}
			if route_pattern == &pack.shell_pattern
				&& pattern_to_entry_name.contains_key(route_pattern)
				&& seen_pack_patterns.insert(route_pattern.clone())
			{
				patterns_to_bundle.push(route_pattern.clone());
			}
		}
		if patterns_to_bundle.is_empty() {
			return Err(BuildError::InvalidConfig(format!(
				"immediate_pack {:?} has no client view files to bundle",
				pack.id
			)));
		}

		let pack_entries: Vec<(&str, &Path)> = patterns_to_bundle
			.iter()
			.map(|pat| {
				let (_, canonical_path) = &pattern_to_entry_name[pat];
				(pat.as_str(), canonical_path.as_path())
			})
			.collect();
		let virtual_module_id = format!("{VIRTUAL_PACK_PREFIX}{}", pack.id);
		let chunk_name = format!("{PACK_CHUNK_NAME_PREFIX}{}", pack.id);
		let module_code = render_immediate_pack_virtual_module(&pack_entries)?;
		pack_modules_by_id.insert(virtual_module_id.clone(), module_code);
		pinned_entry_scopes.insert(virtual_module_id.clone(), pack_scopes.clone());
		prepared_packs.push(PreparedImmediatePack {
			id: pack.id.clone(),
			chunk_name,
			virtual_module_id,
			shell_pattern: pack.shell_pattern.clone(),
			visibility_scopes: pack_scopes,
			route_patterns: pack.route_patterns.clone(),
		});
	}

	let mut inputs = Vec::with_capacity(1 + unique_view_files.len() + prepared_packs.len());
	inputs.push(InputItem {
		name: Some(CLIENT_ENTRY_CHUNK_NAME.to_owned()),
		import: entry_module_id.clone(),
	});
	for (file_path, entry_name) in &unique_view_files {
		inputs.push(InputItem {
			name: Some(entry_name.clone()),
			import: file_path.to_string_lossy().into_owned(),
		});
	}
	for pack in &prepared_packs {
		inputs.push(InputItem {
			name: Some(pack.chunk_name.clone()),
			import: pack.virtual_module_id.clone(),
		});
	}

	let transform = build_transform_options(input.client, input.mode);
	let mode_name = match input.mode {
		RuntimeMode::Prod => "\"production\"",
		RuntimeMode::Dev => "\"development\"",
	};
	let (dev_flag, prod_flag) = match input.mode {
		RuntimeMode::Prod => ("false", "true"),
		RuntimeMode::Dev => ("true", "false"),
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
	let sourcemap = match input.mode {
		RuntimeMode::Dev => Some(SourceMapType::File),
		RuntimeMode::Prod => match input.client.prod_sourcemap {
			ProdSourcemapMode::None => None,
			ProdSourcemapMode::File => Some(SourceMapType::File),
			ProdSourcemapMode::Inline => Some(SourceMapType::Inline),
			ProdSourcemapMode::Hidden => Some(SourceMapType::Hidden),
		},
	};

	let resolve_condition = match input.mode {
		RuntimeMode::Prod => RESOLVE_CONDITION_PRODUCTION,
		RuntimeMode::Dev => RESOLVE_CONDITION_DEVELOPMENT,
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

	let has_scoped_entries = pinned_entry_scopes
		.values()
		.any(|scopes| !scopes.is_empty());
	let code_splitting = has_scoped_entries.then(|| {
		let tracker_for_split = Arc::clone(&css_tracker);
		let pinned_for_split = Arc::new(pinned_entry_scopes.clone());
		CodeSplittingMode::Advanced(ManualCodeSplittingOptions {
			groups: Some(vec![MatchGroup {
				name: MatchGroupName::Dynamic(Arc::new(move |module_ids, _ctx| {
					let tracker_for_split = Arc::clone(&tracker_for_split);
					let pinned_for_split = Arc::clone(&pinned_for_split);
					Box::pin(async move {
						let tracker = tracker_for_split
							.lock()
							.expect("CSS tracker lock is not poisoned");
						let (module_owners, _) = compute_module_owning_scopes(
							&pinned_for_split,
							&tracker.imports,
							&tracker.dynamic_imports,
						);
						let names = module_ids
							.into_iter()
							.map(|id| {
								if pinned_for_split.contains_key(&id)
									|| id.starts_with(VIRTUAL_CSS_PREFIX)
									|| id.starts_with(VIRTUAL_CSS_MOD_PREFIX)
									|| id.starts_with(VIRTUAL_PUBLIC_PREFIX)
									|| id.starts_with(VIRTUAL_PACK_PREFIX)
								{
									return None;
								}
								module_owners.get(&id).map(scope_chunk_group_name)
							})
							.collect();
						Ok(names)
					})
				})),
				min_share_count: Some(2),
				entries_aware: Some(true),
				entries_aware_merge_threshold: Some(0.0),
				..Default::default()
			}]),
			..Default::default()
		})
	});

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
			"[name]-[hash].js.map".to_owned(),
		)),
		sourcemap,
		define,
		external,
		minify: Some(minify_options),
		code_splitting,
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

	let mut plugins = Vec::with_capacity(5 + input.client.extra_rolldown_plugins.len());
	if !pack_modules_by_id.is_empty() {
		plugins.push(VormaImmediatePackPlugin::new_shared(
			VormaImmediatePackPlugin {
				modules_by_id: pack_modules_by_id,
			},
		));
	}
	plugins.push(VormaPublicAssetPlugin::new_shared(VormaPublicAssetPlugin {
		public_assets: Arc::clone(input.public_assets),
	}));
	plugins.push(VormaCssPlugin::new_shared(VormaCssPlugin {
		public_assets: Arc::clone(input.public_assets),
		serve_url_path_prefix: input.serve_url_path_prefix.to_owned(),
		minify,
		tracker: Arc::clone(&css_tracker),
	}));
	if matches!(sourcemap, Some(SourceMapType::File | SourceMapType::Inline)) {
		plugins.push(VormaSourcemapHashPlugin::new_shared(
			VormaSourcemapHashPlugin::default(),
		));
	}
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
	let is_hidden_sourcemap = matches!(sourcemap, Some(SourceMapType::Hidden));
	let mut hidden_sourcemaps: BTreeSet<String> = BTreeSet::new();
	let mut expected_public_sourcemaps: BTreeSet<String> = BTreeSet::new();
	for asset in &bundle_output.assets {
		if let Output::Chunk(chunk) = asset
			&& let Some(map_filename) = &chunk.sourcemap_filename
		{
			if is_hidden_sourcemap {
				hidden_sourcemaps.insert(map_filename.clone());
			} else {
				expected_public_sourcemaps.insert(map_filename.clone());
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
				if let Some(map_filename) = &chunk.sourcemap_filename
					&& is_hidden_sourcemap
				{
					move_hidden_sourcemap(
						input.out_public_dir,
						input.out_sourcemaps_dir,
						map_filename,
					)?;
				}
				chunks.push(chunk);
			}
			Output::Asset(file) => {
				let file_name = file.filename.to_string();
				if hidden_sourcemaps.contains(&file_name) {
					continue;
				}
				expected_public_sourcemaps.remove(&file_name);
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
	if let Some(missing_map) = expected_public_sourcemaps.into_iter().next() {
		return Err(BuildError::Bundle(format!(
			"Rolldown did not emit expected sourcemap asset {missing_map:?}"
		)));
	}

	let tracker = css_tracker
		.lock()
		.expect("CSS tracker lock is not poisoned");
	let watched_files = tracker.watched_files.clone();

	let chunks_by_filename: BTreeMap<String, Arc<OutputChunk>> = chunks
		.iter()
		.map(|chunk| (chunk.filename.to_string(), Arc::clone(chunk)))
		.collect();

	let mut entry_modules_by_name: BTreeMap<String, (String, ClientModuleMetadata)> =
		BTreeMap::new();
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
		entry_modules_by_name.insert(
			chunk.name.to_string(),
			(chunk.filename.to_string(), module_meta),
		);
	}

	let (client_entry_filename, client_entry) = entry_modules_by_name
		.remove(CLIENT_ENTRY_CHUNK_NAME)
		.ok_or_else(|| BuildError::Bundle("Rolldown did not emit client entry chunk".to_owned()))?;

	let views_without_loaders = views_without_loaders
		.lock()
		.expect("view loader lock is not poisoned");
	let mut client_views = BTreeMap::new();
	let mut disclosure_entries: Vec<DisclosureEntry> = vec![DisclosureEntry {
		label: "client_entry".to_owned(),
		entry_chunk_filename: client_entry_filename,
		visibility_scopes: BTreeSet::new(),
		css_bundle_urls: client_entry.css_bundle_urls.clone(),
	}];

	for (pattern, (entry_name, source_path)) in &pattern_to_entry_name {
		let (chunk_filename, mut module_meta) = entry_modules_by_name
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
		let route_scopes = view_info_by_pattern
			.get(pattern)
			.map(|info| info.visibility_scopes.clone())
			.unwrap_or_default();
		disclosure_entries.push(DisclosureEntry {
			label: format!("route {pattern:?}"),
			entry_chunk_filename: chunk_filename,
			visibility_scopes: route_scopes,
			css_bundle_urls: module_meta.css_bundle_urls.clone(),
		});
		client_views.insert(pattern.clone(), module_meta);
	}

	let not_found_view = match not_found_entry {
		Some((entry_name, _canonical_path)) => {
			let (chunk_filename, mut module_meta) = entry_modules_by_name
				.get(&entry_name)
				.ok_or_else(|| {
					BuildError::Bundle(format!(
						"Rolldown did not emit entry chunk {entry_name:?} for not-found view"
					))
				})?
				.clone();
			module_meta.has_client_loader = false;
			disclosure_entries.push(DisclosureEntry {
				label: "not_found_view".to_owned(),
				entry_chunk_filename: chunk_filename,
				visibility_scopes: not_found_scopes.clone(),
				css_bundle_urls: module_meta.css_bundle_urls.clone(),
			});
			Some(module_meta)
		}
		None => None,
	};

	let mut immediate_packs: BTreeMap<String, ImmediatePackMetadata> = BTreeMap::new();
	let mut pack_route_checks: Vec<DisclosurePackRouteCheck> = Vec::new();
	for (pack, contract_pack) in prepared_packs
		.iter()
		.zip(input.contract.contract.immediate_packs.iter())
	{
		let (chunk_filename, module_meta) = entry_modules_by_name
			.get(&pack.chunk_name)
			.ok_or_else(|| {
				BuildError::Bundle(format!(
					"Rolldown did not emit entry chunk {:?} for immediate_pack {:?}",
					pack.chunk_name, pack.id
				))
			})?
			.clone();

		let mut routes = Vec::with_capacity(pack.route_patterns.len());
		for route_pattern in &pack.route_patterns {
			let view_info = view_info_by_pattern.get(route_pattern).ok_or_else(|| {
				BuildError::InvalidConfig(format!(
					"immediate_pack {:?} route {:?} is missing from declaration contract",
					pack.id, route_pattern
				))
			})?;
			let compiled = vorma_contract::compile_view_pattern(route_pattern).map_err(|err| {
				BuildError::InvalidConfig(format!(
					"invalid immediate_pack route pattern {route_pattern:?}: {err}"
				))
			})?;
			let wire_spelling = compiled.as_pattern().as_str();
			let compiled_pattern = CompiledPatternMetadata {
				pattern: (wire_spelling != route_pattern).then(|| wire_spelling.to_owned()),
				segments: compiled.as_pattern().segments().to_vec(),
			};
			let has_client_loader = client_views
				.get(route_pattern)
				.is_some_and(|meta| meta.has_client_loader);
			pack_route_checks.push(DisclosurePackRouteCheck {
				pack_id: pack.id.clone(),
				pack_scopes: pack.visibility_scopes.clone(),
				route_pattern: route_pattern.clone(),
				route_scopes: view_info.visibility_scopes.clone(),
			});
			routes.push(ImmediatePackRouteMetadata {
				pattern: route_pattern.clone(),
				compiled_pattern,
				has_server_loader: view_info.has_server_loader,
				has_client_loader,
				search_shape: view_info.search_shape.clone(),
				client_only_search_shape: view_info.client_only_search_shape.clone(),
			});
		}

		let shadow_patterns = vorma_contract::compute_immediate_pack_shadow_patterns(
			&input.contract.contract,
			contract_pack,
		)
		.map_err(BuildError::InvalidConfig)?;

		disclosure_entries.push(DisclosureEntry {
			label: format!("immediate_pack {:?}", pack.id),
			entry_chunk_filename: chunk_filename,
			visibility_scopes: pack.visibility_scopes.clone(),
			css_bundle_urls: module_meta.css_bundle_urls.clone(),
		});

		immediate_packs.insert(
			pack.id.clone(),
			ImmediatePackMetadata {
				id: pack.id.clone(),
				shell_pattern: pack.shell_pattern.clone(),
				import_url: module_meta.import_url,
				dep_urls: module_meta.dep_urls,
				css_bundle_urls: module_meta.css_bundle_urls,
				visibility_scopes: pack.visibility_scopes.iter().cloned().collect(),
				routes,
				shadow_patterns,
			},
		);
	}

	// Unconditionally verify visibility-scope disclosure invariants across every
	// emitted chunk, static/dynamic import edge, CSS bundle, and immediate pack
	// before writing CSS files or allowing atomic publication.
	let disclosure_chunks: BTreeMap<String, DisclosureChunk> = chunks
		.iter()
		.map(|chunk| {
			(
				chunk.filename.to_string(),
				DisclosureChunk {
					filename: chunk.filename.to_string(),
					imports: chunk.imports.iter().map(ToString::to_string).collect(),
					dynamic_imports: chunk
						.dynamic_imports
						.iter()
						.map(ToString::to_string)
						.collect(),
					modules: chunk.modules.keys.iter().map(ToString::to_string).collect(),
				},
			)
		})
		.collect();
	let css_url_to_source_path: BTreeMap<String, String> = tracker
		.compiled
		.iter()
		.map(|(source_path, artifact)| (artifact.url.clone(), source_path.clone()))
		.collect();
	verify_visibility_scope_disclosure(&DisclosureVerificationInput {
		entries: &disclosure_entries,
		chunks_by_filename: &disclosure_chunks,
		source_static_imports: &tracker.imports,
		source_dynamic_imports: &tracker.dynamic_imports,
		css_url_to_source_path: &css_url_to_source_path,
		pinned_entry_scopes: &pinned_entry_scopes,
		pack_route_checks: &pack_route_checks,
	})?;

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

	Ok(ClientBundleOutput {
		client_entry,
		client_views,
		not_found_view,
		immediate_packs,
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
	pub(crate) contract: &'a DeclarationContractFile,
	pub(crate) view_files_by_pattern: &'a BTreeMap<String, PathBuf>,
	pub(crate) not_found_view_file: Option<&'a Path>,
	pub(crate) client: &'a ClientConfig,
	pub(crate) public_assets: &'a Arc<StaticPublicAssetProjection>,
	pub(crate) mode: RuntimeMode,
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

fn build_transform_options(client: &ClientConfig, mode: RuntimeMode) -> BundlerTransformOptions {
	let is_dev = mode == RuntimeMode::Dev;
	let jsx = match &client.jsx {
		JsxMode::React => Some(Either::Right(JsxOptions {
			runtime: Some("automatic".to_owned()),
			import_source: Some("react".to_owned()),
			development: Some(is_dev),
			..Default::default()
		})),
		JsxMode::Automatic { import_source } => Some(Either::Right(JsxOptions {
			runtime: Some("automatic".to_owned()),
			import_source: import_source.clone(),
			development: Some(is_dev),
			..Default::default()
		})),
		JsxMode::Classic {
			pragma,
			pragma_frag,
		} => Some(Either::Right(JsxOptions {
			runtime: Some("classic".to_owned()),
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

/// Renders the virtual ESM entry module for an immediate transition pack that
/// statically imports every unique client view file in the pack and exports a
/// pattern-keyed view map.
fn render_immediate_pack_virtual_module(entries: &[(&str, &Path)]) -> Result<String, BuildError> {
	let mut unique_files: BTreeMap<&Path, String> = BTreeMap::new();
	let mut code = String::new();
	for &(_, file_path) in entries {
		let next_index = unique_files.len();
		if !unique_files.contains_key(file_path) {
			let ident = format!("__vormaPackView{next_index}");
			let specifier =
				serde_json::to_string(file_path.to_string_lossy().as_ref()).map_err(|err| {
					BuildError::Bundle(format!("failed to encode immediate pack import: {err}"))
				})?;
			code.push_str(&format!("import {ident} from {specifier};\n"));
			unique_files.insert(file_path, ident);
		}
	}
	let pattern_prop = serde_json::to_string(VIEW_PATTERN_PROP_NAME).map_err(|err| {
		BuildError::Bundle(format!(
			"failed to encode view pattern property name: {err}"
		))
	})?;
	code.push_str(&format!(
		"function __vormaSelectPackView(exported, pattern) {{\n\
		\tif (Array.isArray(exported)) {{\n\
		\t\tconst found = exported.find((entry) => entry && entry[{pattern_prop}] === pattern);\n\
		\t\tif (!found) {{\n\
		\t\t\tthrow new Error(`Vorma immediate pack view module did not export pattern ${{pattern}}`);\n\
		\t\t}}\n\
		\t\treturn found;\n\
		\t}}\n\
		\treturn exported;\n\
		}}\n\
		export const {PACK_VIEWS_EXPORT_NAME} = {{\n"
	));
	for &(pattern, file_path) in entries {
		let ident = &unique_files[file_path];
		let pattern_json = serde_json::to_string(pattern).map_err(|err| {
			BuildError::Bundle(format!("failed to encode immediate pack pattern: {err}"))
		})?;
		code.push_str(&format!(
			"\t{pattern_json}: __vormaSelectPackView({ident}, {pattern_json}),\n"
		));
	}
	code.push_str(&format!("}};\nexport default {PACK_VIEWS_EXPORT_NAME};\n"));
	Ok(code)
}

/// Computes an opaque deterministic chunk group name for a visibility-scope set.
fn scope_chunk_group_name(scopes: &BTreeSet<String>) -> String {
	if scopes.is_empty() {
		return format!("{SCOPE_CHUNK_NAME_PREFIX}{PUBLIC_SCOPE_CHUNK_NAME}");
	}
	let mut hasher = blake3::Hasher::new();
	for scope in scopes {
		hasher.update(&(scope.len() as u64).to_le_bytes());
		hasher.update(scope.as_bytes());
	}
	let hex = hasher.finalize().to_hex();
	format!("{SCOPE_CHUNK_NAME_PREFIX}{}", &hex.as_str()[..10])
}

/// Computes the greatest-lower-bound (intersection) visibility scope set for
/// every source module and every canonical CSS file reachable from the pinned
/// entry modules, without traversing through another pinned entry whose
/// visibility scopes exceed the starting entry's scopes.
fn compute_module_owning_scopes(
	pinned_entry_scopes: &BTreeMap<String, BTreeSet<String>>,
	source_static_imports: &BTreeMap<String, Vec<String>>,
	source_dynamic_imports: &BTreeMap<String, Vec<String>>,
) -> (
	BTreeMap<String, BTreeSet<String>>,
	BTreeMap<String, BTreeSet<String>>,
) {
	let mut module_owners: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
	let mut css_owners: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

	for (entry_id, entry_scopes) in pinned_entry_scopes {
		let mut visited: BTreeSet<&str> = BTreeSet::from([entry_id.as_str()]);
		let mut queue: VecDeque<&str> = VecDeque::from([entry_id.as_str()]);
		while let Some(current) = queue.pop_front() {
			let neighbors = source_static_imports
				.get(current)
				.into_iter()
				.flatten()
				.chain(source_dynamic_imports.get(current).into_iter().flatten());
			for neighbor in neighbors {
				if let Some(pinned_scopes) = pinned_entry_scopes.get(neighbor.as_str())
					&& !pinned_scopes.is_subset(entry_scopes)
				{
					continue;
				}
				if visited.insert(neighbor.as_str()) {
					queue.push_back(neighbor.as_str());
				}
				if let Some(css_path) = css_module_path(neighbor.as_str()) {
					intersect_scope_set(&mut css_owners, css_path, entry_scopes);
				}
				intersect_scope_set(&mut module_owners, neighbor.as_str(), entry_scopes);
			}
		}
	}

	for (entry_id, entry_scopes) in pinned_entry_scopes {
		module_owners.insert(entry_id.clone(), entry_scopes.clone());
	}

	(module_owners, css_owners)
}

fn intersect_scope_set(
	map: &mut BTreeMap<String, BTreeSet<String>>,
	key: &str,
	incoming: &BTreeSet<String>,
) {
	match map.get_mut(key) {
		Some(existing) => {
			existing.retain(|scope| incoming.contains(scope));
		}
		None => {
			map.insert(key.to_owned(), incoming.clone());
		}
	}
}

/// One bundle entry checked by [`verify_visibility_scope_disclosure`].
#[derive(Clone, Debug)]
pub(crate) struct DisclosureEntry {
	pub(crate) label: String,
	pub(crate) entry_chunk_filename: String,
	pub(crate) visibility_scopes: BTreeSet<String>,
	pub(crate) css_bundle_urls: Vec<String>,
}

/// One emitted JS chunk inspected by [`verify_visibility_scope_disclosure`].
#[derive(Clone, Debug)]
pub(crate) struct DisclosureChunk {
	pub(crate) filename: String,
	pub(crate) imports: Vec<String>,
	pub(crate) dynamic_imports: Vec<String>,
	pub(crate) modules: Vec<String>,
}

/// One route-membership scope check for an immediate transition pack.
#[derive(Clone, Debug)]
pub(crate) struct DisclosurePackRouteCheck {
	pub(crate) pack_id: String,
	pub(crate) pack_scopes: BTreeSet<String>,
	pub(crate) route_pattern: String,
	pub(crate) route_scopes: BTreeSet<String>,
}

/// Inputs for [`verify_visibility_scope_disclosure`].
pub(crate) struct DisclosureVerificationInput<'a> {
	pub(crate) entries: &'a [DisclosureEntry],
	pub(crate) chunks_by_filename: &'a BTreeMap<String, DisclosureChunk>,
	pub(crate) source_static_imports: &'a BTreeMap<String, Vec<String>>,
	pub(crate) source_dynamic_imports: &'a BTreeMap<String, Vec<String>>,
	pub(crate) css_url_to_source_path: &'a BTreeMap<String, String>,
	pub(crate) pinned_entry_scopes: &'a BTreeMap<String, BTreeSet<String>>,
	pub(crate) pack_route_checks: &'a [DisclosurePackRouteCheck],
}

/// Verifies statically across all emitted chunks, chunk import edges, CSS
/// bundles, and immediate packs that no lower-scope entry can reach any
/// higher-scope module or CSS file.
pub(crate) fn verify_visibility_scope_disclosure(
	input: &DisclosureVerificationInput<'_>,
) -> Result<(), BuildError> {
	for check in input.pack_route_checks {
		if check.route_scopes != check.pack_scopes {
			return Err(BuildError::Bundle(format!(
				"visibility-scope disclosure violation: immediate_pack {:?} (visibility scopes {:?}) contains route {:?} with mismatched visibility scopes {:?}",
				check.pack_id, check.pack_scopes, check.route_pattern, check.route_scopes
			)));
		}
	}

	let (module_owners, css_owners) = compute_module_owning_scopes(
		input.pinned_entry_scopes,
		input.source_static_imports,
		input.source_dynamic_imports,
	);

	for entry in input.entries {
		let mut visited_chunks: BTreeSet<&str> =
			BTreeSet::from([entry.entry_chunk_filename.as_str()]);
		let mut queue: VecDeque<&str> = VecDeque::from([entry.entry_chunk_filename.as_str()]);
		while let Some(filename) = queue.pop_front() {
			let Some(chunk) = input.chunks_by_filename.get(filename) else {
				continue;
			};
			for mod_id in &chunk.modules {
				if let Some(css_path) = css_module_path(mod_id.as_str()) {
					if let Some(required_scopes) = css_owners.get(css_path)
						&& !required_scopes.is_subset(&entry.visibility_scopes)
					{
						return Err(BuildError::Bundle(format!(
							"visibility-scope disclosure violation: {} (visibility scopes {:?}) reaches higher-scope CSS {:?} (required scopes {:?}) via chunk {:?}",
							entry.label,
							entry.visibility_scopes,
							css_path,
							required_scopes,
							chunk.filename
						)));
					}
				} else if let Some(required_scopes) = module_owners.get(mod_id.as_str())
					&& !required_scopes.is_subset(&entry.visibility_scopes)
				{
					return Err(BuildError::Bundle(format!(
						"visibility-scope disclosure violation: {} (visibility scopes {:?}) reaches higher-scope module {:?} (required scopes {:?}) via chunk {:?}",
						entry.label,
						entry.visibility_scopes,
						mod_id,
						required_scopes,
						chunk.filename
					)));
				}
			}
			for next_chunk in chunk.imports.iter().chain(chunk.dynamic_imports.iter()) {
				if visited_chunks.insert(next_chunk.as_str()) {
					queue.push_back(next_chunk.as_str());
				}
			}
		}

		for css_url in &entry.css_bundle_urls {
			if let Some(css_path) = input.css_url_to_source_path.get(css_url)
				&& let Some(required_scopes) = css_owners.get(css_path)
				&& !required_scopes.is_subset(&entry.visibility_scopes)
			{
				return Err(BuildError::Bundle(format!(
					"visibility-scope disclosure violation: {} (visibility scopes {:?}) reaches higher-scope CSS {:?} (required scopes {:?}) via CSS bundle {:?}",
					entry.label, entry.visibility_scopes, css_path, required_scopes, css_url
				)));
			}
		}
	}

	Ok(())
}

/// Only literal definitions establish that a view has no client loader. Application code
/// can attach a loader to a named object before exporting it.
fn views_without_client_loaders(program: &oxc_ast::ast::Program<'_>) -> BTreeSet<String> {
	let mut view_factories = BTreeSet::new();
	let mut default_expr: Option<&Expression<'_>> = None;

	for stmt in &program.body {
		match stmt {
			Statement::ImportDeclaration(import) if !import.import_kind.is_type() => {
				for spec in import.specifiers.iter().flatten() {
					if let ImportDeclarationSpecifier::ImportSpecifier(named) = spec
						&& !named.import_kind.is_type()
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
