//! Pure-Rust development orchestrator: Cargo server supervision, fast Rolldown
//! rebuilds, portable file watching, and loopback SSE live updates.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::net::{SocketAddr, TcpListener as StdTcpListener};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant};

mod browser;
mod watch;
use watch::DevWatcher;

use primitives_rs::processes::child_processes::{
	ChildProcess, LoopbackHttpProbe, ReadinessOptions, wait_for_readiness,
};
use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::broadcast;
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};

use crate::build::run_build_into_dirs;
use crate::config::{
	BuildMode, DevAction, DevConfig, DevOnChangeRule, ResolvedLayout, VormaBuildConfig,
	resolve_path,
};
use crate::contract::{parse_contract_json, read_contract_via_command};
use crate::css::bundle_critical_css;
use crate::error::BuildError;
use crate::metadata::{
	DevCspMetadata, DevMetadataExtras, ServerBuildMetadata, write_metadata_atomically,
};
use crate::process::{
	cargo_build_binary, read_server_source_files, run_pre_build_hooks, spawn_in_process_group,
};
use crate::public_assets::collect_and_publish_static_public_assets;

const DEV_DIST_DIR_ENV_VAR: &str = "VORMA_DIST_DIR";
const DEV_PROCESS_ENV_VAR: &str = "__VORMA_IS_DEV";
const DEV_SERVER_PORT_ENV_VAR: &str = "PORT";
const DEV_READINESS_PATH: &str = "/.vorma/healthz";
const DEV_EVENTS_PATH: &str = "/.vorma/events";
const WATCH_BATCH_INTERVAL: Duration = Duration::from_millis(50);
const HEALTH_POLL_INTERVAL: Duration = Duration::from_millis(40);
const HEALTH_TIMEOUT: Duration = Duration::from_secs(30);

/// Explicit lifecycle state machine for the supervised Rust application server.
enum DevProcessState {
	/// No application server process is running.
	Idle,
	/// Application server is running and answered `/.vorma/healthz` with HTTP 200.
	Ready { child: ChildProcess },
}

impl DevProcessState {
	async fn stop(&mut self) -> Result<(), BuildError> {
		if let Self::Ready { child } = std::mem::replace(self, Self::Idle) {
			child
				.terminate()
				.await
				.map_err(|err| BuildError::Dev(err.to_string()))?;
		}
		Ok(())
	}
}

/// Messages broadcast over Server-Sent Events (SSE) to connected development browsers.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
enum DevEvent {
	Rebuilding,
	Reload,
	Revalidate,
	Css,
	CssLinks { replacements: Vec<(String, String)> },
	Error { msg: String },
	Ready,
}

