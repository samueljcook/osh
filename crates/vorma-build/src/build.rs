//! Production build orchestration, standalone TypeScript generation (`gen`),
//! and atomic staging/promotion.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use crate::bundler::{BundleClientInput, ClientBundleOutput, bundle_client};
use crate::config::{BuildMode, ResolvedLayout, VormaBuildConfig, resolve_path};
use crate::contract::{DeclarationContractFile, load_contract};
use crate::css::bundle_critical_css;
use crate::error::BuildError;
use crate::metadata::{
	AssembleMetadataInput, DevMetadataExtras, ServerBuildMetadata, assemble_metadata,
	write_metadata_atomically,
};
use crate::process::{run_pre_build_hooks, run_supervised_command};
use crate::public_assets::{
	collect_and_publish_static_public_assets, scan_static_public_assets_for_gen,
};
use crate::publication::{lock_output, promote_staged_build};
use crate::tsgen::{
	ambient_types_path, render_ambient_types, render_generated_types,
	write_generated_types_atomically,
};

/// Placeholder token in [`VormaBuildConfig::verify_server_cmd`] replaced with
/// the staged build directory path. When absent, the path is appended as the final argument.
const VERIFY_BUILD_DIR_ARG_PLACEHOLDER: &str = "{build_dir}";

/// Summary returned after a successful production or development build pass.
#[derive(Clone, Debug)]
pub struct BuildSummary {
	/// Build ID written into `metadata.json`.
	pub client_build_id: String,
	/// Declarations hash read from the Rust server contract.
	pub declarations_hash: String,
	/// Final build directory containing `metadata.json` and `public/`.
	pub build_dir: PathBuf,
	/// Path to the written `vorma.gen.ts` file.
	pub ts_gen_out_file: PathBuf,
	/// Number of client view route patterns recorded in `metadata.json`.
	pub view_count: usize,
	/// Number of published files under `<build_dir>/public/`.
	pub published_file_count: usize,
	/// Elapsed wall-clock duration in milliseconds.
	pub duration_millis: u64,
}

/// Summary returned after a successful standalone [`generate`] pass.
#[derive(Clone, Debug)]
pub struct GenSummary {
	/// Declarations hash read from the Rust server contract.
	pub declarations_hash: String,
	/// Path to the written `vorma.gen.ts` file.
	pub ts_gen_out_file: PathBuf,
	/// Path to the sibling `vorma.gen.ambient.d.ts` file.
	pub ambient_types_out_file: PathBuf,
	/// Number of client view route patterns declared in the generated types.
	pub view_count: usize,
	/// Number of static public asset keys discovered under `static_public_assets.src_dir`.
	pub asset_count: usize,
	/// Elapsed wall-clock duration in milliseconds.
	pub duration_millis: u64,
}

/// Internal result of one build pass used by both [`build`] and [`crate::dev`].
pub(crate) struct BuildPassOutput {
	pub(crate) summary: BuildSummary,
	pub(crate) metadata: ServerBuildMetadata,
	pub(crate) watched_files: BTreeSet<PathBuf>,
	pub(crate) critical_css_sources: BTreeSet<PathBuf>,
}

struct RemoveDirIfEmpty(PathBuf);

impl Drop for RemoveDirIfEmpty {
	fn drop(&mut self) {
		let _ = fs::remove_dir(&self.0);
	}
}

