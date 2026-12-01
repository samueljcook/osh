//! Static public asset discovery, single-pass BLAKE3 content hashing,
//! root passthrough files, and dynamic asset folder maps.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::BuildError;

/// Maximum file name byte length accepted by common filesystems.
const MAX_FILE_NAME_BYTES: usize = 255;

/// One hashed and published static public asset.
#[derive(Clone, Debug)]
pub(crate) struct StaticPublicAsset {
	/// Exact POSIX path relative to `static_public_assets.src_dir` with no leading slash.
	pub(crate) source_key: String,
	/// Published file name inside `<build_dir>/public/`.
	pub(crate) file_name: String,
	/// Published percent-encoded URL path under `serve_url_path_prefix`.
	pub(crate) url: String,
	/// Full 64-character lowercase hex BLAKE3 digest of the published bytes.
	pub(crate) hash_hex: String,
}

/// All published static public assets for one build (or scanned keys for `gen`).
#[derive(Clone, Debug, Default)]
pub(crate) struct StaticPublicAssetProjection {
	pub(crate) assets: Vec<StaticPublicAsset>,
	/// Map from logical source key (for example `"icons/logo.svg"`) to published URL.
	pub(crate) urls_by_key: BTreeMap<String, String>,
	/// Set of all published URLs for fast surviving-reference scanning.
	pub(crate) all_urls: BTreeSet<String>,
	/// Declared unhashed root files copied to `<build_dir>/public/<name>` and served at `/<name>`.
	pub(crate) root_file_names: Vec<String>,
	/// Map from declared dynamic-asset folder (for example `"flags"`) to
	/// `{ relative_key -> published_url }` for `@public-map/<dir>` imports.
	pub(crate) dynamic_asset_maps: BTreeMap<String, BTreeMap<String, String>>,
}

/// Returns `true` when an entry name in the public directory must never be published.
///
/// Entries named `.DS_Store`, `.env`, or starting with `.env.` are skipped in
/// any letter case at every depth because env files store secrets by convention
/// and everything in the public output directory is publicly served.
pub(crate) fn is_ignored_public_asset_name(name: &str) -> bool {
	let lower = name.to_ascii_lowercase();
	lower == ".ds_store" || lower == ".env" || lower.starts_with(".env.")
}

/// Scans static public asset keys without hashing or copying bytes (used by `gen`).
pub(crate) fn scan_static_public_assets_for_gen(
	src_dir: &Path,
	root_files: &[String],
	dynamic_asset_dirs: &[String],
) -> Result<StaticPublicAssetProjection, BuildError> {
	let files = collect_source_files(src_dir)?;
	let mut projection = StaticPublicAssetProjection::default();
	let mut source_keys = BTreeSet::new();

	for (source_path, _) in &files {
		let source_key = source_key_for(src_dir, source_path)?;
		source_keys.insert(source_key.clone());
		projection.assets.push(StaticPublicAsset {
			source_key,
			file_name: String::new(),
			url: String::new(),
			hash_hex: String::new(),
		});
	}

	validate_root_files_present(src_dir, root_files, &source_keys)?;
	projection.root_file_names = root_files.to_vec();
	projection.dynamic_asset_maps = build_dynamic_asset_maps(
		dynamic_asset_dirs,
		&projection.assets,
		&projection.urls_by_key,
	);
	Ok(projection)
}