/// Runs the pure-Rust Vorma development loop until `Ctrl+C` (SIGINT) or SIGTERM.
///
/// Compiles and supervises the Rust application server, bundles client modules
/// into `<dist_dir>/dev` without minification, serves a loopback SSE live
/// update stream, and watches client files, static public assets, Cargo
/// dependency files, pre-build hooks, and custom `dev.on_change` rules.
pub async fn dev(config: &VormaBuildConfig) -> Result<(), BuildError> {
	let dev_cfg = config.dev.as_ref().ok_or_else(|| {
		BuildError::InvalidConfig("dev configuration is required to run vorma dev".to_owned())
	})?;
	let layout = config.resolve_layout(BuildMode::Dev)?;
	fs::create_dir_all(&layout.public_dir)
		.map_err(|err| BuildError::io(&layout.public_dir, err))?;

	let _lock = crate::publication::lock_output(&layout.dist_dir, ".vorma-dev.lock")?;
	let shutdown_token = CancellationToken::new();
	let _shutdown_watcher = AbortOnDropHandle::new(tokio::spawn({
		let token = shutdown_token.clone();
		async move {
			shutdown_signal().await;
			token.cancel();
		}
	}));

	let app_port = Arc::new(AtomicU16::new(0));
	let (events_origin, event_tx, sse_task) =
		start_dev_events_server(Arc::clone(&app_port)).await?;
	let dev_extras = build_dev_metadata_extras(&events_origin);

	let manifest_file = resolve_path(&layout.root_dir, &dev_cfg.server.cargo_manifest_file);
	run_pre_build_hooks(&config.pre_build_hooks, &layout.root_dir).await?;

	let mut executable = cargo_build_binary(
		&manifest_file,
		&dev_cfg.server.cargo_bin,
		&dev_cfg.server.cargo_args,
		&layout.root_dir,
	)
	.await?;
	let mut server_sources = read_server_source_files(&executable, &manifest_file)?;
	let mut contract = read_contract_from_executable(
		&executable,
		&dev_cfg.server.export_contract_args,
		&layout.root_dir,
		&dev_cfg.server.env,
	)
	.await?;

	let mut build_pass = run_build_into_dirs(
		config,
		&layout,
		&contract,
		BuildMode::Dev,
		&layout.build_dir,
		&layout.public_dir,
		&layout.metadata_path,
		dev_extras.clone(),
		Instant::now(),
	)
	.await?;

	let mut watcher = DevWatcher::new()?;
	let mut snapshot = watcher.snapshot(
		config,
		&layout,
		&server_sources,
		&build_pass.watched_files,
		&build_pass.critical_css_sources,
	)?;
	let port = select_free_port(dev_cfg.server.preferred_port)?;
	app_port.store(port, Ordering::Release);
	let mut process_state = DevProcessState::Idle;
	start_and_await_server(
		&mut process_state,
		&executable,
		dev_cfg,
		&layout,
		port,
		&build_pass.metadata.client_build_id,
		&shutdown_token,
	)
	.await?;

	println!("Vorma development: http://127.0.0.1:{port}");
	eprintln!(
		"[vorma dev] ready at http://127.0.0.1:{port} (build {}, {} views, {} ms)",
		build_pass.summary.client_build_id,
		build_pass.summary.view_count,
		build_pass.summary.duration_millis,
	);
	let _ = event_tx.send(DevEvent::Ready);

	let result = loop {
		tokio::select! {
			_ = shutdown_token.cancelled() => break Ok(()),
			exit = async {
				match &process_state {
					DevProcessState::Ready { child } => child.wait_for_completion().await,
					DevProcessState::Idle => std::future::pending().await,
				}
			} => {
				let status = exit.map_err(|err| BuildError::Dev(err.to_string()))?;
				let msg = format!("development server exited unexpectedly ({status})");
				eprintln!("[vorma dev] {msg}");
				let _ = event_tx.send(DevEvent::Error { msg });
				process_state = DevProcessState::Idle;
				continue;
			}
			changed = watcher.changed() => changed?,
		}
		tokio::time::sleep(WATCH_BATCH_INTERVAL).await;
		let next_snapshot = watcher.snapshot(
			config,
			&layout,
			&server_sources,
			&build_pass.watched_files,
			&build_pass.critical_css_sources,
		)?;
		let changed_paths = watch::diff_snapshots(&snapshot, &next_snapshot);
		if changed_paths.is_empty() {
			continue;
		}
		snapshot = next_snapshot;

		let classification = classify_changes(
			&changed_paths,
			config,
			dev_cfg,
			&layout,
			&server_sources,
			&build_pass.watched_files,
			&build_pass.critical_css_sources,
		);

		if !classification.has_work() {
			continue;
		}

		// Fast path: only `critical.css` or its `@import`ed stylesheets changed.
		if classification.only_critical_css() {
			match rebuild_critical_css_only(&layout, &mut build_pass.metadata) {
				Ok(sources) => {
					build_pass.critical_css_sources = sources;
					watcher.reconcile_post_build(
						&mut snapshot,
						config,
						&layout,
						&server_sources,
						&build_pass.watched_files,
						&build_pass.critical_css_sources,
					)?;
					let _ = event_tx.send(DevEvent::Css);
				}
				Err(err) => {
					eprintln!("[vorma dev] critical CSS rebuild failed: {err}");
					let _ = event_tx.send(DevEvent::Error {
						msg: err.to_string(),
					});
				}
			}
			continue;
		}

		// Fast path: only `on_change` requested client data revalidation.
		if classification.only_revalidate() {
			let _ = event_tx.send(DevEvent::Revalidate);
			continue;
		}

		let _ = event_tx.send(DevEvent::Rebuilding);

		if classification.run_hooks {
			if let Err(err) = run_pre_build_hooks(&config.pre_build_hooks, &layout.root_dir).await {
				eprintln!("[vorma dev] pre-build hook failed: {err}");
				let _ = event_tx.send(DevEvent::Error {
					msg: err.to_string(),
				});
				continue;
			}
			// Absorb files written by pre-build hooks before bundling so hook outputs
			// do not retrigger another rebuild or infinite loop, while keeping pre-hook
			// server source stamps whenever the server is not being rebuilt in this pass.
			let mut post_hook_snapshot = watcher.snapshot(
				config,
				&layout,
				&server_sources,
				&build_pass.watched_files,
				&build_pass.critical_css_sources,
			)?;
			if !classification.rebuild_server {
				for source in &server_sources {
					if let Some(previous_stamp) = snapshot.get(source) {
						post_hook_snapshot.insert(source.clone(), previous_stamp.clone());
					} else {
						post_hook_snapshot.remove(source);
					}
				}
			}
			snapshot = post_hook_snapshot;
		}

		let mut declarations_changed = false;
		if classification.rebuild_server {
			match cargo_build_binary(
				&manifest_file,
				&dev_cfg.server.cargo_bin,
				&dev_cfg.server.cargo_args,
				&layout.root_dir,
			)
			.await
			{
				Ok(new_exe) => {
					executable = new_exe;
					if let Ok(new_sources) = read_server_source_files(&executable, &manifest_file) {
						server_sources = new_sources;
					}
					match read_contract_from_executable(
						&executable,
						&dev_cfg.server.export_contract_args,
						&layout.root_dir,
						&dev_cfg.server.env,
					)
					.await
					{
						Ok(new_contract) => {
							declarations_changed =
								new_contract.declarations_hash != contract.declarations_hash;
							contract = new_contract;
						}
						Err(err) => {
							eprintln!("[vorma dev] contract read failed: {err}");
							let _ = event_tx.send(DevEvent::Error {
								msg: err.to_string(),
							});
							continue;
						}
					}
				}
				Err(err) => {
					eprintln!("[vorma dev] cargo build failed: {err}");
					let _ = event_tx.send(DevEvent::Error {
						msg: err.to_string(),
					});
					continue;
				}
			}
		}

		let mut css_link_replacements: Option<Vec<(String, String)>> = None;
		if classification.rebuild_client || declarations_changed {
			let previous_metadata = build_pass.metadata.clone();
			match run_build_into_dirs(
				config,
				&layout,
				&contract,
				BuildMode::Dev,
				&layout.build_dir,
				&layout.public_dir,
				&layout.metadata_path,
				dev_extras.clone(),
				Instant::now(),
			)
			.await
			{
				Ok(new_pass) => {
					eprintln!(
						"[vorma dev] rebuilt client ({}, {} ms)",
						new_pass.summary.client_build_id, new_pass.summary.duration_millis
					);
					if classification.only_plain_css() && !declarations_changed {
						css_link_replacements =
							compute_css_link_replacements(&previous_metadata, &new_pass.metadata);
					}
					build_pass = new_pass;
				}
				Err(err) => {
					eprintln!("[vorma dev] client rebuild failed: {err}");
					let _ = event_tx.send(DevEvent::Error {
						msg: err.to_string(),
					});
					continue;
				}
			}
		}

		if classification.rebuild_server || classification.restart_server {
			process_state.stop().await?;
			if let Err(err) = start_and_await_server(
				&mut process_state,
				&executable,
				dev_cfg,
				&layout,
				port,
				&build_pass.metadata.client_build_id,
				&shutdown_token,
			)
			.await
			{
				if shutdown_token.is_cancelled() {
					break Ok(());
				}
				eprintln!("[vorma dev] server restart failed: {err}");
				let _ = event_tx.send(DevEvent::Error {
					msg: err.to_string(),
				});
				continue;
			}
			eprintln!("[vorma dev] server restarted on http://127.0.0.1:{port}");
		}

		// Reconcile changed dependency lists without consuming edits made during the build.
		watcher.reconcile_post_build(
			&mut snapshot,
			config,
			&layout,
			&server_sources,
			&build_pass.watched_files,
			&build_pass.critical_css_sources,
		)?;

		if let Some(replacements) = css_link_replacements
			&& !replacements.is_empty()
		{
			let _ = event_tx.send(DevEvent::CssLinks { replacements });
		} else if classification.reload_browser
			|| classification.rebuild_client
			|| classification.rebuild_server
			|| classification.restart_server
		{
			let _ = event_tx.send(DevEvent::Reload);
		} else if classification.revalidate_client {
			let _ = event_tx.send(DevEvent::Revalidate);
		} else {
			let _ = event_tx.send(DevEvent::Ready);
		}
	};

	process_state.stop().await?;
	sse_task.abort();
	result
}

