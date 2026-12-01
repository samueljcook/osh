//! Declaration contract parsing and loading from the Rust server.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::ContractSource;
use crate::error::BuildError;
use crate::process::run_supervised_command;

/// Expected declaration contract format version emitted by `crates/vorma`.
pub(crate) const CONTRACT_FORMAT_VERSION: u32 = 1;

/// Placeholder token in [`ContractSource::ServerCommand`] replaced with the
/// temporary contract file path. When absent, the path is appended as the final argument.
pub(crate) const CONTRACT_FILE_ARG_PLACEHOLDER: &str = "{contract_file}";

/// One TypeScript type expression and the named declarations that it references.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct TypeText {
	pub(crate) text: String,
	#[serde(default)]
	pub(crate) references: BTreeSet<String>,
}

/// One handler's TypeScript types (`None` means no input, output, or declared error).
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct TypesContract {
	pub(crate) input: Option<TypeText>,
	pub(crate) output: Option<TypeText>,
	pub(crate) error: Option<TypeText>,
}

/// One view loader declared by the Rust server.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ViewLoaderContract {
	pub(crate) location: String,
	pub(crate) pattern: String,
	#[serde(default)]
	pub(crate) client_view_file: Option<String>,
	#[serde(default)]
	pub(crate) search_shape: Option<Value>,
	pub(crate) types: TypesContract,
}

/// One client-only view route declared by the Rust server without a loader handler.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientViewContract {
	pub(crate) location: String,
	pub(crate) pattern: String,
	pub(crate) client_view_file: String,
}

/// One API endpoint declared by the Rust server.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ApiEndpointContract {
	pub(crate) location: String,
	pub(crate) api_endpoint_kind: String,
	pub(crate) method: String,
	pub(crate) pattern: String,
	pub(crate) api_endpoint_input_kind: String,
	#[serde(default)]
	pub(crate) search_shape: Option<Value>,
	pub(crate) types: TypesContract,
}

/// One named TypeScript declaration exported by the server's `TsGen` registry.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct TypeDeclaration {
	pub(crate) name: String,
	pub(crate) declaration: String,
	#[serde(default)]
	pub(crate) references: BTreeSet<String>,
}

/// Complete declaration contract read from `vorma::App`.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeclarationContractFile {
	pub(crate) declarations_hash: String,
	pub(crate) format_version: u32,
	#[serde(default)]
	pub(crate) type_declarations: Vec<TypeDeclaration>,
	#[serde(default)]
	pub(crate) view_loaders: Vec<ViewLoaderContract>,
	#[serde(default)]
	pub(crate) client_views: Vec<ClientViewContract>,
	#[serde(default)]
	pub(crate) api_endpoints: Vec<ApiEndpointContract>,
}

/// Loads the declaration contract from an inline JSON string or a server command.
pub(crate) async fn load_contract(
	source: &ContractSource,
	root_dir: &Path,
	extra_env: &BTreeMap<String, String>,
) -> Result<DeclarationContractFile, BuildError> {
	let raw = match source {
		ContractSource::InlineJson(json) => json.clone(),
		ContractSource::ServerCommand(cmd) => {
			read_contract_via_command(cmd, root_dir, extra_env).await?
		}
	};
	parse_contract_json(&raw)
}

/// Runs `cmd` with the temporary contract output path supplied explicitly on
/// the command line (substituting `{contract_file}` if present, or appending
/// the path as the final argument) and returns the JSON text written by the command.
pub(crate) async fn read_contract_via_command(
	cmd: &[String],
	cwd: &Path,
	extra_env: &BTreeMap<String, String>,
) -> Result<String, BuildError> {
	if cmd.is_empty() || cmd[0].is_empty() {
		return Err(BuildError::Contract(
			"contract server command must contain a non-empty executable".to_owned(),
		));
	}
	let temp_name = format!(
		"vorma-contract-{}-{}.json",
		std::process::id(),
		blake3::hash(
			format!(
				"{:?}:{}",
				cwd,
				std::time::SystemTime::now()
					.duration_since(std::time::UNIX_EPOCH)
					.map_or(0, |d| d.as_nanos())
			)
			.as_bytes()
		)
		.to_hex()
		.as_str()[..12]
			.to_owned()
	);
	let temp_path = std::env::temp_dir().join(temp_name);
	let temp_path_str = temp_path.to_string_lossy().into_owned();
	let mut resolved_cmd = Vec::with_capacity(cmd.len() + 1);
	let mut substituted = false;
	for arg in cmd {
		if arg == CONTRACT_FILE_ARG_PLACEHOLDER {
			resolved_cmd.push(temp_path_str.clone());
			substituted = true;
		} else {
			resolved_cmd.push(arg.clone());
		}
	}
	if !substituted {
		resolved_cmd.push(temp_path_str);
	}

	let result = run_supervised_command(&resolved_cmd, cwd, extra_env).await;
	let read_res = match result {
		Ok(()) => std::fs::read_to_string(&temp_path).map_err(|err| {
			BuildError::Contract(format!(
				"server command exited 0 without writing declaration contract file {}: {err}",
				temp_path.display()
			))
		}),
		Err(err) => Err(err),
	};
	let _ = std::fs::remove_file(&temp_path);
	read_res
}

/// Parses and validates a declaration contract JSON document.
pub(crate) fn parse_contract_json(raw: &str) -> Result<DeclarationContractFile, BuildError> {
	let contract: DeclarationContractFile = serde_json::from_str(raw)
		.map_err(|err| BuildError::Contract(format!("invalid declaration contract JSON: {err}")))?;
	if contract.format_version != CONTRACT_FORMAT_VERSION {
		return Err(BuildError::Contract(format!(
			"unsupported declaration contract format version {} (expected {})",
			contract.format_version, CONTRACT_FORMAT_VERSION
		)));
	}
	Ok(contract)
}
