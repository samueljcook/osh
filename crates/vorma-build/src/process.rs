//! Supervised process execution, Cargo builds, and Cargo `.d` depfile parsing.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use primitives_rs::processes::child_processes::{
	ChildProcess, ChildProcessOptions, ChildProcessStdio, ProcessCmd, ProcessEnvironment,
	TerminationOptions, TerminationScope,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

use crate::config::{CommandHook, resolve_path};
use crate::error::BuildError;

/// Grace period before escalating `SIGTERM` to `SIGKILL` for supervised process groups.
const SHUTDOWN_GRACE_PERIOD: Duration = Duration::from_secs(2);

/// Replaces every argument equal to `placeholder` with `value`, or appends
/// `value` as the final argument when `placeholder` does not appear in `cmd`.
pub(crate) fn substitute_or_append_arg(
	cmd: &[String],
	placeholder: &str,
	value: &str,
) -> Vec<String> {
	let mut resolved = Vec::with_capacity(cmd.len() + 1);
	let mut substituted = false;
	for arg in cmd {
		if arg == placeholder {
			resolved.push(value.to_owned());
			substituted = true;
		} else {
			resolved.push(arg.clone());
		}
	}
	if !substituted {
		resolved.push(value.to_owned());
	}
	resolved
}

/// Spawns a child process in its own Unix process group (when on Unix) so that
/// terminating it also terminates all descendants.
pub(crate) fn spawn_in_process_group(
	cmd: &[String],
	cwd: &Path,
	env: &BTreeMap<String, String>,
	capture_stdout: bool,
) -> Result<ChildProcess, BuildError> {
	if cmd.is_empty() || cmd[0].is_empty() {
		return Err(BuildError::Command {
			command: String::new(),
			message: "command executable must not be empty".to_owned(),
		});
	}
	ChildProcess::spawn(
		&ProcessCmd {
			program: (&cmd[0]).into(),
			args: cmd[1..].iter().map(Into::into).collect(),
			current_dir: Some(cwd.to_owned()),
			environment: ProcessEnvironment::Inherit {
				remove: Vec::new(),
				set: env
					.iter()
					.map(|(key, value)| (key.into(), value.into()))
					.collect(),
			},
		},
		ChildProcessStdio {
			stdin: Stdio::null(),
			stdout: if capture_stdout {
				Stdio::piped()
			} else {
				Stdio::inherit()
			},
			stderr: Stdio::inherit(),
		},
		ChildProcessOptions {
			termination_scope: TerminationScope::ProcessGroup,
			termination: TerminationOptions {
				grace_period: SHUTDOWN_GRACE_PERIOD,
				reap_timeout: SHUTDOWN_GRACE_PERIOD,
			},
		},
	)
	.map_err(|err| BuildError::Command {
		command: cmd.join(" "),
		message: format!("failed to spawn process: {err}"),
	})
}

/// Runs a command to completion inside a supervised process group and fails on non-zero exit.
pub(crate) async fn run_supervised_command(
	cmd: &[String],
	cwd: &Path,
	env: &BTreeMap<String, String>,
) -> Result<(), BuildError> {
	let child = spawn_in_process_group(cmd, cwd, env, false)?;
	let status = child
		.wait_for_completion()
		.await
		.map_err(|err| BuildError::Command {
			command: cmd.join(" "),
			message: format!("failed while waiting for process: {err}"),
		})?;
	if !status.success() {
		return Err(BuildError::Command {
			command: cmd.join(" "),
			message: format!("exited with status {status}"),
		});
	}
	Ok(())
}

/// Executes all configured [`CommandHook`] commands sequentially before bundling.
pub(crate) async fn run_pre_build_hooks(
	hooks: &[CommandHook],
	root_dir: &Path,
) -> Result<(), BuildError> {
	for hook in hooks {
		let cwd = hook
			.cwd
			.as_ref()
			.map_or_else(|| root_dir.to_path_buf(), |dir| resolve_path(root_dir, dir));
		run_supervised_command(&hook.cmd, &cwd, &hook.env).await?;
	}
	Ok(())
}