async fn read_contract_from_executable(
	executable: &Path,
	export_contract_args: &[String],
	cwd: &Path,
	extra_env: &BTreeMap<String, String>,
) -> Result<crate::contract::DeclarationContractFile, BuildError> {
	let mut cmd = Vec::with_capacity(1 + export_contract_args.len());
	cmd.push(executable.to_string_lossy().into_owned());
	if export_contract_args.is_empty() {
		cmd.push("--export-contract".to_owned());
	} else {
		cmd.extend(export_contract_args.iter().cloned());
	}
	let raw = read_contract_via_command(&cmd, cwd, extra_env).await?;
	parse_contract_json(&raw)
}

async fn start_and_await_server(
	state: &mut DevProcessState,
	executable: &Path,
	dev_cfg: &DevConfig,
	layout: &ResolvedLayout,
	port: u16,
	expected_build: &str,
	cancel: &CancellationToken,
) -> Result<(), BuildError> {
	state.stop().await?;
	let mut cmd = Vec::with_capacity(1 + dev_cfg.server.bin_args.len());
	cmd.push(executable.to_string_lossy().into_owned());
	cmd.extend(dev_cfg.server.bin_args.iter().cloned());

	let mut env = dev_cfg.server.env.clone();
	env.insert(DEV_PROCESS_ENV_VAR.to_owned(), "1".to_owned());
	env.insert(
		DEV_DIST_DIR_ENV_VAR.to_owned(),
		layout.dist_dir.to_string_lossy().into_owned(),
	);
	env.insert(DEV_SERVER_PORT_ENV_VAR.to_owned(), port.to_string());

	let probe = LoopbackHttpProbe::new(([127, 0, 0, 1], port).into(), DEV_READINESS_PATH)
		.map_err(|err| BuildError::Dev(err.to_string()))?;
	let child = spawn_in_process_group(&cmd, &layout.root_dir, &env, false)?;
	let ready = wait_for_readiness(
		&child,
		ReadinessOptions {
			timeout: HEALTH_TIMEOUT,
			poll_interval: HEALTH_POLL_INTERVAL,
			probe_timeout: Duration::from_secs(1),
		},
		cancel,
		|| {
			probe.probe_with(|status, headers| {
				status.as_u16() == 200
					&& headers
						.get("x-vorma-client-build-id")
						.is_some_and(|id| id.as_bytes() == expected_build.as_bytes())
			})
		},
	)
	.await;
	if let Err(err) = ready {
		child
			.terminate()
			.await
			.map_err(|err| BuildError::Dev(err.to_string()))?;
		return Err(BuildError::Dev(format!(
			"waiting for build {expected_build} on 127.0.0.1:{port}{DEV_READINESS_PATH}: {err}"
		)));
	}
	*state = DevProcessState::Ready { child };
	Ok(())
}

