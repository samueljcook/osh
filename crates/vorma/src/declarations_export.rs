//! The declaration contract: what `vorma-build` reads from the application's
//! declarations via [`crate::App::export_contract`],
//! [`crate::App::export_contract_json`], or
//! [`crate::App::export_contract_to_file`].
//!
//! The declarations hash identifies the declarations that the contract
//! describes. The build records it in the build directory, and
//! [`crate::App::load`] compares it with the hash of its own declarations.

use std::fmt;
use std::path::Path;

use primitives_rs::tsgen::declarations::SharedTypeNameConflict;
use primitives_rs::tsgen::render::{render_exported_type_def, render_type_ref};
use primitives_rs::tsgen::{ModuleError, PhaseNaming, TypeModule, TypeRef, TypeRegistry};
use vorma_path_wire::contract::{
	ApiEndpointContract, CONTRACT_FORMAT_VERSION, ClientViewContract, DeclarationContract,
	DeclarationContractBody, DeclarationContractFile, TypeDeclarationContract, TypeTextContract,
	TypesContract, ViewLoaderContract,
};

use crate::declarations::{ApiEndpoint, ViewLoader};
use crate::declarations::{ApiEndpointInputKind, ApiEndpointKind, HandlerTypeRefs, ViewLoaderKind};
use crate::search::SearchShape;

/// The declarations as the build reads them.
pub(crate) struct DeclarationDescription {
	/// Typed contract document carrying the computed declarations hash.
	pub(crate) contract_file: DeclarationContractFile<SearchShape>,
}

impl DeclarationDescription {
	pub(crate) fn declarations_hash(&self) -> &str {
		&self.contract_file.declarations_hash
	}

	pub(crate) fn into_declarations_hash(self) -> String {
		self.contract_file.declarations_hash
	}

	pub(crate) fn into_build_contract(self) -> DeclarationContract {
		self.contract_file.into_build_contract()
	}

	pub(crate) fn to_json_string(&self) -> String {
		serde_json::to_string(&self.contract_file).expect("the declaration contract serializes")
	}
}

/// The hash of the contract's canonical form: its JSON without the
/// `location` fields, which hold source locations, and with all object keys
/// sorted lexicographically regardless of whether `serde_json/preserve_order`
/// is unified elsewhere in the workspace.
fn compute_declarations_hash(contract: &DeclarationContractBody<SearchShape>) -> String {
	let mut canonical = serde_json::to_value(contract.without_locations())
		.expect("the declaration contract serializes");
	canonical.sort_all_objects();
	let text = serde_json::to_vec(&canonical).expect("the canonical contract serializes");
	blake3::hash(&text).to_hex().to_string()
}

/// The declarations cannot form a contract.
#[derive(Debug)]
pub(crate) struct ContractError {
	problems: Vec<String>,
}

impl ContractError {
	pub(crate) fn problems(&self) -> &[String] {
		&self.problems
	}
}

impl fmt::Display for ContractError {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str("the Vorma app's declarations cannot be described to the build:")?;
		for problem in &self.problems {
			write!(formatter, "\n- {problem}")?;
		}
		Ok(())
	}
}

impl std::error::Error for ContractError {}

struct PendingTypeRefs {
	input: Option<TypeRef>,
	output: Option<TypeRef>,
	error: Option<TypeRef>,
}

struct TypeCollector {
	registry: TypeRegistry,
	problems: Vec<String>,
}

impl TypeCollector {
	/// Collects one handler's raw `TypeRef`s into the registry before module-wide
	/// name disambiguation runs.
	fn collect(
		&mut self,
		location: &str,
		collect_types_fn: fn(&mut TypeRegistry) -> primitives_rs::tsgen::Result<HandlerTypeRefs>,
	) -> PendingTypeRefs {
		let refs = match collect_types_fn(&mut self.registry) {
			Ok(refs) => refs,
			Err(error) => {
				self.problems.push(format!("{location}: {error}"));
				return PendingTypeRefs {
					input: None,
					output: None,
					error: None,
				};
			}
		};
		// `NoDeclaredError` renders as `never`, which declares no error.
		let error = match refs.errors {
			TypeRef::Union(members) if members.is_empty() => None,
			errors => Some(errors),
		};
		PendingTypeRefs {
			input: refs.input,
			output: refs.output,
			error,
		}
	}

