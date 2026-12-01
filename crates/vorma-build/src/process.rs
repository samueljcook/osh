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
use tokio::io::{AsyncBufReadExt, BufReader};

use crate::config::{CommandHook, resolve_path};
use crate::error::BuildError;

/// Grace period before escalating `SIGTERM` to `SIGKILL` for supervised process groups.
const SHUTDOWN_GRACE_PERIOD: Duration = Duration::from_secs(2);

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

	let mut executable: Option<PathBuf> = None;
	let mut lines = BufReader::new(stdout).lines();
	while let Some(line) = lines.next_line().await.map_err(|err| BuildError::Command {
		command: cmd.join(" "),
		message: format!("failed to read cargo build output: {err}"),
	})? {
		let Ok(json) = serde_json::from_str::<serde_json::Value>(&line) else {
			continue;
		};
		if json.get("reason").and_then(|v| v.as_str()) != Some("compiler-artifact") {
			continue;
		}
		let matches_bin = json
			.get("target")
			.and_then(|t| t.get("name"))
			.and_then(|v| v.as_str())
			== Some(cargo_bin);
		if matches_bin && let Some(exe) = json.get("executable").and_then(|v| v.as_str()) {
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
	let mut cursor = manifest_file.parent();
	while let Some(dir) = cursor {
		let lock = dir.join("Cargo.lock");
		let toml = dir.join("Cargo.toml");
		if lock.is_file() {
			files.insert(lock);
			if toml.is_file() {
				files.insert(toml);
			}
			break;
		}
		cursor = dir.parent();
	}
	Ok(files)
}

fn parse_depfile(text: &str) -> Option<Vec<String>> {
	let unfolded = text.replace("\\\r\n", " ").replace("\\\n", " ");
	let rule = unfolded
		.lines()
		.map(str::trim)
		.find(|line| !line.is_empty() && !line.starts_with('#'))?;

	// Find the first unescaped `:` followed by whitespace or end of line.
	let bytes = rule.as_bytes();
	let mut colon_idx = None;
	for idx in 0..bytes.len() {
		if bytes[idx] == b':' {
			let escaped = idx > 0 && bytes[idx - 1] == b'\\';
			let next_ws = idx + 1 == bytes.len() || bytes[idx + 1].is_ascii_whitespace();
			if !escaped && next_ws {
				colon_idx = Some(idx);
				break;
			}
		}
	}
	let colon = colon_idx?;
	let prereqs = &rule[colon + 1..];

	let mut files = Vec::new();
	let mut current = String::new();
	let mut chars = prereqs.chars().peekable();
	while let Some(ch) = chars.next() {
		if ch == '\\' && chars.peek() == Some(&' ') {
			current.push(' ');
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
	Some(files)
}
