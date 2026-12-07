//! Native filesystem notifications wake the development build. Snapshots coalesce editor saves and reconcile missed events.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use notify::Watcher;

use crate::config::{ResolvedLayout, VormaBuildConfig, resolve_path};
use crate::contract::IGNORED_WATCH_DIR_NAMES;
use crate::error::BuildError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FileStamp {
	pub(super) len: u64,
	pub(super) modified_nanos: u128,
}

fn read_file_stamp(path: &Path) -> Option<FileStamp> {
	let meta = fs::metadata(path).ok()?;
	if !meta.is_file() {
		return None;
	}
	let modified_nanos = meta
		.modified()
		.ok()
		.and_then(|t| t.duration_since(UNIX_EPOCH).ok())
		.map_or(0, |d| d.as_nanos());
	Some(FileStamp {
		len: meta.len(),
		modified_nanos,
	})
}

pub(super) struct DevWatcher {
	watcher: notify::RecommendedWatcher,
	dirs: BTreeSet<PathBuf>,
	initialized: bool,
	changes: tokio::sync::watch::Receiver<u64>,
	signal: tokio::sync::watch::Sender<u64>,
}

pub(super) struct WatchSets<'a> {
	pub(super) server_sources: &'a BTreeSet<PathBuf>,
	pub(super) fallback_server_roots: &'a BTreeSet<PathBuf>,
	pub(super) client_watched: &'a BTreeSet<PathBuf>,
	pub(super) critical_css_sources: &'a BTreeSet<PathBuf>,
}

impl DevWatcher {
	pub(super) fn new() -> Result<Self, BuildError> {
		let (signal, changes) = tokio::sync::watch::channel(0u64);
		let tx = signal.clone();
		let watcher =
			notify::recommended_watcher(move |event: notify::Result<notify::Event>| match event {
				Ok(event)
					if event.need_rescan()
						|| !matches!(event.kind, notify::EventKind::Access(_)) =>
				{
					tx.send_modify(|seq| *seq = seq.wrapping_add(1));
				}
				Err(err) => {
					eprintln!("[vorma dev] file watcher warning: {err}; reconciling via snapshot");
					tx.send_modify(|seq| *seq = seq.wrapping_add(1));
				}
				_ => {}
			})
			.map_err(|err| BuildError::Dev(err.to_string()))?;
		Ok(Self {
			watcher,
			dirs: BTreeSet::new(),
			initialized: false,
			changes,
			signal,
		})
	}

	pub(super) fn rescan(&self) {
		self.signal.send_modify(|seq| *seq = seq.wrapping_add(1));
	}

	pub(super) fn mark_seen(&mut self) {
		let _ = self.changes.borrow_and_update();
	}

	pub(super) async fn changed(&mut self) -> Result<(), BuildError> {
		self.changes
			.changed()
			.await
			.map_err(|err| BuildError::Dev(err.to_string()))?;
		self.mark_seen();
		Ok(())
	}

	pub(super) fn snapshot(
		&mut self,
		config: &VormaBuildConfig,
		layout: &ResolvedLayout,
		sets: &WatchSets<'_>,
	) -> Result<BTreeMap<PathBuf, FileStamp>, BuildError> {
		let mut files = BTreeMap::new();
		let dirs = collect_watched_entries(config, layout, sets, Some(&mut files))?;
		self.update_watched_dirs(dirs)?;
		Ok(files)
	}

