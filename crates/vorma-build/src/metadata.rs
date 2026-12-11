//! Build metadata (`metadata.json`) assembly, `clientBuildId` hashing, and atomic publication.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use primitives_rs::fs::WriteMode;
use serde::Serialize;

use crate::contract::{
	BUILD_METADATA_FORMAT_VERSION, BuildMetadataDocument, ClientModuleMetadata, DevCspMetadata,
	ImmediatePackMetadata, RuntimeMode, is_valid_published_file_name,
};
use crate::declaration_contract::DeclarationContractFile;
use crate::error::BuildError;
use crate::public_assets::StaticPublicAssetProjection;
use crate::publication::write_file_atomically;

pub(crate) type ServerBuildMetadata = BuildMetadataDocument;

/// One published file under `<build_dir>/public/`.
#[derive(Clone, Debug)]
pub(crate) struct PublishedOutputFile {
	pub(crate) file_name: String,
	pub(crate) url: String,
	pub(crate) hash_hex: String,
}

/// Optional development HTML and CSP fields injected into `dist/dev/metadata.json`.
#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct DevMetadataExtras {
	pub(crate) dev_head_html: Option<String>,
	pub(crate) dev_body_html: Option<String>,
	pub(crate) dev_csp: Option<DevCspMetadata>,
}

/// Typed input hashed to compute `clientBuildId`.
///
/// Field declaration order is fixed alphabetically so the hash does not depend
/// on `serde_json/preserve_order` feature unification across workspace crates.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BuildIdInput<'a> {
	client_entry: &'a ClientModuleMetadata,
	client_views: &'a BTreeMap<String, ClientModuleMetadata>,
	critical_css: &'a str,
	declarations_hash: &'a str,
	#[serde(skip_serializing_if = "Option::is_none")]
	dev: Option<&'a DevMetadataExtras>,
	files: &'a [(&'a str, &'a str)],
	#[serde(skip_serializing_if = "BTreeMap::is_empty")]
	immediate_packs: &'a BTreeMap<String, ImmediatePackMetadata>,
	#[serde(skip_serializing_if = "Option::is_none")]
	not_found_view: Option<&'a ClientModuleMetadata>,
	runtime_mode: RuntimeMode,
	serve_prefix: &'a str,
	version: u32,
}

/// Inputs for [`assemble_metadata`].
pub(crate) struct AssembleMetadataInput<'a> {
	pub(crate) mode: RuntimeMode,
	pub(crate) serve_url_path_prefix: &'a str,
	pub(crate) contract: &'a DeclarationContractFile,
	pub(crate) public_assets: &'a StaticPublicAssetProjection,
	pub(crate) emitted_files: &'a [PublishedOutputFile],
	pub(crate) critical_css: String,
	pub(crate) client_entry: ClientModuleMetadata,
	pub(crate) client_views: BTreeMap<String, ClientModuleMetadata>,
	pub(crate) not_found_view: Option<ClientModuleMetadata>,
	pub(crate) immediate_packs: BTreeMap<String, ImmediatePackMetadata>,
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
		not_found_view,
		immediate_packs,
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

	let runtime_mode = mode;

	let file_fingerprints: Vec<(&str, &str)> = files_by_name
		.values()
		.map(|file| (file.url.as_str(), file.hash_hex.as_str()))
		.collect();

	let id_payload = BuildIdInput {
		client_entry: &client_entry,
		client_views: &client_views,
		critical_css: &critical_css,
		declarations_hash: &contract.declarations_hash,
		// Each live dev runner has its own event listener and injects that origin into its document.
		dev: (mode == RuntimeMode::Dev).then_some(&dev_extras),
		files: &file_fingerprints,
		immediate_packs: &immediate_packs,
		not_found_view: not_found_view.as_ref(),
		runtime_mode,
		serve_prefix: serve_url_path_prefix,
		version: BUILD_METADATA_FORMAT_VERSION,
	};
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
		static_public_asset_urls: public_assets.urls_by_key.clone(),
		critical_css,
		dev_head_html: dev_extras.dev_head_html,
		dev_body_html: dev_extras.dev_body_html,
		dev_csp: dev_extras.dev_csp,
		client_entry,
		client_views,
		not_found_view,
		immediate_packs,
	})
}