/// Generates `vorma.gen.ts` and its sibling `vorma.gen.ambient.d.ts` without
/// hashing/copying public assets or bundling browser chunks.
pub async fn generate(config: &VormaBuildConfig) -> Result<GenSummary, BuildError> {
	let started = Instant::now();
	let layout = config.resolve_layout(BuildMode::Prod)?;

	run_pre_build_hooks(&config.pre_build_hooks, &layout.root_dir).await?;
	let contract = load_contract(&config.contract, &layout.root_dir, &BTreeMap::new()).await?;
	let view_files = resolve_client_view_files(config, &layout, &contract)?;
	let public_assets = scan_static_public_assets_for_gen(
		&layout.static_public_assets_src_dir,
		&layout.root_files,
		&layout.dynamic_asset_dirs,
	)?;

	let generated_types = render_generated_types(
		&contract,
		&view_files,
		&public_assets,
		&layout.ts_gen_out_file,
	)?;
	write_generated_types_atomically(&layout.ts_gen_out_file, &generated_types)?;
	let ambient_path = ambient_types_path(&layout.ts_gen_out_file);
	let ambient_types = render_ambient_types(&public_assets);
	write_generated_types_atomically(&ambient_path, &ambient_types)?;

	Ok(GenSummary {
		declarations_hash: contract.declarations_hash,
		ts_gen_out_file: layout.ts_gen_out_file,
		ambient_types_out_file: ambient_path,
		view_count: view_files.len(),
		asset_count: public_assets.assets.len(),
		duration_millis: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
	})
}

/// Runs a complete production build, stages artifacts under `<dist_dir>/.vorma-staging`,
/// optionally runs `verify_server_cmd`, and promotes the build atomically into
/// `<dist_dir>/prod`.
pub async fn build(config: &VormaBuildConfig) -> Result<BuildSummary, BuildError> {
	build_with_verifier(config, |_stage_dir| async { Ok(()) }).await
}

/// Runs a complete production build with an explicit in-process async verifier
/// callback (for example `|stage_dir| async move { declare_app().verify_build_dir(&stage_dir).await... }`)
/// run against the staged build directory before atomic promotion into `<dist_dir>/prod`.
pub async fn build_with_verifier<F, Fut>(
	config: &VormaBuildConfig,
	verify_staged_dir: F,
) -> Result<BuildSummary, BuildError>
where
	F: FnOnce(PathBuf) -> Fut,
	Fut: Future<Output = Result<(), BuildError>>,
{
	let started = Instant::now();
	let layout = config.resolve_layout(BuildMode::Prod)?;

	fs::create_dir_all(&layout.dist_dir).map_err(|err| BuildError::io(&layout.dist_dir, err))?;
	let _lock = lock_output(&layout.dist_dir, ".vorma-prod.lock")?;
	run_pre_build_hooks(&config.pre_build_hooks, &layout.root_dir).await?;
	let contract = load_contract(&config.contract, &layout.root_dir, &BTreeMap::new()).await?;

	let staging_parent = layout.dist_dir.join(".vorma-staging");
	fs::create_dir_all(&staging_parent).map_err(|err| BuildError::io(&staging_parent, err))?;
	let _cleanup_staging_parent = RemoveDirIfEmpty(staging_parent.clone());
	let stage = tempfile::Builder::new()
		.prefix("prod-")
		.tempdir_in(&staging_parent)
		.map_err(|err| BuildError::io(&staging_parent, err))?;
	let stage_path = stage.path().join("build");
	let stage_dir = stage_path.as_path();
	let stage_public_dir = stage_dir.join("public");
	let stage_metadata_path = stage_dir.join("metadata.json");

	let mut pass = run_build_into_dirs(
		config,
		&layout,
		&contract,
		BuildMode::Prod,
		stage_dir,
		&stage_public_dir,
		&stage_metadata_path,
		DevMetadataExtras::default(),
		started,
	)
	.await?;

	verify_staged_dir(stage_dir.to_owned()).await?;

	if let Some(verify_cmd) = &config.verify_server_cmd {
		let stage_str = stage_dir.to_string_lossy().into_owned();
		let mut resolved_cmd = Vec::with_capacity(verify_cmd.len() + 1);
		let mut substituted = false;
		for arg in verify_cmd {
			if arg == VERIFY_BUILD_DIR_ARG_PLACEHOLDER {
				resolved_cmd.push(stage_str.clone());
				substituted = true;
			} else {
				resolved_cmd.push(arg.clone());
			}
		}
		if !substituted {
			resolved_cmd.push(stage_str);
		}
		run_supervised_command(&resolved_cmd, &layout.root_dir, &BTreeMap::new()).await?;
	}

	promote_staged_build(stage_dir, &layout.build_dir, &pass.metadata)?;
	drop(stage);

	pass.summary.build_dir = layout.build_dir;
	pass.summary.duration_millis = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
	Ok(pass.summary)
}