/// Collects, hashes once, and publishes static public assets from `src_dir`
/// into `dest_public_dir`, including optional unhashed root files and declared
/// dynamic asset folder maps.
pub(crate) fn collect_and_publish_static_public_assets(
	src_dir: &Path,
	dest_public_dir: &Path,
	serve_url_path_prefix: &str,
	root_files: &[String],
	dynamic_asset_dirs: &[String],
) -> Result<StaticPublicAssetProjection, BuildError> {
	fs::create_dir_all(dest_public_dir).map_err(|err| BuildError::io(dest_public_dir, err))?;
	let files = collect_source_files(src_dir)?;

	let write_dir_name = format!(
		"_vorma-write-{}-{}",
		std::process::id(),
		blake3::hash(
			format!(
				"{:?}:{}",
				dest_public_dir,
				std::time::SystemTime::now()
					.duration_since(std::time::UNIX_EPOCH)
					.map_or(0, |d| d.as_nanos())
			)
			.as_bytes()
		)
		.to_hex()
		.as_str()[..8]
			.to_owned()
	);
	let write_dir = dest_public_dir.join(&write_dir_name);
	fs::create_dir_all(&write_dir).map_err(|err| BuildError::io(&write_dir, err))?;

	let root_file_set: BTreeSet<&str> = root_files.iter().map(String::as_str).collect();
	let mut seen_source_keys = BTreeSet::new();
	let mut projection = StaticPublicAssetProjection::default();

	let result = (|| -> Result<(), BuildError> {
		for (index, (source_path, canonical_path)) in files.iter().enumerate() {
			let source_key = source_key_for(src_dir, source_path)?;
			seen_source_keys.insert(source_key.clone());

			// Read and hash bytes exactly once before writing output files.
			let bytes = fs::read(canonical_path).map_err(|err| BuildError::io(source_path, err))?;
			let content_hash = blake3::hash(&bytes);
			let hash_hex = content_hash.to_hex().to_string();

			// Mix logical source key and content digest for a unique 12-char suffix.
			let mut id_hasher = blake3::Hasher::new();
			id_hasher.update(source_key.as_bytes());
			id_hasher.update(&[0u8]);
			id_hasher.update(content_hash.as_bytes());
			let id_hex = id_hasher.finalize().to_hex();
			let suffix = &id_hex.as_str()[..12];

			let file_name = build_published_file_name(&source_key, suffix, source_path)?;
			let dest_path = dest_public_dir.join(&file_name);
			if !dest_path.exists() {
				let temp_path = write_dir.join(format!("h-{index}"));
				fs::write(&temp_path, &bytes).map_err(|err| BuildError::io(&temp_path, err))?;
				fs::rename(&temp_path, &dest_path)
					.map_err(|err| BuildError::io(&dest_path, err))?;
			}

			// Also publish declared unhashed root passthrough files at `/<source_key>`.
			if root_file_set.contains(source_key.as_str()) {
				let root_dest = dest_public_dir.join(&source_key);
				if let Some(parent) = root_dest.parent() {
					fs::create_dir_all(parent).map_err(|err| BuildError::io(parent, err))?;
				}
				let temp_root = write_dir.join(format!("r-{index}"));
				fs::write(&temp_root, &bytes).map_err(|err| BuildError::io(&temp_root, err))?;
				fs::rename(&temp_root, &root_dest)
					.map_err(|err| BuildError::io(&root_dest, err))?;
			}

			let url = to_published_file_url(serve_url_path_prefix, &file_name);
			projection
				.urls_by_key
				.insert(source_key.clone(), url.clone());
			projection.all_urls.insert(url.clone());
			projection.assets.push(StaticPublicAsset {
				source_key,
				file_name,
				url,
				hash_hex,
			});
		}

		validate_root_files_present(src_dir, root_files, &seen_source_keys)?;
		projection.root_file_names = root_files.to_vec();
		projection.dynamic_asset_maps = build_dynamic_asset_maps(
			dynamic_asset_dirs,
			&projection.assets,
			&projection.urls_by_key,
		);
		Ok(())
	})();

	let _ = fs::remove_dir_all(&write_dir);
	result?;
	Ok(projection)
}

fn collect_source_files(src_dir: &Path) -> Result<Vec<(PathBuf, PathBuf)>, BuildError> {
	if !src_dir.exists() {
		return Err(BuildError::StaticPublicAsset {
			path: src_dir.to_path_buf(),
			message: "static public assets source directory does not exist".to_owned(),
		});
	}
	let canonical_root = fs::canonicalize(src_dir).map_err(|err| BuildError::io(src_dir, err))?;
	if !canonical_root.is_dir() {
		return Err(BuildError::StaticPublicAsset {
			path: src_dir.to_path_buf(),
			message: "static public assets source path is not a directory".to_owned(),
		});
	}

	let mut files: Vec<(PathBuf, PathBuf)> = Vec::new();
	let mut ancestors = BTreeSet::new();
	ancestors.insert(canonical_root);
	walk_public_dir(src_dir, &mut ancestors, &mut files)?;
	files.sort_by(|left, right| left.0.cmp(&right.0));
	Ok(files)
}

fn source_key_for(src_dir: &Path, source_path: &Path) -> Result<String, BuildError> {
	let rel = source_path
		.strip_prefix(src_dir)
		.map_err(|_| BuildError::StaticPublicAsset {
			path: source_path.to_path_buf(),
			message: "asset path escaped source directory".to_owned(),
		})?;
	path_to_posix(rel)
}

fn validate_root_files_present(
	src_dir: &Path,
	root_files: &[String],
	source_keys: &BTreeSet<String>,
) -> Result<(), BuildError> {
	for root_file in root_files {
		if !source_keys.contains(root_file) {
			return Err(BuildError::StaticPublicAsset {
				path: src_dir.join(root_file),
				message: format!(
					"declared static_public_assets.root_files entry {root_file:?} does not exist under {}",
					src_dir.display()
				),
			});
		}
	}
	Ok(())
}

fn build_dynamic_asset_maps(
	dynamic_asset_dirs: &[String],
	assets: &[StaticPublicAsset],
	urls_by_key: &BTreeMap<String, String>,
) -> BTreeMap<String, BTreeMap<String, String>> {
	let mut maps = BTreeMap::new();
	for dir in dynamic_asset_dirs {
		let prefix = format!("{dir}/");
		let mut entries = BTreeMap::new();
		for asset in assets {
			if let Some(rel_key) = asset.source_key.strip_prefix(&prefix) {
				let url = urls_by_key
					.get(&asset.source_key)
					.cloned()
					.unwrap_or_default();
				entries.insert(rel_key.to_owned(), url);
			}
		}
		maps.insert(dir.clone(), entries);
	}
	maps
}