/// Serializes `metadata.json` in canonical pretty-printed form with a trailing newline.
pub(crate) fn serialize_metadata_pretty(
	metadata: &ServerBuildMetadata,
) -> Result<String, BuildError> {
	let mut json = serde_json::to_string_pretty(metadata).map_err(|err| {
		BuildError::Publication(format!("failed to serialize metadata.json: {err}"))
	})?;
	json.push('\n');
	Ok(json)
}

/// Computes stylesheet URL replacements when only CSS bundle URLs changed
/// between two builds and all JavaScript entry and dependency URLs remain
/// identical. Returns `None` when any JavaScript module URL or view set changed.
pub(crate) fn compute_css_link_replacements(
	before: &ServerBuildMetadata,
	after: &ServerBuildMetadata,
) -> Option<Vec<(String, String)>> {
	if before.client_entry.import_url != after.client_entry.import_url
		|| before.client_entry.dep_urls != after.client_entry.dep_urls
		|| before.client_views.len() != after.client_views.len()
		|| before.immediate_packs.len() != after.immediate_packs.len()
	{
		return None;
	}
	let mut replacements: BTreeMap<String, String> = BTreeMap::new();
	if !collect_css_url_diff(
		&before.client_entry.css_bundle_urls,
		&after.client_entry.css_bundle_urls,
		&mut replacements,
	) {
		return None;
	}
	for (pattern, old_mod) in &before.client_views {
		let new_mod = after.client_views.get(pattern)?;
		if old_mod.import_url != new_mod.import_url || old_mod.dep_urls != new_mod.dep_urls {
			return None;
		}
		if !collect_css_url_diff(
			&old_mod.css_bundle_urls,
			&new_mod.css_bundle_urls,
			&mut replacements,
		) {
			return None;
		}
	}
	match (&before.not_found_view, &after.not_found_view) {
		(None, None) => {}
		(Some(old_mod), Some(new_mod)) => {
			if old_mod.import_url != new_mod.import_url || old_mod.dep_urls != new_mod.dep_urls {
				return None;
			}
			if !collect_css_url_diff(
				&old_mod.css_bundle_urls,
				&new_mod.css_bundle_urls,
				&mut replacements,
			) {
				return None;
			}
		}
		(Some(_), None) | (None, Some(_)) => return None,
	}
	for (pack_id, old_pack) in &before.immediate_packs {
		let new_pack = after.immediate_packs.get(pack_id)?;
		if old_pack.import_url != new_pack.import_url
			|| old_pack.dep_urls != new_pack.dep_urls
			|| old_pack.shell_pattern != new_pack.shell_pattern
			|| old_pack.visibility_scopes != new_pack.visibility_scopes
			|| old_pack.routes != new_pack.routes
			|| old_pack.shadow_patterns != new_pack.shadow_patterns
		{
			return None;
		}
		if !collect_css_url_diff(
			&old_pack.css_bundle_urls,
			&new_pack.css_bundle_urls,
			&mut replacements,
		) {
			return None;
		}
	}
	Some(
		replacements
			.into_iter()
			.filter(|(old_url, new_url)| old_url != new_url)
			.collect(),
	)
}

fn collect_css_url_diff(
	before: &[String],
	after: &[String],
	out: &mut BTreeMap<String, String>,
) -> bool {
	if before.len() != after.len() {
		return false;
	}
	for (old_url, new_url) in before.iter().zip(after.iter()) {
		match out.get(old_url) {
			Some(existing) if existing != new_url => return false,
			Some(_) => {}
			None => {
				out.insert(old_url.clone(), new_url.clone());
			}
		}
	}
	true
}

/// Writes `metadata.json` atomically after verifying that every listed file exists in `public_dir`.
pub(crate) fn write_metadata_atomically(
	metadata_path: &Path,
	public_dir: &Path,
	metadata: &ServerBuildMetadata,
) -> Result<(), BuildError> {
	for file_name in &metadata.static_public_asset_file_names {
		let file_path = public_dir.join(file_name);
		if !file_path.is_file() {
			return Err(BuildError::Publication(format!(
				"published artifact {:?} is missing at {}",
				file_name,
				file_path.display()
			)));
		}
	}

	let json = serialize_metadata_pretty(metadata)?;
	write_file_atomically(
		metadata_path,
		json.as_bytes(),
		WriteMode::Always,
		BuildError::Publication,
	)
}

pub(crate) fn validate_published_file_name(file_name: &str) -> Result<(), BuildError> {
	if !is_valid_published_file_name(file_name) {
		return Err(BuildError::Publication(format!(
			"published artifact name contains an invalid path segment: {file_name:?}"
		)));
	}
	Ok(())
}
