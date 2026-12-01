//! Native filesystem notifications wake the development build. Snapshots coalesce editor saves and reconcile missed events.

use crate::config::{ResolvedLayout, VormaBuildConfig, resolve_path};
use crate::error::BuildError;
use notify::Watcher;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FileStamp {
	len: u64,
	modified_nanos: u128,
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
	changes: tokio::sync::watch::Receiver<u64>,
	signal: tokio::sync::watch::Sender<u64>,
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
			changes,
			signal,
		})
	}

	pub(super) fn rescan(&self) {
		self.signal.send_modify(|seq| *seq = seq.wrapping_add(1));
	}

	pub(super) async fn changed(&mut self) -> Result<(), BuildError> {
		self.changes
			.changed()
			.await
			.map_err(|err| BuildError::Dev(err.to_string()))?;
		let _ = self.changes.borrow_and_update();
		Ok(())
	}

	pub(super) fn snapshot(
		&mut self,
		config: &VormaBuildConfig,
		layout: &ResolvedLayout,
		server_sources: &BTreeSet<PathBuf>,
		client_watched: &BTreeSet<PathBuf>,
		critical_css_sources: &BTreeSet<PathBuf>,
	) -> Result<BTreeMap<PathBuf, FileStamp>, BuildError> {
		let (files, dirs) = collect_watched_files_and_dirs(
			config,
			layout,
			server_sources,
			client_watched,
			critical_css_sources,
		)?;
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
		server_sources: &BTreeSet<PathBuf>,
		client_watched: &BTreeSet<PathBuf>,
		critical_css_sources: &BTreeSet<PathBuf>,
	) -> Result<(), BuildError> {
		for file in server_sources
			.iter()
			.chain(client_watched)
			.chain(critical_css_sources)
		{
			if !snapshot.contains_key(file)
				&& let Some(stamp) = read_file_stamp(file)
			{
				snapshot.insert(file.clone(), stamp);
			}
		}
		let (_files, dirs) = collect_watched_files_and_dirs(
			config,
			layout,
			server_sources,
			client_watched,
			critical_css_sources,
		)?;
		self.update_watched_dirs(dirs)?;
		Ok(())
	}

	fn update_watched_dirs(&mut self, dirs: BTreeSet<PathBuf>) -> Result<(), BuildError> {
		// Watch the closest existing parent of a missing input so that its creation wakes the loop.
		let dirs: BTreeSet<_> = dirs
			.iter()
			.filter_map(|p| p.ancestors().find(|p| p.is_dir()).map(Path::to_owned))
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
		if added {
			self.rescan();
		}
		Ok(())
	}
}

fn collect_watched_files_and_dirs(
	config: &VormaBuildConfig,
	layout: &ResolvedLayout,
	server_sources: &BTreeSet<PathBuf>,
	client_watched: &BTreeSet<PathBuf>,
	critical_css_sources: &BTreeSet<PathBuf>,
) -> Result<(BTreeMap<PathBuf, FileStamp>, BTreeSet<PathBuf>), BuildError> {
	let mut files = BTreeMap::new();
	let mut dirs = BTreeSet::new();
	for file in server_sources
		.iter()
		.chain(client_watched)
		.chain(critical_css_sources)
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
		if let Some(stamp) = read_file_stamp(file) {
			files.insert(file.clone(), stamp);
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
	for hook in &config.pre_build_hooks {
		roots.extend(
			hook.watch_paths
				.iter()
				.map(|path| resolve_path(&layout.root_dir, path)),
		);
	}
	if config
		.dev
		.as_ref()
		.is_some_and(|dev| !dev.on_change.is_empty())
	{
		roots.push(layout.root_dir.clone());
	}
	for root in roots {
		if let Some(parent) = root.parent() {
			dirs.insert(parent.to_owned());
		}
		let mut ancestors = BTreeSet::new();
		scan(&root, layout, &mut ancestors, &mut files, &mut dirs)?;
	}
	Ok((files, dirs))
}

fn scan(
	path: &Path,
	layout: &ResolvedLayout,
	ancestors: &mut BTreeSet<PathBuf>,
	files: &mut BTreeMap<PathBuf, FileStamp>,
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
	if meta.is_symlink() {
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
		if target_meta.is_dir() {
			if !ancestors.insert(canonical.clone()) {
				return Ok(());
			}
			dirs.insert(canonical.clone());
			for entry in fs::read_dir(path).map_err(|err| BuildError::io(path, err))? {
				let entry = entry.map_err(|err| BuildError::io(path, err))?;
				scan(&entry.path(), layout, ancestors, files, dirs)?;
			}
			ancestors.remove(&canonical);
		} else if target_meta.is_file() {
			if let Some(parent) = canonical.parent() {
				dirs.insert(parent.to_owned());
			}
			if let Some(stamp) = read_file_stamp(path) {
				files.insert(path.to_owned(), stamp);
			}
		}
	} else if meta.is_dir() {
		let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
		if !ancestors.insert(canonical.clone()) {
			return Ok(());
		}
		dirs.insert(path.to_owned());
		for entry in fs::read_dir(path).map_err(|err| BuildError::io(path, err))? {
			let entry = entry.map_err(|err| BuildError::io(path, err))?;
			scan(&entry.path(), layout, ancestors, files, dirs)?;
		}
		ancestors.remove(&canonical);
	} else if meta.is_file()
		&& let Some(stamp) = read_file_stamp(path)
	{
		files.insert(path.to_owned(), stamp);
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
		&& matches!(name, "node_modules" | "target" | ".git")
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
