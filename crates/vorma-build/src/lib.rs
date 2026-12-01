//! Pure-Rust Rolldown and LightningCSS build and development pipeline for Vorma applications.
//!
//! Applications invoke `vorma-build` through an ordinary Cargo binary entrypoint
//! (for example `cargo run --bin vorma -- build`, `gen`, or `dev`), keeping
//! `vorma-build` out of the production server binary.

#![deny(missing_docs)]
#![deny(rustdoc::broken_intra_doc_links)]
#![forbid(unsafe_code)]

mod build;
mod bundler;
mod config;
mod contract;
mod css;
mod dev;
mod error;
mod metadata;
mod process;
mod public_assets;
mod publication;
mod tsgen;

pub use build::{BuildSummary, GenSummary, build, build_with_verifier, generate};
pub use config::{
	BuildMode, ClientConfig, CommandHook, ContractSource, DEFAULT_ASSET_URL_PREFIX, DevAction,
	DevConfig, DevOnChangeRule, DevServerConfig, JsxMode, SourcemapMode, StaticPublicAssetsConfig,
	VormaBuildConfig,
};
pub use dev::dev;
pub use error::BuildError;

/// Runs a minimal `gen` / `build` / `dev` CLI entrypoint using `std::env::args()`.
///
/// Accepts `gen` (runs [`generate`]), `build` (runs [`build`]), or `dev` (runs
/// [`dev`]) as the first positional argument. Applications can call this
/// directly from `src/bin/vorma.rs`.
pub async fn run_cli(config: &VormaBuildConfig) -> Result<(), BuildError> {
	let mut args = std::env::args().skip(1);
	let subcommand = args.next();
	match subcommand.as_deref() {
		Some("gen") => {
			if let Some(extra) = args.next() {
				return Err(BuildError::InvalidConfig(format!(
					"unexpected argument after `gen`: {extra:?}"
				)));
			}
			let summary = generate(config).await?;
			eprintln!(
				"[vorma gen] wrote {} ({} views, {} assets, {} ms)",
				summary.ts_gen_out_file.display(),
				summary.view_count,
				summary.asset_count,
				summary.duration_millis,
			);
			Ok(())
		}
		Some("build") => {
			if let Some(extra) = args.next() {
				return Err(BuildError::InvalidConfig(format!(
					"unexpected argument after `build`: {extra:?}"
				)));
			}
			let summary = build(config).await?;
			eprintln!(
				"[vorma build] wrote {} ({} views, {} published files, {} ms)",
				summary.build_dir.display(),
				summary.view_count,
				summary.published_file_count,
				summary.duration_millis,
			);
			Ok(())
		}
		Some("dev") => {
			if let Some(extra) = args.next() {
				return Err(BuildError::InvalidConfig(format!(
					"unexpected argument after `dev`: {extra:?}"
				)));
			}
			dev(config).await
		}
		Some(other) => Err(BuildError::InvalidConfig(format!(
			"unknown subcommand {other:?}; expected `gen`, `build`, or `dev`"
		))),
		None => Err(BuildError::InvalidConfig(
			"missing subcommand; expected `gen`, `build`, or `dev`".to_owned(),
		)),
	}
}