/// Builds a Cargo binary target and returns the compiled executable path reported
/// by `cargo build --message-format=json-render-diagnostics`.
pub(crate) async fn cargo_build_binary(
	manifest_file: &Path,
	cargo_bin: &str,
	cargo_args: &[String],
	cwd: &Path,
) -> Result<PathBuf, BuildError> {
	let mut cmd = vec![
		"cargo".to_owned(),
		"build".to_owned(),
		"--manifest-path".to_owned(),
		manifest_file.to_string_lossy().into_owned(),
		"--bin".to_owned(),
		cargo_bin.to_owned(),
		"--message-format=json-render-diagnostics".to_owned(),
	];
	cmd.extend(cargo_args.iter().cloned());

	let mut child = spawn_in_process_group(&cmd, cwd, &BTreeMap::new(), true)?;
	let stdout = child.take_stdout().ok_or_else(|| BuildError::Command {
		command: cmd.join(" "),
		message: "missing captured stdout from cargo build".to_owned(),
	})?;

	#[derive(serde::Deserialize)]
	struct CargoArtifactMessage {
		reason: String,
		#[serde(default)]
		target: Option<CargoArtifactTarget>,
		#[serde(default)]
		executable: Option<String>,
	}

	#[derive(serde::Deserialize)]
	struct CargoArtifactTarget {
		name: String,
	}

	let mut executable: Option<PathBuf> = None;
	let mut lines = BufReader::new(stdout).lines();
	while let Some(line) = lines.next_line().await.map_err(|err| BuildError::Command {
		command: cmd.join(" "),
		message: format!("failed to read cargo build output: {err}"),
	})? {
		let Ok(msg) = serde_json::from_str::<CargoArtifactMessage>(&line) else {
			continue;
		};
		if msg.reason != "compiler-artifact" {
			continue;
		}
		if msg.target.as_ref().map(|target| target.name.as_str()) == Some(cargo_bin)
			&& let Some(exe) = msg.executable
		{
			executable = Some(PathBuf::from(exe));
		}
	}

	let status = child
		.wait_for_completion()
		.await
		.map_err(|err| BuildError::Command {
			command: cmd.join(" "),
			message: format!("failed waiting for cargo build: {err}"),
		})?;
	if !status.success() {
		return Err(BuildError::Command {
			command: cmd.join(" "),
			message: format!("cargo build exited with status {status}"),
		});
	}

	executable.ok_or_else(|| BuildError::Command {
		command: cmd.join(" "),
		message: format!("cargo build did not produce an executable for bin {cargo_bin:?}"),
	})
}

/// Reads Cargo's Makefile-syntax `.d` depfile beside `executable` plus the
/// Cargo manifest and lockfile so `dev` rebuilds whenever any tracked Rust input changes.
pub(crate) fn read_server_source_files(
	executable: &Path,
	manifest_file: &Path,
) -> Result<BTreeSet<PathBuf>, BuildError> {
	let stem = executable
		.file_stem()
		.and_then(|s| s.to_str())
		.ok_or_else(|| {
			BuildError::Dev(format!(
				"compiled executable path has no file stem: {}",
				executable.display()
			))
		})?;
	let dep_file = executable.with_file_name(format!("{stem}.d"));
	let text = fs::read_to_string(&dep_file).map_err(|err| {
		BuildError::Dev(format!(
			"could not read Cargo dependency file {}: {err}",
			dep_file.display()
		))
	})?;
	let prerequisites = parse_depfile(&text).ok_or_else(|| {
		BuildError::Dev(format!(
			"Cargo dependency file {} contains no dependency rule",
			dep_file.display()
		))
	})?;

	let mut files = BTreeSet::new();
	for path_str in prerequisites {
		let path = PathBuf::from(path_str);
		if path.exists() {
			files.insert(path);
		}
	}
	if manifest_file.exists() {
		files.insert(manifest_file.to_path_buf());
	}
	// Walk upward from manifest_file to find the workspace Cargo.toml / Cargo.lock if present.
	collect_ancestor_cargo_manifests(manifest_file, &mut files);
	Ok(files)
}

fn collect_ancestor_cargo_manifests(manifest_file: &Path, out: &mut BTreeSet<PathBuf>) {
	let mut cursor = manifest_file.parent();
	while let Some(dir) = cursor {
		let lock = dir.join("Cargo.lock");
		let toml = dir.join("Cargo.toml");
		if lock.is_file() {
			out.insert(lock);
			if toml.is_file() {
				out.insert(toml);
			}
			break;
		}
		cursor = dir.parent();
	}
}

/// Discovers local Cargo package directories (including path dependencies outside
/// the application directory) and workspace manifests so `vorma dev` can watch
/// server inputs and recover when the initial `cargo build` fails before a `.d`
/// depfile exists.
pub(crate) async fn discover_fallback_server_watch_roots(
	manifest_file: &Path,
	cargo_args: &[String],
	cwd: &Path,
) -> BTreeSet<PathBuf> {
	let mut roots = BTreeSet::new();
	if let Some(parent) = manifest_file.parent() {
		roots.insert(parent.to_path_buf());
	}
	roots.insert(manifest_file.to_path_buf());
	collect_ancestor_cargo_manifests(manifest_file, &mut roots);

	if let Some(discovered) = read_cargo_metadata_local_roots(manifest_file, cargo_args, cwd).await
	{
		roots.extend(discovered);
	}
	roots
}