fn select_free_port(preferred: u16) -> Result<u16, BuildError> {
	let start = if preferred == 0 { 8080 } else { preferred };
	for offset in 0..100u16 {
		let candidate = start.saturating_add(offset);
		if StdTcpListener::bind(("127.0.0.1", candidate)).is_ok() {
			return Ok(candidate);
		}
	}
	let listener = StdTcpListener::bind(("127.0.0.1", 0))
		.map_err(|err| BuildError::Dev(format!("could not allocate local port: {err}")))?;
	let port = listener
		.local_addr()
		.map_err(|err| BuildError::Dev(format!("could not read local port: {err}")))?
		.port();
	Ok(port)
}

/// Starts a loopback HTTP Server-Sent Events (SSE) server delivering live dev updates.
async fn start_dev_events_server(
	app_port: Arc<AtomicU16>,
) -> Result<(String, broadcast::Sender<DevEvent>, AbortOnDropHandle<()>), BuildError> {
	let (sender, _) = broadcast::channel::<DevEvent>(64);
	let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
		.await
		.map_err(|err| BuildError::Dev(format!("failed to bind dev events server: {err}")))?;
	let addr: SocketAddr = listener
		.local_addr()
		.map_err(|err| BuildError::Dev(format!("failed to read dev events address: {err}")))?;
	let origin = format!("http://127.0.0.1:{}", addr.port());
	let accept_tx = sender.clone();
	let handle = tokio::spawn(async move {
		let mut connections = tokio::task::JoinSet::new();
		loop {
			tokio::select! {
				accepted = listener.accept() => {
					let Ok((stream, _)) = accepted else { break; };
					let port = Arc::clone(&app_port);
					connections.spawn(handle_dev_sse_connection(stream, accept_tx.subscribe(), port));
				}
				_ = connections.join_next(), if !connections.is_empty() => {}
			}
		}
	});
	Ok((origin, sender, AbortOnDropHandle::new(handle)))
}

