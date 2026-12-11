//! Declaration contract parsing and loading from the Rust server.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

pub(crate) use vorma_contract::contract::{
	CONTRACT_FORMAT_VERSION, ClientViewContract, DeclarationContract as DeclarationContractFile,
	TransitionMode, TypeDeclarationContract as TypeDeclaration, TypeTextContract as TypeText,
	ViewLoaderContract, is_valid_immediate_pack_id, is_valid_visibility_scope,
};
use vorma_contract::{compile_view_pattern, view_ancestor_chains};

use crate::config::ContractSource;
use crate::contract::CONTRACT_FILE_ARG_PLACEHOLDER;
use crate::error::BuildError;
use crate::process::{run_supervised_command, substitute_or_append_arg};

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
	validate_visibility_scopes_and_immediate_packs(&contract.contract)?;
	Ok(contract)
}

fn validate_visibility_scopes_and_immediate_packs(
	body: &vorma_contract::contract::DeclarationContractBody,
) -> Result<(), BuildError> {
	struct ViewInfo<'a> {
		pattern: &'a str,
		compiled: primitives_rs::path_matcher::NestedPattern,
		visibility_scopes: &'a [String],
		transition_mode: TransitionMode,
	}

	let mut views: Vec<ViewInfo<'_>> =
		Vec::with_capacity(body.view_loaders.len() + body.client_views.len());
	for loader in &body.view_loaders {
		for scope in &loader.visibility_scopes {
			if !is_valid_visibility_scope(scope) {
				return Err(BuildError::Contract(format!(
					"view {:?} declares invalid visibility scope {scope:?}",
					loader.pattern
				)));
			}
		}
		let compiled = compile_view_pattern(&loader.pattern).map_err(|err| {
			BuildError::Contract(format!("invalid view pattern {:?}: {err}", loader.pattern))
		})?;
		views.push(ViewInfo {
			pattern: &loader.pattern,
			compiled,
			visibility_scopes: &loader.visibility_scopes,
			transition_mode: loader.transition_mode,
		});
	}
	for client_view in &body.client_views {
		for scope in &client_view.visibility_scopes {
			if !is_valid_visibility_scope(scope) {
				return Err(BuildError::Contract(format!(
					"client view {:?} declares invalid visibility scope {scope:?}",
					client_view.pattern
				)));
			}
		}
		let compiled = compile_view_pattern(&client_view.pattern).map_err(|err| {
			BuildError::Contract(format!(
				"invalid client view pattern {:?}: {err}",
				client_view.pattern
			))
		})?;
		views.push(ViewInfo {
			pattern: &client_view.pattern,
			compiled,
			visibility_scopes: &client_view.visibility_scopes,
			transition_mode: client_view.transition_mode,
		});
	}
	if let Some(not_found) = &body.not_found_view {
		for scope in &not_found.visibility_scopes {
			if !is_valid_visibility_scope(scope) {
				return Err(BuildError::Contract(format!(
					"not_found_view declares invalid visibility scope {scope:?}"
				)));
			}
		}
	}

	if body.immediate_packs.is_empty() {
		return Ok(());
	}

	let chains = view_ancestor_chains(views.iter().map(|view| &view.compiled));
	let index_by_pattern: HashMap<&str, usize> = views
		.iter()
		.enumerate()
		.map(|(idx, view)| (view.pattern, idx))
		.collect();

	let mut seen_ids = HashSet::new();
	let mut seen_shell_routes = HashSet::new();
	for pack in &body.immediate_packs {
		if !is_valid_immediate_pack_id(&pack.id) {
			return Err(BuildError::Contract(format!(
				"immediate_pack {:?} has an invalid pack ID",
				pack.id
			)));
		}
		if !seen_ids.insert(pack.id.as_str()) {
			return Err(BuildError::Contract(format!(
				"duplicate immediate_pack ID {:?}",
				pack.id
			)));
		}
		for scope in &pack.visibility_scopes {
			if !is_valid_visibility_scope(scope) {
				return Err(BuildError::Contract(format!(
					"immediate_pack {:?} declares invalid visibility scope {scope:?}",
					pack.id
				)));
			}
		}
		if pack.route_patterns.is_empty() {
			return Err(BuildError::Contract(format!(
				"immediate_pack {:?} must include at least one route pattern",
				pack.id
			)));
		}
		let Some(&shell_index) = index_by_pattern.get(pack.shell_pattern.as_str()) else {
			return Err(BuildError::Contract(format!(
				"immediate_pack {:?}: shell_pattern {:?} is not a registered view pattern",
				pack.id, pack.shell_pattern
			)));
		};
		let shell_scopes = views[shell_index].visibility_scopes;
		if pack.visibility_scopes.as_slice() != shell_scopes {
			return Err(BuildError::Contract(format!(
				"immediate_pack {:?}: pack visibility scopes {:?} do not match shell {:?} visibility scopes {shell_scopes:?}",
				pack.id, pack.visibility_scopes, pack.shell_pattern
			)));
		}
		let mut seen_in_pack = HashSet::new();
		for route_pattern in &pack.route_patterns {
			if !seen_in_pack.insert(route_pattern.as_str()) {
				return Err(BuildError::Contract(format!(
					"immediate_pack {:?}: duplicate route pattern {:?}",
					pack.id, route_pattern
				)));
			}
			let Some(&route_index) = index_by_pattern.get(route_pattern.as_str()) else {
				return Err(BuildError::Contract(format!(
					"immediate_pack {:?}: route pattern {:?} is not a registered view pattern",
					pack.id, route_pattern
				)));
			};
			if !seen_shell_routes.insert((pack.shell_pattern.as_str(), route_pattern.as_str())) {
				return Err(BuildError::Contract(format!(
					"immediate_pack {:?}: route pattern {:?} is already claimed by another pack under shell {:?}",
					pack.id, route_pattern, pack.shell_pattern
				)));
			}
			let chain = &chains[route_index];
			let Some(shell_pos) = chain.iter().position(|&idx| idx == shell_index) else {
				return Err(BuildError::Contract(format!(
					"immediate_pack {:?}: route pattern {:?} is not equal to or a descendant of shell_pattern {:?}",
					pack.id, route_pattern, pack.shell_pattern
				)));
			};
			if views[route_index].transition_mode != TransitionMode::Immediate {
				return Err(BuildError::Contract(format!(
					"immediate_pack {:?}: route pattern {:?} must opt into TransitionMode::Immediate",
					pack.id, route_pattern
				)));
			}
			for &mid_index in &chain[shell_pos..] {
				let mid_view = &views[mid_index];
				if mid_view.visibility_scopes != shell_scopes {
					return Err(BuildError::Contract(format!(
						"immediate_pack {:?}: view {:?} has visibility scopes {:?}, which differs from shell {:?} visibility scopes {shell_scopes:?}; immediate packs cannot cross visibility-scope boundaries",
						pack.id, mid_view.pattern, mid_view.visibility_scopes, pack.shell_pattern
					)));
				}
			}
		}
	}
	Ok(())
}
