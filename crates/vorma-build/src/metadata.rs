//! Build metadata (`metadata.json`) assembly, `clientBuildId` hashing, and atomic publication.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use primitives_rs::fs::{Dir, Durability, Permissions, RelativePath, WriteMode, WriteOptions};
use serde::Serialize;

use crate::config::BuildMode;
use crate::contract::DeclarationContractFile;
use crate::error::BuildError;
use crate::public_assets::StaticPublicAssetProjection;

/// Matches `vorma::build_output::BUILD_METADATA_FORMAT_VERSION`.
pub(crate) const BUILD_METADATA_FORMAT_VERSION: u32 = 1;

/// One published file under `<build_dir>/public/`.
#[derive(Clone, Debug)]
pub(crate) struct PublishedOutputFile {
	pub(crate) file_name: String,
	pub(crate) url: String,
	pub(crate) hash_hex: String,
}

/// One browser module's metadata projection in `metadata.json`.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientModuleMetadata {
	pub(crate) import_url: String,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub(crate) dep_urls: Vec<String>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub(crate) css_bundle_urls: Vec<String>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub(crate) referenced_static_public_asset_urls: Vec<String>,
	#[serde(default, skip_serializing_if = "is_false")]
	pub(crate) has_client_loader: bool,
}

fn is_false(value: &bool) -> bool {
	!*value
}

/// Development-only CSP origins read by `crates/vorma`.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DevCspMetadata {
	#[serde(skip_serializing_if = "Option::is_none")]
	pub(crate) module_server_origin: Option<String>,
	pub(crate) events_origin: String,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub(crate) nonce: Option<String>,
}

/// Complete `metadata.json` document read by `crates/vorma`.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ServerBuildMetadata {
	pub(crate) format_version: u32,
	pub(crate) client_build_id: String,
	pub(crate) declarations_hash: String,
	pub(crate) runtime_mode: &'static str,
	pub(crate) static_public_assets_serve_url_path_prefix: String,
	pub(crate) static_public_asset_file_names: Vec<String>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub(crate) root_public_file_names: Vec<String>,
	pub(crate) static_public_asset_urls: BTreeMap<String, String>,
	pub(crate) critical_css: String,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub(crate) dev_head_html: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub(crate) dev_body_prepend_html: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub(crate) dev_body_html: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub(crate) dev_csp: Option<DevCspMetadata>,
	pub(crate) client_entry: ClientModuleMetadata,
	pub(crate) client_views: BTreeMap<String, ClientModuleMetadata>,
}

/// Optional development HTML and CSP fields injected into `dist/dev/metadata.json`.
#[derive(Clone, Debug, Default)]
pub(crate) struct DevMetadataExtras {
	pub(crate) dev_head_html: Option<String>,
	pub(crate) dev_body_prepend_html: Option<String>,
	pub(crate) dev_body_html: Option<String>,
	pub(crate) dev_csp: Option<DevCspMetadata>,
}

/// Inputs for [`assemble_metadata`].
pub(crate) struct AssembleMetadataInput<'a> {
	pub(crate) mode: BuildMode,
	pub(crate) serve_url_path_prefix: &'a str,
	pub(crate) contract: &'a DeclarationContractFile,
	pub(crate) public_assets: &'a StaticPublicAssetProjection,
	pub(crate) emitted_files: &'a [PublishedOutputFile],
	pub(crate) critical_css: String,
	pub(crate) client_entry: ClientModuleMetadata,
	pub(crate) client_views: BTreeMap<String, ClientModuleMetadata>,
	pub(crate) dev_extras: DevMetadataExtras,
}