async fn handle_dev_sse_connection(
	mut stream: TcpStream,
	mut rx: broadcast::Receiver<DevEvent>,
	app_port: Arc<AtomicU16>,
) -> std::io::Result<()> {
	let mut req_buf = Vec::with_capacity(512);
	let mut chunk = [0u8; 512];
	while req_buf.len() < 4096 {
		let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk)).await??;
		if read == 0 {
			return Ok(());
		}
		req_buf.extend_from_slice(&chunk[..read]);
		if req_buf.windows(4).any(|w| w == b"\r\n\r\n") {
			break;
		}
	}
	let first_line = String::from_utf8_lossy(&req_buf);
	let path = first_line
		.lines()
		.next()
		.and_then(|line| line.split_whitespace().nth(1))
		.unwrap_or("");
	if path != DEV_EVENTS_PATH {
		let _ = stream
			.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
			.await;
		return Ok(());
	}

	let origin = first_line
		.lines()
		.skip(1)
		.take_while(|line| !line.is_empty())
		.filter_map(|line| line.split_once(':'))
		.find(|(name, _)| name.eq_ignore_ascii_case("origin"))
		.map(|(_, value)| value.trim());
	let allowed_port = app_port.load(Ordering::Acquire);
	let cors = match origin {
		Some(origin)
			if allowed_port != 0
				&& (origin == format!("http://127.0.0.1:{allowed_port}")
					|| origin == format!("http://localhost:{allowed_port}")
					|| origin == format!("http://[::1]:{allowed_port}")) =>
		{
			format!("Access-Control-Allow-Origin: {origin}\r\nVary: Origin\r\n")
		}
		Some(_) => {
			stream
				.write_all(
					b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
				)
				.await?;
			return Ok(());
		}
		None => String::new(),
	};
	stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache, no-transform\r\nConnection: keep-alive\r\n{cors}\r\n: connected\n\n").as_bytes()).await?;

	let mut keepalive = tokio::time::interval(Duration::from_secs(20));
	keepalive.tick().await;
	loop {
		tokio::select! {
			received = rx.recv() => {
				match received {
					Ok(ev) => {
						let json = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".to_owned());
						stream.write_all(format!("data: {json}\n\n").as_bytes()).await?;
					}
					Err(broadcast::error::RecvError::Lagged(_)) => continue,
					Err(broadcast::error::RecvError::Closed) => break,
				}
			}
			_ = keepalive.tick() => {
				stream.write_all(b": keepalive\n\n").await?;
			}
		}
	}
	Ok(())
}

fn build_dev_metadata_extras(events_origin: &str) -> DevMetadataExtras {
	let events_url = format!("{events_origin}{DEV_EVENTS_PATH}");
	let head_style = r##"<style>#vorma-rebuilding-overlay{position:fixed;bottom:16px;right:16px;z-index:2147483647;background:#222;color:#fff;padding:10px 16px;border-radius:4px;font:14px system-ui}#vorma-rebuilding-overlay[role="alert"]{background:#700}</style>"##.to_owned();
	let script = browser::script(&events_url);
	DevMetadataExtras {
		dev_head_html: Some(head_style),
		dev_body_prepend_html: None,
		dev_body_html: Some(script),
		dev_csp: Some(DevCspMetadata {
			module_server_origin: None,
			events_origin: events_origin.to_owned(),
			nonce: None,
		}),
	}
}

fn compute_css_link_replacements(
	before: &ServerBuildMetadata,
	after: &ServerBuildMetadata,
) -> Option<Vec<(String, String)>> {
	// Only live-swap CSS when JS module entry and dependency URLs did not change.
	if before.client_entry.import_url != after.client_entry.import_url
		|| before.client_entry.dep_urls != after.client_entry.dep_urls
		|| before.client_views.len() != after.client_views.len()
	{
		return None;
	}
	let mut pairs: BTreeSet<(String, String)> = BTreeSet::new();
	if !collect_css_url_diff(
		&before.client_entry.css_bundle_urls,
		&after.client_entry.css_bundle_urls,
		&mut pairs,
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
			&mut pairs,
		) {
			return None;
		}
	}
	Some(pairs.into_iter().collect())
}

fn collect_css_url_diff(
	before: &[String],
	after: &[String],
	out: &mut BTreeSet<(String, String)>,
) -> bool {
	if before.len() != after.len() {
		return false;
	}
	for (old_url, new_url) in before.iter().zip(after.iter()) {
		if old_url != new_url {
			out.insert((old_url.clone(), new_url.clone()));
		}
	}
	true
}