/// Runs one build pass directly into the provided target directories.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_build_into_dirs(
	config: &VormaBuildConfig,
	layout: &ResolvedLayout,
	contract: &DeclarationContractFile,
	mode: BuildMode,
	target_build_dir: &Path,
	target_public_dir: &Path,
	target_metadata_path: &Path,
	dev_extras: DevMetadataExtras,
	started: Instant,
) -> Result<BuildPassOutput, BuildError> {
	let view_files = resolve_client_view_files(config, layout, contract)?;

	let public_assets = Arc::new(collect_and_publish_static_public_assets(
		&layout.static_public_assets_src_dir,
		target_public_dir,
		&layout.serve_url_path_prefix,
		&layout.root_files,
		&layout.dynamic_asset_dirs,
	)?);

	let generated_types = render_generated_types(
		contract,
		&view_files,
		&public_assets,
		&layout.ts_gen_out_file,
	)?;
	write_generated_types_atomically(&layout.ts_gen_out_file, &generated_types)?;
	let ambient_path = ambient_types_path(&layout.ts_gen_out_file);
	let ambient_types = render_ambient_types(&public_assets);
	write_generated_types_atomically(&ambient_path, &ambient_types)?;

	let minify = mode == BuildMode::Prod;
	let (critical_css, critical_sources) =
		bundle_critical_css(layout.critical_css_file.as_deref(), minify, &public_assets)?;

	let ClientBundleOutput {
		client_entry,
		client_views,
		emitted_files,
		watched_files,
	} = bundle_client(BundleClientInput {
		root_dir: &layout.root_dir,
		out_public_dir: target_public_dir,
		serve_url_path_prefix: &layout.serve_url_path_prefix,
		entry_file: &layout.entry_file,
		view_files_by_pattern: &view_files,
		client: &config.client,
		public_assets: &public_assets,
		mode,
	})
	.await?;

	let metadata = assemble_metadata(AssembleMetadataInput {
		mode,
		serve_url_path_prefix: &layout.serve_url_path_prefix,
		contract,
		public_assets: &public_assets,
		emitted_files: &emitted_files,
		critical_css,
		client_entry,
		client_views,
		dev_extras,
	})?;
	write_metadata_atomically(target_metadata_path, target_public_dir, &metadata)?;

	let summary = BuildSummary {
		client_build_id: metadata.client_build_id.clone(),
		declarations_hash: metadata.declarations_hash.clone(),
		build_dir: target_build_dir.to_path_buf(),
		ts_gen_out_file: layout.ts_gen_out_file.clone(),
		view_count: metadata.client_views.len(),
		published_file_count: metadata.static_public_asset_file_names.len(),
		duration_millis: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
	};

	Ok(BuildPassOutput {
		summary,
		metadata,
		watched_files,
		critical_css_sources: critical_sources,
	})
}

/// Combines client view file declarations from the Rust contract with explicit
/// overrides from [`crate::ClientConfig::client_views`].
pub(crate) fn resolve_client_view_files(
	config: &VormaBuildConfig,
	layout: &ResolvedLayout,
	contract: &DeclarationContractFile,
) -> Result<BTreeMap<String, PathBuf>, BuildError> {
	let mut merged: BTreeMap<String, PathBuf> = BTreeMap::new();
	for loader in &contract.view_loaders {
		if let Some(file) = &loader.client_view_file {
			merged.insert(
				loader.pattern.clone(),
				resolve_path(&layout.root_dir, Path::new(file)),
			);
		}
	}
	for client_only in &contract.client_views {
		merged.insert(
			client_only.pattern.clone(),
			resolve_path(&layout.root_dir, Path::new(&client_only.client_view_file)),
		);
	}
	for (pattern, path) in &config.client.client_views {
		merged.insert(pattern.clone(), resolve_path(&layout.root_dir, path));
	}
	for (pattern, path) in &merged {
		if !path.is_file() {
			return Err(BuildError::InvalidConfig(format!(
				"client view file for pattern {pattern:?} does not exist: {}",
				path.display()
			)));
		}
	}
	Ok(merged)
}