/// Assembles and validates `ServerBuildMetadata`, checking every output filename
/// and computing a deterministic BLAKE3 `clientBuildId`.
pub(crate) fn assemble_metadata(
	input: AssembleMetadataInput<'_>,
) -> Result<ServerBuildMetadata, BuildError> {
	let AssembleMetadataInput {
		mode,
		serve_url_path_prefix,
		contract,
		public_assets,
		emitted_files,
		critical_css,
		client_entry,
		client_views,
		dev_extras,
	} = input;
	let mut files_by_name: BTreeMap<String, PublishedOutputFile> = BTreeMap::new();
	let mut seen_urls: BTreeSet<String> = BTreeSet::new();

	let all_outputs = public_assets
		.assets
		.iter()
		.map(|asset| PublishedOutputFile {
			file_name: asset.file_name.clone(),
			url: asset.url.clone(),
			hash_hex: asset.hash_hex.clone(),
		})
		.chain(emitted_files.iter().cloned());

	for output in all_outputs {
		validate_published_file_name(&output.file_name)?;
		if let Some(existing) = files_by_name.get(&output.file_name) {
			if existing.hash_hex != output.hash_hex || existing.url != output.url {
				return Err(BuildError::Publication(format!(
					"conflicting published artifact for file {:?}",
					output.file_name
				)));
			}
			continue;
		}
		if !seen_urls.insert(output.url.clone()) {
			return Err(BuildError::Publication(format!(
				"conflicting published URL {:?}",
				output.url
			)));
		}
		files_by_name.insert(output.file_name.clone(), output);
	}

	for root_file in &public_assets.root_file_names {
		validate_published_file_name(root_file)?;
		if files_by_name.contains_key(root_file) {
			return Err(BuildError::Publication(format!(
				"root file conflicts with a hashed artifact: {root_file:?}"
			)));
		}
	}

	let runtime_mode = match mode {
		BuildMode::Prod => "prod",
		BuildMode::Dev => "dev",
	};

	let file_fingerprints: Vec<(&str, &str)> = files_by_name
		.values()
		.map(|file| (file.url.as_str(), file.hash_hex.as_str()))
		.collect();

	let id_payload = serde_json::json!({
		"version": 5,
		"runtimeMode": runtime_mode,
		"declarationsHash": contract.declarations_hash,
		"servePrefix": serve_url_path_prefix,
		"rootFiles": public_assets.root_file_names,
		"criticalCss": critical_css,
		"clientEntry": client_entry,
		"clientViews": client_views,
		"files": file_fingerprints,
	});
	let id_bytes = serde_json::to_vec(&id_payload).map_err(|err| {
		BuildError::Publication(format!("failed to serialize build ID input: {err}"))
	})?;
	let client_build_id = blake3::hash(&id_bytes).to_hex().as_str()[..24].to_owned();

	Ok(ServerBuildMetadata {
		format_version: BUILD_METADATA_FORMAT_VERSION,
		client_build_id,
		declarations_hash: contract.declarations_hash.clone(),
		runtime_mode,
		static_public_assets_serve_url_path_prefix: serve_url_path_prefix.to_owned(),
		static_public_asset_file_names: files_by_name.keys().cloned().collect(),
		root_public_file_names: public_assets.root_file_names.clone(),
		static_public_asset_urls: public_assets.urls_by_key.clone(),
		critical_css,
		dev_head_html: dev_extras.dev_head_html,
		dev_body_prepend_html: dev_extras.dev_body_prepend_html,
		dev_body_html: dev_extras.dev_body_html,
		dev_csp: dev_extras.dev_csp,
		client_entry,
		client_views,
	})
}

/// Writes `metadata.json` atomically after verifying that every listed file exists in `public_dir`.
pub(crate) fn write_metadata_atomically(
	metadata_path: &Path,
	public_dir: &Path,
	metadata: &ServerBuildMetadata,
) -> Result<(), BuildError> {
	for file_name in metadata
		.static_public_asset_file_names
		.iter()
		.chain(metadata.root_public_file_names.iter())
	{
		let file_path = public_dir.join(file_name);
		if !file_path.is_file() {
			return Err(BuildError::Publication(format!(
				"published artifact {:?} is missing at {}",
				file_name,
				file_path.display()
			)));
		}
	}

	let parent = metadata_path
		.parent()
		.filter(|p| !p.as_os_str().is_empty())
		.unwrap_or_else(|| Path::new("."));
	fs::create_dir_all(parent).map_err(|err| BuildError::io(parent, err))?;

	let mut json = serde_json::to_string_pretty(metadata).map_err(|err| {
		BuildError::Publication(format!("failed to serialize metadata.json: {err}"))
	})?;
	json.push('\n');

	let file_name = metadata_path.file_name().ok_or_else(|| {
		BuildError::Publication(format!(
			"metadata path must name a file: {}",
			metadata_path.display()
		))
	})?;
	let dir = Dir::open(parent).map_err(|err| BuildError::Publication(err.to_string()))?;
	let rel =
		RelativePath::new(file_name).map_err(|err| BuildError::Publication(err.to_string()))?;
	dir.write_file_atomically(
		&rel,
		json.as_bytes(),
		WriteOptions {
			permissions: Permissions::PlatformDefault,
			mode: WriteMode::Always,
			durability: Durability::None,
		},
	)
	.map_err(|err| {
		BuildError::Publication(format!(
			"could not atomically write {}: {err}",
			metadata_path.display()
		))
	})?;
	Ok(())
}

pub(crate) fn validate_published_file_name(file_name: &str) -> Result<(), BuildError> {
	if file_name.is_empty()
		|| file_name.split('/').any(|seg| {
			seg.is_empty() || seg == "." || seg == ".." || seg.contains(['\\', ':', '\0'])
		}) {
		return Err(BuildError::Publication(format!(
			"published artifact name contains an invalid path segment: {file_name:?}"
		)));
	}
	Ok(())
}