fn rebuild_critical_css_only(
	layout: &ResolvedLayout,
	metadata: &mut ServerBuildMetadata,
) -> Result<BTreeSet<PathBuf>, BuildError> {
	let public_assets = collect_and_publish_static_public_assets(
		&layout.static_public_assets_src_dir,
		&layout.public_dir,
		&layout.serve_url_path_prefix,
		&layout.root_files,
		&layout.dynamic_asset_dirs,
	)?;
	let (css, sources) =
		bundle_critical_css(layout.critical_css_file.as_deref(), false, &public_assets)?;
	metadata.critical_css = css;
	write_metadata_atomically(&layout.metadata_path, &layout.public_dir, metadata)?;
	Ok(sources)
}

#[derive(Default)]
struct ChangeClassification {
	run_hooks: bool,
	rebuild_server: bool,
	restart_server: bool,
	rebuild_client: bool,
	plain_css_changed: bool,
	non_css_client_changed: bool,
	critical_css_only: bool,
	reload_browser: bool,
	revalidate_client: bool,
}

impl ChangeClassification {
	fn has_work(&self) -> bool {
		self.run_hooks
			|| self.rebuild_server
			|| self.restart_server
			|| self.rebuild_client
			|| self.critical_css_only
			|| self.reload_browser
			|| self.revalidate_client
	}

	fn only_critical_css(&self) -> bool {
		self.critical_css_only
			&& !self.run_hooks
			&& !self.rebuild_server
			&& !self.restart_server
			&& !self.rebuild_client
			&& !self.reload_browser
			&& !self.revalidate_client
	}

	fn only_plain_css(&self) -> bool {
		self.plain_css_changed
			&& !self.non_css_client_changed
			&& !self.run_hooks
			&& !self.rebuild_server
			&& !self.restart_server
			&& !self.reload_browser
			&& !self.revalidate_client
	}

	fn only_revalidate(&self) -> bool {
		self.revalidate_client
			&& !self.run_hooks
			&& !self.rebuild_server
			&& !self.restart_server
			&& !self.rebuild_client
			&& !self.critical_css_only
			&& !self.reload_browser
	}
}

fn is_plain_css_file(path: &Path) -> bool {
	path.file_name()
		.and_then(|name| name.to_str())
		.is_some_and(|name| name.ends_with(".css") && !name.ends_with(".module.css"))
}

fn classify_changes(
	changed_paths: &[PathBuf],
	config: &VormaBuildConfig,
	dev_cfg: &DevConfig,
	layout: &ResolvedLayout,
	server_sources: &BTreeSet<PathBuf>,
	client_watched: &BTreeSet<PathBuf>,
	critical_css_sources: &BTreeSet<PathBuf>,
) -> ChangeClassification {
	let mut out = ChangeClassification::default();
	for path in changed_paths {
		for hook in &config.pre_build_hooks {
			if hook.watch_paths.iter().any(|watch| {
				let resolved = resolve_path(&layout.root_dir, watch);
				path == &resolved || path.starts_with(&resolved)
			}) {
				out.run_hooks = true;
				out.rebuild_client = true;
				out.non_css_client_changed = true;
			}
		}

		if server_sources.contains(path) {
			out.rebuild_server = true;
		}

		let is_critical_source =
			layout.critical_css_file.as_ref() == Some(path) || critical_css_sources.contains(path);
		if is_critical_source && !client_watched.contains(path) {
			out.critical_css_only = true;
		} else {
			if is_critical_source {
				out.critical_css_only = true;
			}
			if path.starts_with(&layout.static_public_assets_src_dir)
				|| client_watched.contains(path)
				|| layout
					.entry_file
					.parent()
					.is_some_and(|dir| path.starts_with(dir))
			{
				out.rebuild_client = true;
				if is_plain_css_file(path)
					&& !path.starts_with(&layout.static_public_assets_src_dir)
				{
					out.plain_css_changed = true;
				} else {
					out.non_css_client_changed = true;
				}
			}
		}

		for rule in &dev_cfg.on_change {
			if matches_on_change_rule(rule, &layout.root_dir, path) {
				for action in &rule.actions {
					match action {
						DevAction::RevalidateClientData => out.revalidate_client = true,
						DevAction::HardBrowserReload => out.reload_browser = true,
						DevAction::RestartServer => out.restart_server = true,
					}
				}
			}
		}
	}
	if out.critical_css_only && !out.only_critical_css() {
		out.rebuild_client = true;
		out.non_css_client_changed = true;
		out.critical_css_only = false;
	}
	out
}

fn matches_on_change_rule(rule: &DevOnChangeRule, root_dir: &Path, path: &Path) -> bool {
	let Ok(rel) = path.strip_prefix(root_dir) else {
		return false;
	};
	let rel_posix = rel.to_string_lossy().replace('\\', "/");
	let mut matched = false;
	for trigger in &rule.triggers {
		if let Some(negated) = trigger.strip_prefix('!') {
			if glob_matches(negated, &rel_posix) {
				matched = false;
			}
		} else if glob_matches(trigger, &rel_posix) {
			matched = true;
		}
	}
	matched
}