	/// Builds the disambiguated `TypeModule`, renders every declaration, and
	/// provides the resolved module for rendering handler type references.
	fn into_module_and_declarations(
		mut self,
	) -> Result<(TypeModule, Vec<TypeDeclarationContract>), ContractError> {
		let module = match TypeModule::new(self.registry, PhaseNaming::SharedDisambiguated) {
			Ok(module) => module,
			Err(ModuleError::SharedName { name, keys, reason }) => {
				self.problems.push(describe_conflict(&name, &keys, reason));
				return Err(ContractError {
					problems: self.problems,
				});
			}
			Err(error) => {
				self.problems.push(error.to_string());
				return Err(ContractError {
					problems: self.problems,
				});
			}
		};
		let mut declarations = Vec::new();
		for def in module.type_defs() {
			let mut declaration = String::new();
			match render_exported_type_def(def, &mut declaration) {
				Ok(()) => declarations.push(TypeDeclarationContract {
					name: def.name().to_owned(),
					references: def.type_ref().referenced_names(),
					declaration,
				}),
				Err(error) => self
					.problems
					.push(format!("the type {}: {error}", def.name())),
			}
		}
		if self.problems.is_empty() {
			Ok((module, declarations))
		} else {
			Err(ContractError {
				problems: self.problems,
			})
		}
	}
}

fn render_pending_types(
	module: &TypeModule,
	location: &str,
	pending: PendingTypeRefs,
	problems: &mut Vec<String>,
) -> TypesContract {
	let mut render = |type_ref: Option<TypeRef>, role: &str| {
		let type_ref = type_ref?;
		let resolved = match module.resolve_type_ref(&type_ref) {
			Ok(resolved) => resolved,
			Err(error) => {
				problems.push(format!("{location}: its {role} type {error}"));
				return None;
			}
		};
		match render_type_ref(&resolved) {
			Ok(text) => {
				let references = resolved.referenced_names();
				Some(TypeTextContract { text, references })
			}
			Err(error) => {
				problems.push(format!("{location}: its {role} type {error}"));
				None
			}
		}
	};
	TypesContract {
		input: render(pending.input, "input"),
		output: render(pending.output, "output"),
		error: render(pending.error, "declared error"),
	}
}

/// The problem, with its fix, of the definitions that export `name`. `keys`
/// are the definitions' keys. A derived type's key is its module path, its
/// name, and its phase, so the keys name the types' modules.
fn describe_conflict(name: &str, keys: &[String], conflict: SharedTypeNameConflict) -> String {
	let keys = keys.join(", ");
	match conflict {
		SharedTypeNameConflict::UnrelatedTypes => format!(
			"more than one Rust type in the contract is named {name} (definition keys {keys}); rename one of them"
		),
		SharedTypeNameConflict::FieldOptionalOnlyInSerializePhase { field_name } => format!(
			"the Rust type {name} (definition keys {keys}) can omit its field {field_name} as output but requires it as input; add #[serde(default)] to the field"
		),
		SharedTypeNameConflict::DivergentPhaseShape { member_name } => {
			let location = match member_name {
				Some(member_name) => format!(" at its field {member_name}"),
				None => String::new(),
			};
			format!(
				"the Rust type {name} (definition keys {keys}) has a different shape as input than as output{location}; declare separate input and output types"
			)
		}
	}
}