	/// Updates directory watches after a build and seeds newly discovered tracked
	/// dependencies into `snapshot` without overwriting stamps of existing files
	/// so that edits made during a build remain visible on the next diff.
	pub(super) fn reconcile_post_build(
		&mut self,
		snapshot: &mut BTreeMap<PathBuf, FileStamp>,
		config: &VormaBuildConfig,
		layout: &ResolvedLayout,
		sets: &WatchSets<'_>,
	) -> Result<(), BuildError> {
		for file in sets
			.server_sources
			.iter()
			.chain(sets.client_watched)
			.chain(sets.critical_css_sources)
		{
			if !snapshot.contains_key(file)
				&& let Some(stamp) = read_file_stamp(file)
			{
				snapshot.insert(file.clone(), stamp);
			}
		}
		let mut fallback_files = BTreeMap::new();
		let mut fallback_dirs = BTreeSet::new();
		for root in sets.fallback_server_roots {
			let mut ancestors = BTreeSet::new();
			scan(
				root,
				layout,
				&mut ancestors,
				Some(&mut fallback_files),
				&mut fallback_dirs,
			)?;
		}
		for (file, stamp) in fallback_files {
			snapshot.entry(file).or_insert(stamp);
		}
		let dirs = collect_watched_entries(config, layout, sets, None)?;
		self.update_watched_dirs(dirs)?;
		Ok(())
	}

	fn update_watched_dirs(&mut self, dirs: BTreeSet<PathBuf>) -> Result<(), BuildError> {
		// Watch the closest existing canonical parent of each path so that missing
		// inputs wake on creation and aliased paths (such as `../server` vs `server`)
		// never register duplicate OS watch descriptors for the same directory.
		let dirs: BTreeSet<_> = dirs
			.iter()
			.filter_map(|p| {
				p.ancestors()
					.find(|ancestor| ancestor.is_dir())
					.map(|dir| fs::canonicalize(dir).unwrap_or_else(|_| dir.to_owned()))
			})
			.collect();
		let mut added = false;
		for dir in dirs.difference(&self.dirs) {
			self.watcher
				.watch(dir, notify::RecursiveMode::NonRecursive)
				.map_err(|err| {
					BuildError::Dev(format!("could not watch {}: {err}", dir.display()))
				})?;
			added = true;
		}
		for dir in self.dirs.difference(&dirs) {
			if let Err(err) = self.watcher.unwatch(dir)
				&& dir.exists()
				&& !matches!(err.kind, notify::ErrorKind::WatchNotFound)
			{
				return Err(BuildError::Dev(err.to_string()));
			}
		}
		self.dirs = dirs;
		if self.initialized && added {
			self.rescan();
		}
		self.initialized = true;
		Ok(())
	}
}

fn collect_watched_entries(
	config: &VormaBuildConfig,
	layout: &ResolvedLayout,
	sets: &WatchSets<'_>,
	mut files: Option<&mut BTreeMap<PathBuf, FileStamp>>,
) -> Result<BTreeSet<PathBuf>, BuildError> {
	let mut dirs = BTreeSet::new();
	for file in sets
		.server_sources
		.iter()
		.chain(sets.client_watched)
		.chain(sets.critical_css_sources)
		.chain(layout.critical_css_file.iter())
	{
		if let Some(parent) = file.parent() {
			dirs.insert(parent.to_owned());
		}
		if let Ok(canonical) = fs::canonicalize(file)
			&& canonical != *file
			&& let Some(parent) = canonical.parent()
		{
			dirs.insert(parent.to_owned());
		}
		if let Some(out) = files.as_deref_mut()
			&& let Some(stamp) = read_file_stamp(file)
		{
			out.insert(file.clone(), stamp);
		}
	}
	let mut roots = vec![
		layout.static_public_assets_src_dir.clone(),
		layout
			.entry_file
			.parent()
			.unwrap_or(&layout.root_dir)
			.to_owned(),
	];
	roots.extend(sets.fallback_server_roots.iter().cloned());
	for hook in &config.pre_build_hooks {
		roots.extend(
			hook.watch_paths
				.iter()
				.map(|path| resolve_path(&layout.root_dir, path)),
		);
	}
	if let Some(dev) = &config.dev {
		for rule in &dev.on_change {
			roots.extend(
				rule.triggers
					.iter()
					.filter(|pattern| !pattern.starts_with('!'))
					.map(|pattern| watch_root_for_pattern(&layout.root_dir, pattern)),
			);
		}
	}
	roots.sort();
	roots.dedup();
	for root in roots {
		if let Some(parent) = root.parent() {
			dirs.insert(parent.to_owned());
		}
		let mut ancestors = BTreeSet::new();
		scan(
			&root,
			layout,
			&mut ancestors,
			files.as_deref_mut(),
			&mut dirs,
		)?;
	}
	Ok(dirs)
}