fn glob_matches(pattern: &str, rel_posix: &str) -> bool {
	let normalized = pattern.trim_start_matches("./");
	if normalized.is_empty() {
		return true;
	}
	fast_glob::glob_match(normalized, rel_posix)
}

async fn shutdown_signal() {
	let ctrl_c = async {
		let _ = tokio::signal::ctrl_c().await;
	};
	#[cfg(unix)]
	let terminate = async {
		if let Ok(mut sig) =
			tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
		{
			sig.recv().await;
		}
	};
	#[cfg(not(unix))]
	let terminate = std::future::pending::<()>();

	tokio::select! {
		() = ctrl_c => {}
		() = terminate => {}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[tokio::test]
	async fn loopback_sse_endpoint_streams_events_and_rejects_other_paths() {
		let (origin, tx, task) = start_dev_events_server(Arc::new(AtomicU16::new(8080)))
			.await
			.unwrap();
		let port: u16 = origin
			.strip_prefix("http://127.0.0.1:")
			.unwrap()
			.parse()
			.unwrap();

		let mut wrong = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
		wrong
			.write_all(b"GET /wrong HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
			.await
			.unwrap();
		let mut wrong_buf = [0u8; 128];
		let n = wrong.read(&mut wrong_buf).await.unwrap();
		assert!(String::from_utf8_lossy(&wrong_buf[..n]).starts_with("HTTP/1.1 404"));

		let mut ipv6_origin = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
		ipv6_origin
			.write_all(
				format!(
					"GET {DEV_EVENTS_PATH} HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: http://[::1]:8080\r\n\r\n"
				)
				.as_bytes(),
			)
			.await
			.unwrap();
		let mut ipv6_buf = [0u8; 512];
		let n_ipv6 = ipv6_origin.read(&mut ipv6_buf).await.unwrap();
		let ipv6_head = String::from_utf8_lossy(&ipv6_buf[..n_ipv6]);
		assert!(ipv6_head.starts_with("HTTP/1.1 200 OK"));
		assert!(ipv6_head.contains("Access-Control-Allow-Origin: http://[::1]:8080"));

		let mut bad_origin = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
		bad_origin
			.write_all(
				format!(
					"GET {DEV_EVENTS_PATH} HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: https://evil.example\r\n\r\n"
				)
				.as_bytes(),
			)
			.await
			.unwrap();
		let mut bad_buf = [0u8; 128];
		let n_bad = bad_origin.read(&mut bad_buf).await.unwrap();
		assert!(String::from_utf8_lossy(&bad_buf[..n_bad]).starts_with("HTTP/1.1 403"));

		let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
		stream
			.write_all(
				format!("GET {DEV_EVENTS_PATH} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes(),
			)
			.await
			.unwrap();
		let mut buf = [0u8; 512];
		let n = stream.read(&mut buf).await.unwrap();
		let head = String::from_utf8_lossy(&buf[..n]);
		assert!(head.starts_with("HTTP/1.1 200 OK"));
		assert!(head.contains("Content-Type: text/event-stream"));

		let _ = tx.send(DevEvent::Css);
		let n2 = stream.read(&mut buf).await.unwrap();
		let body = String::from_utf8_lossy(&buf[..n2]);
		assert!(body.contains(r#"data: {"kind":"css"}"#));

		task.abort();
	}

	#[test]
	fn classify_changes_uses_critical_css_fast_path_for_imported_critical_stylesheets() {
		let temp = tempfile::tempdir().unwrap();
		let root = temp.path();
		fs::create_dir_all(root.join("public")).unwrap();
		fs::create_dir_all(root.join("client")).unwrap();
		let entry_file = root.join("client/main.tsx");
		let critical_file = root.join("client/critical.css");
		let tokens_file = root.join("client/tokens.css");
		fs::write(&entry_file, "export {};\n").unwrap();
		fs::write(&critical_file, "@import \"./tokens.css\";\n").unwrap();
		fs::write(&tokens_file, ":root { --x: 1; }\n").unwrap();

		let config = VormaBuildConfig {
			root_dir: root.to_path_buf(),
			dist_dir: root.join("dist"),
			static_public_assets: crate::config::StaticPublicAssetsConfig::new("public"),
			contract: crate::config::ContractSource::InlineJson("{}".to_owned()),
			verify_server_cmd: None,
			client: crate::config::ClientConfig {
				entry_file: "client/main.tsx".into(),
				ts_gen_out_file: "client/vorma.gen.ts".into(),
				critical_css_file: Some("client/critical.css".into()),
				client_views: BTreeMap::new(),
				jsx: crate::config::JsxMode::React,
				sourcemap: crate::config::SourcemapMode::DevOnly,
				target: None,
				define: BTreeMap::new(),
				external: Vec::new(),
				extra_rolldown_plugins: Vec::new(),
			},
			pre_build_hooks: Vec::new(),
			dev: Some(DevConfig {
				server: crate::config::DevServerConfig {
					cargo_manifest_file: "Cargo.toml".into(),
					cargo_bin: "app".into(),
					cargo_args: Vec::new(),
					bin_args: Vec::new(),
					export_contract_args: Vec::new(),
					preferred_port: 8080,
					env: BTreeMap::new(),
				},
				on_change: Vec::new(),
			}),
		};
		let layout = config.resolve_layout(BuildMode::Dev).unwrap();
		let dev_cfg = config.dev.as_ref().unwrap();
		let server_sources = BTreeSet::new();
		let client_watched = BTreeSet::new();
		let critical_sources = BTreeSet::from([critical_file.clone(), tokens_file.clone()]);

		let imported_only = classify_changes(
			std::slice::from_ref(&tokens_file),
			&config,
			dev_cfg,
			&layout,
			&server_sources,
			&client_watched,
			&critical_sources,
		);
		assert!(imported_only.only_critical_css());

		// When a stylesheet is shared by both critical.css and a client bundle, trigger a full client rebuild.
		let shared_client_watched = BTreeSet::from([tokens_file.clone()]);
		let shared = classify_changes(
			std::slice::from_ref(&tokens_file),
			&config,
			dev_cfg,
			&layout,
			&server_sources,
			&shared_client_watched,
			&critical_sources,
		);
		assert!(!shared.only_critical_css());
		assert!(shared.rebuild_client);
	}

	#[cfg(unix)]
	#[test]
	fn dev_watcher_tracks_symlinked_files_and_reconciles_new_dependencies() {
		let temp = tempfile::tempdir().unwrap();
		let root = temp.path();
		let external = root.join("external");
		fs::create_dir_all(&external).unwrap();
		fs::create_dir_all(root.join("public")).unwrap();
		fs::create_dir_all(root.join("client")).unwrap();
		fs::write(root.join("client/main.tsx"), "export {};\n").unwrap();
		let linked_target = external.join("linked.txt");
		fs::write(&linked_target, "v1").unwrap();
		let symlink_path = root.join("public/linked.txt");
		std::os::unix::fs::symlink(&linked_target, &symlink_path).unwrap();

		let config = VormaBuildConfig {
			root_dir: root.to_path_buf(),
			dist_dir: root.join("dist"),
			static_public_assets: crate::config::StaticPublicAssetsConfig::new("public"),
			contract: crate::config::ContractSource::InlineJson("{}".to_owned()),
			verify_server_cmd: None,
			client: crate::config::ClientConfig {
				entry_file: "client/main.tsx".into(),
				ts_gen_out_file: "client/vorma.gen.ts".into(),
				critical_css_file: None,
				client_views: BTreeMap::new(),
				jsx: crate::config::JsxMode::React,
				sourcemap: crate::config::SourcemapMode::DevOnly,
				target: None,
				define: BTreeMap::new(),
				external: Vec::new(),
				extra_rolldown_plugins: Vec::new(),
			},
			pre_build_hooks: Vec::new(),
			dev: None,
		};
		let layout = config.resolve_layout(BuildMode::Dev).unwrap();
		let mut watcher = DevWatcher::new().unwrap();
		let mut snapshot = watcher
			.snapshot(
				&config,
				&layout,
				&BTreeSet::new(),
				&BTreeSet::new(),
				&BTreeSet::new(),
			)
			.unwrap();
		assert!(
			snapshot.contains_key(&symlink_path),
			"symlinked public asset must be tracked in DevWatcher snapshots"
		);

		let extra_dep = external.join("dep.ts");
		fs::write(&extra_dep, "export const x = 1;\n").unwrap();
		let client_watched = BTreeSet::from([extra_dep.clone()]);
		watcher
			.reconcile_post_build(
				&mut snapshot,
				&config,
				&layout,
				&BTreeSet::new(),
				&client_watched,
				&BTreeSet::new(),
			)
			.unwrap();
		assert!(snapshot.contains_key(&extra_dep));
	}
}