fn walk_public_dir(
	dir: &Path,
	ancestors: &mut BTreeSet<PathBuf>,
	files: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<(), BuildError> {
	let mut entries: Vec<PathBuf> = fs::read_dir(dir)
		.map_err(|err| BuildError::io(dir, err))?
		.map(|entry| entry.map(|e| e.path()))
		.collect::<std::io::Result<_>>()
		.map_err(|err| BuildError::io(dir, err))?;
	entries.sort();

	for entry_path in entries {
		let Some(name) = entry_path.file_name().and_then(|s| s.to_str()) else {
			return Err(BuildError::StaticPublicAsset {
				path: entry_path,
				message: "static public asset file name must be valid UTF-8".to_owned(),
			});
		};
		if is_ignored_public_asset_name(name) {
			continue;
		}
		let canonical =
			fs::canonicalize(&entry_path).map_err(|err| BuildError::io(&entry_path, err))?;
		let meta = fs::metadata(&canonical).map_err(|err| BuildError::io(&entry_path, err))?;
		if meta.is_file() {
			files.push((entry_path, canonical));
		} else if meta.is_dir() {
			if !ancestors.insert(canonical.clone()) {
				return Err(BuildError::StaticPublicAsset {
					path: entry_path,
					message:
						"static public asset directories must not contain symbolic-link cycles"
							.to_owned(),
				});
			}
			walk_public_dir(&entry_path, ancestors, files)?;
			ancestors.remove(&canonical);
		} else {
			return Err(BuildError::StaticPublicAsset {
				path: entry_path,
				message: "static public assets must be regular files or directories".to_owned(),
			});
		}
	}
	Ok(())
}

fn path_to_posix(path: &Path) -> Result<String, BuildError> {
	let mut parts = Vec::new();
	for component in path.components() {
		let text = component
			.as_os_str()
			.to_str()
			.ok_or_else(|| BuildError::StaticPublicAsset {
				path: path.to_path_buf(),
				message: "static public asset path must be valid UTF-8".to_owned(),
			})?;
		parts.push(text);
	}
	Ok(parts.join("/"))
}

fn build_published_file_name(
	source_key: &str,
	suffix: &str,
	source_path: &Path,
) -> Result<String, BuildError> {
	let basename = source_key.rsplit('/').next().unwrap_or(source_key);
	let extension = match basename.rfind('.') {
		Some(dot) => &basename[dot..],
		None => "",
	};
	let stem = source_key[..source_key.len() - extension.len()].replace('/', "_");
	let raw = format!("{stem}-{suffix}{extension}");
	let mut sanitized = String::with_capacity(raw.len());
	for ch in raw.chars() {
		if is_unpublishable_file_name_char(ch) {
			sanitized.push('_');
		} else {
			sanitized.push(ch);
		}
	}
	let trimmed_len = sanitized.trim_end_matches(['.', ' ']).len();
	let trailing = sanitized.len() - trimmed_len;
	if trailing > 0 {
		sanitized.truncate(trimmed_len);
		for _ in 0..trailing {
			sanitized.push('_');
		}
	}
	if sanitized.len() > MAX_FILE_NAME_BYTES {
		return Err(BuildError::StaticPublicAsset {
			path: source_path.to_path_buf(),
			message: format!(
				"published file name for {source_key:?} is {} bytes, exceeding the {MAX_FILE_NAME_BYTES}-byte limit",
				sanitized.len()
			),
		});
	}
	Ok(sanitized)
}

fn is_unpublishable_file_name_char(ch: char) -> bool {
	let code = ch as u32;
	matches!(
		ch,
		'<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '#' | '*' | '[' | ']' | '%' | '^'
	) || code <= 0x1F
		|| (0x7F..=0x9F).contains(&code)
}

/// Joins `serve_url_path_prefix` and a POSIX relative `file_name` using RFC 3986
/// path-segment percent-encoding (matching JS `encodeURI` for path segments).
pub(crate) fn to_published_file_url(serve_url_path_prefix: &str, file_name: &str) -> String {
	let mut encoded = String::with_capacity(serve_url_path_prefix.len() + file_name.len());
	encoded.push_str(serve_url_path_prefix);
	for (index, segment) in file_name.split('/').enumerate() {
		if index > 0 {
			encoded.push('/');
		}
		for byte in segment.as_bytes() {
			if is_uri_unencoded_segment_byte(*byte) {
				encoded.push(*byte as char);
			} else {
				encoded.push('%');
				encoded.push(HEX_UPPER[(byte >> 4) as usize] as char);
				encoded.push(HEX_UPPER[(byte & 0x0F) as usize] as char);
			}
		}
	}
	encoded
}

const HEX_UPPER: &[u8; 16] = b"0123456789ABCDEF";

fn is_uri_unencoded_segment_byte(b: u8) -> bool {
	b.is_ascii_alphanumeric()
		|| matches!(
			b,
			b'-' | b'_'
				| b'.'
				| b'!'
				| b'~'
				| b'*'
				| b'\''
				| b'('
				| b')'
				| b'@'
				| b'&'
				| b'='
				| b'+'
				| b'$'
				| b','
				| b';'
		)
}
