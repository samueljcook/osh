//! Production build ownership and publication.

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use primitives_rs::fs::{
	CreateDirOptions, Dir, Durability, FileMoveSource, Permissions, RelativePath, WriteMode,
	WriteOptions,
};
use primitives_rs::processes::local_locks::{LockOptions, ProcessLock};
use serde::Deserialize;

use crate::error::BuildError;
use crate::metadata::{
	BUILD_METADATA_FORMAT_VERSION, ServerBuildMetadata, validate_published_file_name,
};

fn publication_error(err: impl std::fmt::Display) -> BuildError {
	BuildError::Publication(err.to_string())
}

pub(crate) fn lock_output(dist: &Path, name: &str) -> Result<ProcessLock, BuildError> {
	let dir = Dir::open(dist).map_err(|err| BuildError::io(dist, err))?;
	ProcessLock::try_acquire(
		&dir,
		&RelativePath::new(name).map_err(publication_error)?,
		LockOptions {
			permissions: Permissions::PlatformDefault,
		},
	)
	.map_err(|err| {
		BuildError::Publication(format!(
			"could not lock {}: {err}",
			dist.join(name).display()
		))
	})
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PublishedManifest {
	format_version: u32,
	runtime_mode: String,
	client_build_id: String,
	static_public_asset_file_names: BTreeSet<String>,
	#[serde(default)]
	root_public_file_names: BTreeSet<String>,
}

pub(crate) fn promote_staged_build(
	stage: &Path,
	target: &Path,
	metadata: &ServerBuildMetadata,
) -> Result<(), BuildError> {
	let manifest_path = RelativePath::new("metadata.json").expect("literal file name");
	let assets_path = RelativePath::new("public").expect("literal directory name");
	let stage_dir = Dir::open(stage).map_err(publication_error)?;
	let source = stage_dir
		.open_dir(&assets_path)
		.map_err(publication_error)?;
	let names: BTreeSet<_> = metadata
		.static_public_asset_file_names
		.iter()
		.chain(&metadata.root_public_file_names)
		.cloned()
		.collect();

	// The verifier can inspect the staging directory. Only the verified manifest and its files may be published.
	let manifest: serde_json::Value = serde_json::from_reader(
		stage_dir
			.open_file(&manifest_path)
			.map_err(publication_error)?,
	)
	.map_err(publication_error)?;
	if manifest != serde_json::to_value(metadata).map_err(publication_error)? {
		return Err(publication_error(
			"staged metadata differs from the build output",
		));
	}
	let mut staged_names = BTreeSet::new();
	collect_staged_names(&stage.join("public"), Path::new(""), &mut staged_names)?;
	if staged_names != names {
		return Err(publication_error(
			"staged public files differ from the build manifest",
		));
	}

	match fs::symlink_metadata(target) {
		Err(err) if err.kind() == ErrorKind::NotFound => {
			return fs::rename(stage, target).map_err(|err| BuildError::io(target, err));
		}
		Ok(entry) if entry.is_dir() => {}
		Ok(_) => {
			return Err(publication_error(format!(
				"expected a build directory at {}",
				target.display()
			)));
		}
		Err(err) => return Err(BuildError::io(target, err)),
	}
	let target_dir = Dir::open(target).map_err(publication_error)?;
	let mut owned = BTreeSet::new();
	match target_dir.open_file(&manifest_path) {
		Ok(file) => {
			let old: PublishedManifest =
				serde_json::from_reader(file).map_err(publication_error)?;
			if old.format_version != BUILD_METADATA_FORMAT_VERSION
				|| old.runtime_mode != "prod"
				|| old.client_build_id.is_empty()
			{
				return Err(publication_error(
					"destination metadata does not identify a Vorma production build",
				));
			}
			owned.extend(old.static_public_asset_file_names);
			owned.extend(old.root_public_file_names);
			for name in &owned {
				validate_published_file_name(name)?;
			}
		}
		Err(err) if err.kind() == ErrorKind::NotFound => {
			if fs::read_dir(target)
				.map_err(publication_error)?
				.next()
				.is_some()
			{
				return Err(publication_error(format!(
					"nonempty directory {} has no Vorma manifest",
					target.display()
				)));
			}
			drop(target_dir);
			fs::remove_dir(target).map_err(|err| BuildError::io(target, err))?;
			return fs::rename(stage, target).map_err(|err| BuildError::io(target, err));
		}
		Err(err) => return Err(BuildError::io(target.join("metadata.json"), err)),
	}
	// Validate every unowned destination conflict before mutating `target/public`.
	let mut already_present = BTreeSet::new();
	match target_dir.open_dir(&assets_path) {
		Ok(existing_destination) => {
			for name in &names {
				if owned.contains(name) {
					continue;
				}
				let path = RelativePath::new(name).map_err(publication_error)?;
				match existing_destination.open_file(&path) {
					Ok(mut existing) => {
						let mut staged = source.open_file(&path).map_err(publication_error)?;
						if blake3::Hasher::new()
							.update_reader(&mut existing)
							.map_err(publication_error)?
							.finalize()
							!= blake3::Hasher::new()
								.update_reader(&mut staged)
								.map_err(publication_error)?
								.finalize()
						{
							return Err(publication_error(format!(
								"refusing to overwrite an unowned file: {name}"
							)));
						}
						already_present.insert(name.clone());
					}
					Err(err) if err.kind() == ErrorKind::NotFound => {}
					Err(err) => return Err(publication_error(err)),
				}
			}
		}
		Err(err) if err.kind() == ErrorKind::NotFound => {}
		Err(err) => return Err(publication_error(err)),
	}

	let dirs = CreateDirOptions {
		permissions: Permissions::PlatformDefault,
		synchronize: false,
	};
	let destination = target_dir
		.create_dir_all(&assets_path, dirs)
		.map_err(publication_error)?;
	let write = WriteOptions {
		permissions: Permissions::PlatformDefault,
		mode: WriteMode::IfChanged,
		durability: Durability::None,
	};
	let move_into_public = |name: &String| -> Result<(), BuildError> {
		if already_present.contains(name) {
			return Ok(());
		}
		let path = RelativePath::new(name).map_err(publication_error)?;
		if let Some(parent) = path
			.as_path()
			.parent()
			.filter(|p| !p.as_os_str().is_empty())
		{
			destination
				.create_dir_all(&RelativePath::new(parent).map_err(publication_error)?, dirs)
				.map_err(publication_error)?;
		}
		destination
			.move_file_atomically(
				&path,
				FileMoveSource {
					dir: &source,
					path: &path,
				},
				write,
			)
			.map_err(publication_error)?;
		Ok(())
	};

	// Move content-hashed assets first so the live manifest's files remain untouched if a move fails.
	for name in &metadata.static_public_asset_file_names {
		move_into_public(name)?;
	}
	target_dir
		.move_file_atomically(
			&manifest_path,
			FileMoveSource {
				dir: &stage_dir,
				path: &manifest_path,
			},
			write,
		)
		.map_err(publication_error)?;
	// Update unhashed root passthrough copies after `metadata.json` swaps. Vorma serves root
	// files from their hashed copies, so this avoids mutating live unhashed files on failure.
	for name in &metadata.root_public_file_names {
		move_into_public(name)?;
	}
	let public_root = target.join("public");
	for name in owned.difference(&names) {
		let path = RelativePath::new(name).map_err(publication_error)?;
		if let Err(err) = destination.remove_file(&path)
			&& err.kind() != ErrorKind::NotFound
		{
			return Err(publication_error(format!(
				"published build {}, but could not remove obsolete asset {name}: {err}",
				metadata.client_build_id
			)));
		}
		prune_empty_ancestors(&public_root, path.as_path());
	}
	Ok(())
}

fn prune_empty_ancestors(public_root: &Path, relative_file: &Path) {
	let mut cursor = relative_file.parent();
	while let Some(dir) = cursor.filter(|dir| !dir.as_os_str().is_empty()) {
		if fs::remove_dir(public_root.join(dir)).is_err() {
			break;
		}
		cursor = dir.parent();
	}
}

fn collect_staged_names(
	root: &Path,
	dir: &Path,
	out: &mut BTreeSet<String>,
) -> Result<(), BuildError> {
	for entry in fs::read_dir(root.join(dir)).map_err(publication_error)? {
		let entry = entry.map_err(publication_error)?;
		let path = dir.join(entry.file_name());
		let kind = entry.file_type().map_err(publication_error)?;
		if kind.is_dir() {
			collect_staged_names(root, &path, out)?;
		} else if kind.is_file() {
			let name = path
				.to_str()
				.ok_or_else(|| publication_error("invalid staged file name"))?;
			out.insert(name.replace(std::path::MAIN_SEPARATOR, "/"));
		} else {
			return Err(publication_error(format!(
				"unexpected staged file type at {}",
				path.display()
			)));
		}
	}
	Ok(())
}
