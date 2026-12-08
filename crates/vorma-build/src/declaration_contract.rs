//! Declaration contract parsing and loading from the Rust server.

use std::collections::BTreeMap;
use std::path::Path;

pub(crate) use vorma_path_wire::contract::{
	CONTRACT_FORMAT_VERSION, DeclarationContract as DeclarationContractFile, IgnoredSearchShape,
	TypeDeclarationContract as TypeDeclaration, TypeTextContract as TypeText,
};

use crate::config::ContractSource;
use crate::contract::CONTRACT_FILE_ARG_PLACEHOLDER;
use crate::error::BuildError;
use crate::process::{run_supervised_command, substitute_or_append_arg};

/// One view loader declared by the Rust server, without runtime search shapes.
pub(crate) type ViewLoaderContract =
	vorma_path_wire::contract::ViewLoaderContract<IgnoredSearchShape>;

/// One client-only view declared by the Rust server, without runtime search shapes.
pub(crate) type ClientViewContract =
	vorma_path_wire::contract::ClientViewContract<IgnoredSearchShape>;

/// Loads the declaration contract from an in-process struct or a server command.
pub(crate) async fn load_contract(
	source: &ContractSource,
	root_dir: &Path,
	extra_env: &BTreeMap<String, String>,
) -> Result<DeclarationContractFile, BuildError> {
	match source {
		ContractSource::Inline(contract) => validate_contract(contract.clone()),
		ContractSource::ServerCommand(cmd) => {
			let json = read_contract_via_command(cmd, root_dir, extra_env).await?;
			parse_contract_json(&json)
		}
	}
}

/// Runs `cmd` with the temporary contract output path supplied explicitly on
/// the command line (substituting `{vorma_contract_file}` if present, or appending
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
	let scratch = tempfile::Builder::new()
		.prefix("vorma-contract-")
		.tempdir()
		.map_err(|err| {
			BuildError::Contract(format!(
				"could not create the contract output directory: {err}"
			))
		})?;
	let temp_path = scratch.path().join("contract.json");
	let resolved_cmd = substitute_or_append_arg(
		cmd,
		CONTRACT_FILE_ARG_PLACEHOLDER,
		&temp_path.to_string_lossy(),
	);

	run_supervised_command(&resolved_cmd, cwd, extra_env).await?;
	std::fs::read_to_string(&temp_path).map_err(|err| {
		BuildError::Contract(format!(
			"server command exited 0 without writing declaration contract file {}: {err}",
			temp_path.display()
		))
	})
}

/// Parses and validates a declaration contract JSON document.
pub(crate) fn parse_contract_json(raw: &str) -> Result<DeclarationContractFile, BuildError> {
	let contract: DeclarationContractFile = serde_json::from_str(raw)
		.map_err(|err| BuildError::Contract(format!("invalid declaration contract JSON: {err}")))?;
	validate_contract(contract)
}

fn validate_contract(
	contract: DeclarationContractFile,
) -> Result<DeclarationContractFile, BuildError> {
	if contract.contract.format_version != CONTRACT_FORMAT_VERSION {
		return Err(BuildError::Contract(format!(
			"unsupported declaration contract format version {} (expected {})",
			contract.contract.format_version, CONTRACT_FORMAT_VERSION
		)));
	}
	Ok(contract)
}