/// A glob can match any descendant of its literal directory prefix.
fn watch_root_for_pattern(root: &Path, pattern: &str) -> PathBuf {
	let mut prefix = root.to_owned();
	for part in pattern.trim_start_matches("./").split('/') {
		if IGNORED_WATCH_DIR_NAMES.contains(&part) {
			prefix.push(part);
			break;
		}
		if part.is_empty()
			|| part == "."
			|| part == ".."
			|| !part.bytes().all(|byte| {
				byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b' ')
			}) {
			break;
		}
		prefix.push(part);
	}
	prefix
}

fn scan(
	path: &Path,
	layout: &ResolvedLayout,
	ancestors: &mut BTreeSet<PathBuf>,
	mut files: Option<&mut BTreeMap<PathBuf, FileStamp>>,
	dirs: &mut BTreeSet<PathBuf>,
) -> Result<(), BuildError> {
	if is_ignored_watch_path(path, layout) {
		return Ok(());
	}
	let meta = match fs::symlink_metadata(path) {
		Ok(meta) => meta,
		Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
		Err(err) => return Err(BuildError::io(path, err)),
	};
	let (target_meta, watch_dir, canonical_opt) = if meta.is_symlink() {
		let canonical = match fs::canonicalize(path) {
			Ok(canonical) => canonical,
			Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
			Err(err) => return Err(BuildError::io(path, err)),
		};
		let target_meta = match fs::metadata(&canonical) {
			Ok(meta) => meta,
			Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
			Err(err) => return Err(BuildError::io(path, err)),
		};
		(target_meta, canonical.clone(), Some(canonical))
	} else {
		(meta, path.to_owned(), None)
	};

	if target_meta.is_dir() {
		let canonical = canonical_opt
			.unwrap_or_else(|| fs::canonicalize(path).unwrap_or_else(|_| path.to_owned()));
		if !ancestors.insert(canonical.clone()) {
			return Ok(());
		}
		dirs.insert(watch_dir);
		for entry in fs::read_dir(path).map_err(|err| BuildError::io(path, err))? {
			let entry = entry.map_err(|err| BuildError::io(path, err))?;
			scan(&entry.path(), layout, ancestors, files.as_deref_mut(), dirs)?;
		}
		ancestors.remove(&canonical);
	} else if target_meta.is_file() {
		if let Some(canonical) = canonical_opt
			&& let Some(parent) = canonical.parent()
		{
			dirs.insert(parent.to_owned());
		}
		if let Some(out) = files
			&& let Some(stamp) = read_file_stamp(path)
		{
			out.insert(path.to_owned(), stamp);
		}
	}
	Ok(())
}

fn is_ignored_watch_path(path: &Path, layout: &ResolvedLayout) -> bool {
	if path.starts_with(&layout.dist_dir)
		|| path == layout.ts_gen_out_file
		|| path == crate::tsgen::ambient_types_path(&layout.ts_gen_out_file)
	{
		return true;
	}
	if let Some(name) = path.file_name().and_then(|s| s.to_str())
		&& IGNORED_WATCH_DIR_NAMES.contains(&name)
	{
		return true;
	}
	false
}

pub(super) fn diff_snapshots(
	before: &BTreeMap<PathBuf, FileStamp>,
	after: &BTreeMap<PathBuf, FileStamp>,
) -> Vec<PathBuf> {
	let mut changed = Vec::new();
	for (path, stamp) in after {
		if before.get(path) != Some(stamp) {
			changed.push(path.clone());
		}
	}
	for path in before.keys() {
		if !after.contains_key(path) {
			changed.push(path.clone());
		}
	}
	changed
}
