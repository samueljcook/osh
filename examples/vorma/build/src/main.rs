//! Build, type-generation, and development runner for the React and Effect UI
//! Vorma renderer examples.
//!
//! Run from `examples/vorma/react` or `examples/vorma/effect-ui`:
//! - `cargo run --manifest-path ../build/Cargo.toml -- react gen`
//! - `cargo run --manifest-path ../build/Cargo.toml -- react build`
//! - `cargo run --manifest-path ../build/Cargo.toml -- react dev`
//! - `cargo run --manifest-path ../build/Cargo.toml -- effect-ui gen`
//! - `cargo run --manifest-path ../build/Cargo.toml -- effect-ui build`
//! - `cargo run --manifest-path ../build/Cargo.toml -- effect-ui dev`

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;

use vorma_build::{
	BuildError, CLI_BUILD_SUBCOMMAND, CLI_DEV_SUBCOMMAND, CLI_GEN_SUBCOMMAND, ClientConfig,
	ContractSource, DEFAULT_DEV_PORT, DEFAULT_DIST_DIR, DevConfig, DevServerConfig,
	EXPORT_CONTRACT_ARG, JsxMode, ProdSourcemapMode, StaticPublicAssetsConfig, VormaBuildConfig,
	build_with_verifier, dev, generate,
};
use vorma_renderer_example::declare_app;

#[tokio::main]
async fn main() -> ExitCode {
	let args: Vec<String> = std::env::args().skip(1).collect();
	let [renderer, command] = args.as_slice() else {
		eprintln!(
			"Usage: vorma-renderer-example-build <react|effect-ui> <{CLI_GEN_SUBCOMMAND}|{CLI_BUILD_SUBCOMMAND}|{CLI_DEV_SUBCOMMAND}>"
		);
		return ExitCode::FAILURE;
	};

	let (jsx, preferred_port, entry_file, client_views) = match renderer.as_str() {
		"react" => (
			JsxMode::React,
			DEFAULT_DEV_PORT,
			PathBuf::from("client/main.tsx"),
			BTreeMap::new(),
		),
		"effect-ui" => (
			JsxMode::None,
			DEFAULT_DEV_PORT + 2,
			PathBuf::from("client/main.ts"),
			BTreeMap::from([
				("/".to_owned(), PathBuf::from("client/views/root.ts")),
				("/_index".to_owned(), PathBuf::from("client/views/home.ts")),
				("/about".to_owned(), PathBuf::from("client/views/about.ts")),
				(
					"/workspace".to_owned(),
					PathBuf::from("client/views/workspace.ts"),
				),
				(
					"/workspace/:section".to_owned(),
					PathBuf::from("client/views/workspace-section.ts"),
				),
				(
					"/workspace/notes".to_owned(),
					PathBuf::from("client/views/workspace-notes.ts"),
				),
			]),
		),
		other => {
			eprintln!("Unknown renderer {other:?}; expected \"react\" or \"effect-ui\".");
			return ExitCode::FAILURE;
		}
	};

	let contract = match declare_app().export_contract() {
		Ok(contract) => contract,
		Err(err) => {
			eprintln!("Failed to export Vorma declaration contract: {err}");
			return ExitCode::FAILURE;
		}
	};

	let config = VormaBuildConfig {
		root_dir: PathBuf::from("."),
		dist_dir: PathBuf::from(DEFAULT_DIST_DIR),
		static_public_assets: StaticPublicAssetsConfig::new("../public"),
		contract: ContractSource::Inline(contract),
		verify_server_cmd: None,
		client: ClientConfig {
			entry_file,
			ts_gen_out_file: PathBuf::from("client/vorma.gen.ts"),
			critical_css_file: Some(PathBuf::from("client/critical.css")),
			client_views,
			jsx,
			prod_sourcemap: ProdSourcemapMode::None,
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
				export_contract_args: vec![EXPORT_CONTRACT_ARG.to_owned()],
				preferred_port,
				env: BTreeMap::new(),
			},
			on_change: Vec::new(),
		}),
	};

	let result = match command.as_str() {
		CLI_GEN_SUBCOMMAND => generate(&config).await.map(|summary| {
			eprintln!(
				"Generated types for {renderer} example ({} views, {} assets) in {} ms.",
				summary.view_count, summary.asset_count, summary.duration_millis,
			);
		}),
		CLI_BUILD_SUBCOMMAND => build_with_verifier(&config, |stage_dir| async move {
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
		CLI_DEV_SUBCOMMAND => dev(&config).await,
		other => {
			eprintln!(
				"Unknown command {other:?}; expected \"{CLI_GEN_SUBCOMMAND}\", \"{CLI_BUILD_SUBCOMMAND}\", or \"{CLI_DEV_SUBCOMMAND}\"."
			);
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