async fn read_cargo_metadata_local_roots(
	manifest_file: &Path,
	cargo_args: &[String],
	cwd: &Path,
) -> Option<BTreeSet<PathBuf>> {
	let mut args = vec![
		"metadata".into(),
		"--format-version=1".into(),
		"--manifest-path".into(),
		manifest_file.as_os_str().to_os_string(),
	];
	for flag in ["--offline", "--frozen", "--locked"] {
		if cargo_args.iter().any(|arg| arg == flag) {
			args.push(flag.into());
		}
	}
	let mut child = ChildProcess::spawn(
		&ProcessCmd {
			program: "cargo".into(),
			args,
			current_dir: Some(cwd.to_owned()),
			environment: ProcessEnvironment::Inherit {
				remove: Vec::new(),
				set: BTreeMap::new(),
			},
		},
		ChildProcessStdio {
			stdin: Stdio::null(),
			stdout: Stdio::piped(),
			stderr: Stdio::null(),
		},
		ChildProcessOptions {
			termination_scope: TerminationScope::ProcessGroup,
			termination: TerminationOptions {
				grace_period: SHUTDOWN_GRACE_PERIOD,
				reap_timeout: SHUTDOWN_GRACE_PERIOD,
			},
		},
	)
	.ok()?;

	let mut stdout = child.take_stdout()?;
	let mut raw = String::new();
	let read_ok = stdout.read_to_string(&mut raw).await.is_ok();
	let status = child.wait_for_completion().await.ok()?;
	if !read_ok || !status.success() {
		return None;
	}

	#[derive(serde::Deserialize)]
	struct CargoMetadataDoc {
		workspace_root: PathBuf,
		packages: Vec<CargoMetadataPackage>,
		resolve: CargoMetadataResolve,
	}

	#[derive(serde::Deserialize)]
	struct CargoMetadataPackage {
		id: String,
		manifest_path: PathBuf,
		source: Option<String>,
	}

	#[derive(serde::Deserialize)]
	struct CargoMetadataResolve {
		root: Option<String>,
		nodes: Vec<CargoMetadataNode>,
	}

	#[derive(serde::Deserialize)]
	struct CargoMetadataNode {
		id: String,
		deps: Vec<CargoMetadataDep>,
	}

	#[derive(serde::Deserialize)]
	struct CargoMetadataDep {
		pkg: String,
		dep_kinds: Vec<CargoMetadataDepKind>,
	}

	#[derive(serde::Deserialize)]
	struct CargoMetadataDepKind {
		kind: Option<String>,
	}

	let doc: CargoMetadataDoc = serde_json::from_str(&raw).ok()?;
	let mut roots = BTreeSet::new();
	let workspace_toml = doc.workspace_root.join("Cargo.toml");
	if workspace_toml.exists() {
		roots.insert(workspace_toml);
	}
	let workspace_lock = doc.workspace_root.join("Cargo.lock");
	if workspace_lock.exists() {
		roots.insert(workspace_lock);
	}

	if let Some(root_id) = doc.resolve.root {
		let nodes: BTreeMap<&str, &CargoMetadataNode> = doc
			.resolve
			.nodes
			.iter()
			.map(|node| (node.id.as_str(), node))
			.collect();
		let mut reached = BTreeSet::new();
		let mut stack = vec![root_id.as_str()];
		while let Some(id) = stack.pop() {
			if !reached.insert(id) {
				continue;
			}
			if let Some(node) = nodes.get(id) {
				for dep in &node.deps {
					if dep
						.dep_kinds
						.iter()
						.any(|kind| kind.kind.as_deref() != Some("dev"))
					{
						stack.push(dep.pkg.as_str());
					}
				}
			}
		}
		for pkg in &doc.packages {
			if pkg.source.is_none()
				&& reached.contains(pkg.id.as_str())
				&& let Some(dir) = pkg.manifest_path.parent()
			{
				roots.insert(dir.to_path_buf());
			}
		}
	}

	Some(roots)
}

fn find_rule_separator(rule: &str) -> Option<usize> {
	let bytes = rule.as_bytes();
	for (idx, &byte) in bytes.iter().enumerate() {
		if byte != b':' {
			continue;
		}
		let preceding_backslashes = bytes[..idx]
			.iter()
			.rev()
			.take_while(|&&b| b == b'\\')
			.count();
		let next_is_ws = idx + 1 == bytes.len() || bytes[idx + 1].is_ascii_whitespace();
		if preceding_backslashes % 2 == 0 && next_is_ws {
			return Some(idx);
		}
	}
	None
}

fn parse_depfile(text: &str) -> Option<Vec<String>> {
	let unfolded = text.replace("\\\r\n", " ").replace("\\\n", " ");
	let mut found_rule = false;
	let mut files = Vec::new();
	for rule in unfolded
		.lines()
		.map(str::trim)
		.filter(|line| !line.is_empty() && !line.starts_with('#'))
	{
		let Some(colon) = find_rule_separator(rule) else {
			continue;
		};
		found_rule = true;
		let prereqs = &rule[colon + 1..];
		let mut current = String::new();
		let mut chars = prereqs.chars().peekable();
		while let Some(ch) = chars.next() {
			if ch == '\\'
				&& let Some(&next @ (' ' | '#' | '\\')) = chars.peek()
			{
				current.push(next);
				chars.next();
			} else if ch == ' ' || ch == '\t' {
				if !current.is_empty() {
					files.push(std::mem::take(&mut current));
				}
			} else {
				current.push(ch);
			}
		}
		if !current.is_empty() {
			files.push(current);
		}
	}
	found_rule.then_some(files)
}
