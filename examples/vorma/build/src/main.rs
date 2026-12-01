//! Build, type-generation, and development runner for the React and Preact Vorma
//! renderer examples.
//!
//! Run from `examples/vorma/react` or `examples/vorma/preact`:
//! - `cargo run --manifest-path ../build/Cargo.toml -- react gen`
//! - `cargo run --manifest-path ../build/Cargo.toml -- react build`
//! - `cargo run --manifest-path ../build/Cargo.toml -- react dev`
//! - `cargo run --manifest-path ../build/Cargo.toml -- preact gen`
//! - `cargo run --manifest-path ../build/Cargo.toml -- preact build`
//! - `cargo run --manifest-path ../build/Cargo.toml -- preact dev`

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;

use vorma_build::{
	BuildError, ClientConfig, ContractSource, DevConfig, DevServerConfig, JsxMode, SourcemapMode,
	StaticPublicAssetsConfig, VormaBuildConfig, build_with_verifier, dev, generate,
};
use vorma_renderer_example::declare_app;

#[tokio::main]
async fn main() -> ExitCode {
	let args: Vec<String> = std::env::args().skip(1).collect();
	let [renderer, command] = args.as_slice() else {
		eprintln!("Usage: vorma-renderer-example-build <react|preact> <gen|build|dev>");
		return ExitCode::FAILURE;
	};

	let (jsx, preferred_port) = match renderer.as_str() {
		"react" => (JsxMode::React, 8080),
		"preact" => (JsxMode::Preact, 8081),
		other => {
			eprintln!("Unknown renderer {other:?}; expected \"react\" or \"preact\".");
			return ExitCode::FAILURE;
		}
	};

	let contract_json = match declare_app().export_contract_json() {
		Ok(json) => json,
		Err(err) => {
			eprintln!("Failed to export Vorma declaration contract: {err}");
			return ExitCode::FAILURE;
		}
	};

	let config = VormaBuildConfig {
		root_dir: PathBuf::from("."),
		dist_dir: PathBuf::from("dist"),
		static_public_assets: StaticPublicAssetsConfig::new("../public"),
		contract: ContractSource::InlineJson(contract_json),
		verify_server_cmd: None,
		client: ClientConfig {
			entry_file: PathBuf::from("client/main.tsx"),
			ts_gen_out_file: PathBuf::from("client/vorma.gen.ts"),
			critical_css_file: Some(PathBuf::from("client/critical.css")),
			client_views: BTreeMap::new(),
			jsx,
			sourcemap: SourcemapMode::DevOnly,
			target: None,
			define: BTreeMap::new(),
			external: Vec::new(),
			extra_rolldown_plugins: Vec::new(),
		},
		pre_build_hooks: Vec::new(),
		dev: Some(DevConfig {
			server: DevServerConfig {
				cargo_manifest_file: PathBuf::from("../server/Cargo.toml"),
				cargo_bin: "vorma-renderer-example".to_owned(),
				cargo_args: Vec::new(),
				bin_args: Vec::new(),
				export_contract_args: vec!["--export-contract".to_owned()],
				preferred_port,
				env: BTreeMap::new(),
			},
			on_change: Vec::new(),
		}),
	};

	let result = match command.as_str() {
		"gen" => generate(&config).await.map(|summary| {
			eprintln!(
				"Generated types for {renderer} example ({} views, {} assets) in {} ms.",
				summary.view_count, summary.asset_count, summary.duration_millis,
			);
		}),
		"build" => build_with_verifier(&config, |stage_dir| async move {
			declare_app()
				.verify_build_dir(&stage_dir)
				.await
				.map_err(|err| BuildError::Publication(err.to_string()))
		})
		.await
		.map(|summary| {
			eprintln!(
				"Built {renderer} example ({}, {} views, {} files) in {} ms.",
				summary.client_build_id,
				summary.view_count,
				summary.published_file_count,
				summary.duration_millis,
			);
		}),
		"dev" => dev(&config).await,
		other => {
			eprintln!("Unknown command {other:?}; expected \"gen\", \"build\", or \"dev\".");
			return ExitCode::FAILURE;
		}
	};

	match result {
		Ok(()) => ExitCode::SUCCESS,
		Err(err) => {
			eprintln!("Vorma {command} failed: {err}");
			ExitCode::FAILURE
		}
	}
}