/// Describes the declarations as the build reads them, with their hash. The
/// declaration read and [`crate::App::load`] both call it, so the hash that
/// the build records and the hash that `load` compares come from one
/// computation.
pub(crate) fn describe<State>(
	views: &[ViewLoader<State>],
	endpoints: &[ApiEndpoint<State>],
) -> Result<DeclarationDescription, ContractError> {
	let mut collector = TypeCollector {
		registry: TypeRegistry::default(),
		problems: Vec::new(),
	};
	struct PendingViewLoader<'a> {
		location: String,
		pattern: &'static str,
		client_view_file: Option<String>,
		client_only_search_params: &'a [String],
		search_shape: Option<SearchShape>,
		types: PendingTypeRefs,
	}
	struct PendingApiEndpoint {
		location: String,
		api_endpoint_kind: ApiEndpointKind,
		method: String,
		pattern: &'static str,
		api_endpoint_input_kind: ApiEndpointInputKind,
		search_shape: Option<SearchShape>,
		types: PendingTypeRefs,
	}

	let mut pending_loaders = Vec::with_capacity(views.len());
	let mut client_views = Vec::new();
	for loader in views {
		let location = loader.describe();
		let describe_file = |file: &Path| file.to_string_lossy().replace('\\', "/");
		match &loader.kind {
			ViewLoaderKind::ServerLoader {
				server,
				client_view_file,
			} => {
				let client_view_file = client_view_file.as_deref().map(describe_file);
				let search_shape = (server.derive_search_shape_fn)().unwrap_or_else(|error| {
					collector
						.problems
						.push(format!("{location}: its search input {error}"));
					None
				});
				let types = collector.collect(&location, server.collect_types_fn);
				pending_loaders.push(PendingViewLoader {
					location,
					pattern: loader.pattern,
					client_view_file,
					client_only_search_params: &loader.client_only_search_params,
					search_shape,
					types,
				});
			}
			ViewLoaderKind::ClientOnly(file) => {
				let client_view_file = describe_file(file);
				if client_view_file.is_empty() {
					collector.problems.push(format!(
						"{location}: a client-only view declaration must specify a non-empty client view file"
					));
					continue;
				}
				client_views.push(ClientViewContract {
					location: Some(location),
					pattern: loader.pattern.to_owned(),
					client_view_file,
					client_only_search_params: loader.client_only_search_params.clone(),
				});
			}
		}
	}
	let mut pending_endpoints = Vec::with_capacity(endpoints.len());
	for endpoint in endpoints {
		let location = endpoint.describe();
		let input_kind = match (endpoint.determine_input_kind_fn)(&endpoint.method) {
			Ok(input_kind) => input_kind,
			Err(problem) => {
				collector.problems.push(format!("{location}: {problem}"));
				continue;
			}
		};
		let search_shape = if input_kind == ApiEndpointInputKind::Search {
			(endpoint.derive_search_shape_fn)()
				.map_err(|error| {
					collector
						.problems
						.push(format!("{location}: its search input {error}"))
				})
				.ok()
		} else {
			None
		};
		let types = collector.collect(&location, endpoint.collect_types_fn);
		pending_endpoints.push(PendingApiEndpoint {
			location,
			api_endpoint_kind: endpoint.kind,
			method: endpoint.method.as_str().to_owned(),
			pattern: endpoint.pattern,
			api_endpoint_input_kind: input_kind,
			search_shape,
			types,
		});
	}
	let (module, type_declarations) = collector.into_module_and_declarations()?;
	let mut render_problems = Vec::new();
	let mut view_loaders: Vec<ViewLoaderContract<SearchShape>> = pending_loaders
		.into_iter()
		.map(|pending| {
			let types = render_pending_types(
				&module,
				&pending.location,
				pending.types,
				&mut render_problems,
			);
			ViewLoaderContract {
				location: Some(pending.location),
				pattern: pending.pattern.to_owned(),
				client_view_file: pending.client_view_file,
				client_only_search_params: pending.client_only_search_params.to_vec(),
				search_shape: pending.search_shape,
				types,
			}
		})
		.collect();
	let mut api_endpoints: Vec<ApiEndpointContract<SearchShape>> = pending_endpoints
		.into_iter()
		.map(|pending| {
			let types = render_pending_types(
				&module,
				&pending.location,
				pending.types,
				&mut render_problems,
			);
			ApiEndpointContract {
				location: Some(pending.location),
				api_endpoint_kind: pending.api_endpoint_kind,
				method: pending.method,
				pattern: pending.pattern.to_owned(),
				api_endpoint_input_kind: pending.api_endpoint_input_kind,
				search_shape: pending.search_shape,
				types,
			}
		})
		.collect();
	if !render_problems.is_empty() {
		return Err(ContractError {
			problems: render_problems,
		});
	}
	view_loaders.sort_by(|left, right| left.pattern.cmp(&right.pattern));
	client_views.sort_by(|left, right| left.pattern.cmp(&right.pattern));
	api_endpoints.sort_by(|left, right| {
		(left.method.as_str(), left.pattern.as_str())
			.cmp(&(right.method.as_str(), right.pattern.as_str()))
	});
	let contract = DeclarationContractBody {
		format_version: CONTRACT_FORMAT_VERSION,
		type_declarations,
		view_loaders,
		client_views,
		api_endpoints,
	};
	let declarations_hash = compute_declarations_hash(&contract);
	Ok(DeclarationDescription {
		contract_file: DeclarationContractFile {
			declarations_hash,
			contract,
		},
	})
}

/// Atomically writes serialized declaration contract JSON to `path`.
pub(crate) fn write_contract_file(path: &Path, contract_json: &str) -> Result<(), String> {
	use primitives_rs::fs::{Dir, Durability, Permissions, RelativePath, WriteMode, WriteOptions};
	let parent = path
		.parent()
		.filter(|path| !path.as_os_str().is_empty())
		.unwrap_or(Path::new("."));
	let name = path
		.file_name()
		.ok_or_else(|| format!("contract destination must name a file: {}", path.display()))?;
	Dir::open(parent)
		.and_then(|dir| {
			dir.write_file_atomically(
				&RelativePath::new(name).map_err(std::io::Error::other)?,
				contract_json.as_bytes(),
				WriteOptions {
					permissions: Permissions::PlatformDefault,
					mode: WriteMode::IfChanged,
					durability: Durability::None,
				},
			)
			.map_err(std::io::Error::other)
		})
		.map_err(|error| {
			format!(
				"Vorma could not write its declaration contract to {}: {error}",
				path.display()
			)
		})?;
	Ok(())
}
