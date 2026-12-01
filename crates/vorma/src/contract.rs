//! The declaration contract: what `vorma-build` reads from the application's
//! declarations via [`crate::App::export_contract_json`] or
//! [`crate::App::export_contract_to_file`].
//!
//! The declarations hash identifies the declarations that the contract
//! describes. The build records it in the build directory, and
//! [`crate::App::load`] compares it with the hash of its own declarations.

use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;

use primitives_rs::tsgen::declarations::SharedTypeNameConflict;
use primitives_rs::tsgen::render::{render_local_type_def, render_type_ref};
use primitives_rs::tsgen::{ModuleError, PhaseNaming, TypeModule, TypeRef, TypeRegistry};
use serde::Serialize;

use crate::declarations::{ApiEndpointInputKind, ApiEndpointKind, HandlerTypeRefs, ViewLoaderKind};
use crate::plan::Declarations;
use crate::search::SearchShape;

/// The contract's format version, which the build checks.
const CONTRACT_FORMAT_VERSION: u32 = 1;

/// One TypeScript type expression and the named declarations that it
/// references directly.
#[derive(Serialize)]
struct TypeText {
	text: String,
	references: BTreeSet<String>,
}

/// One handler's TypeScript types. `null` means that the handler has no
/// input, no output, or no declared error.
#[derive(Serialize)]
struct TypesContract {
	input: Option<TypeText>,
	output: Option<TypeText>,
	error: Option<TypeText>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ViewLoaderContract<'a> {
	/// Where and how the application declared the loader, for messages.
	location: String,
	pattern: &'a str,
	#[serde(skip_serializing_if = "Option::is_none")]
	client_view_file: Option<String>,
	search_shape: Option<SearchShape>,
	types: TypesContract,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ClientViewContract<'a> {
	/// Where and how the application declared the client-only view, for messages.
	location: String,
	pattern: &'a str,
	client_view_file: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ApiEndpointContract<'a> {
	/// Where and how the application declared the endpoint, for messages.
	location: String,
	/// `query` or `mutation`.
	api_endpoint_kind: &'static str,
	method: String,
	pattern: &'a str,
	api_endpoint_input_kind: ApiEndpointInputKind,
	search_shape: Option<SearchShape>,
	types: TypesContract,
}

/// One named TypeScript declaration, a complete module-local `type`
/// statement, and the declarations that it references directly.
#[derive(Serialize)]
struct TypeDeclaration {
	name: String,
	declaration: String,
	references: BTreeSet<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DeclarationContract<'a> {
	format_version: u32,
	/// Named TypeScript declarations that the handler types reference, in
	/// name order.
	type_declarations: Vec<TypeDeclaration>,
	view_loaders: Vec<ViewLoaderContract<'a>>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	client_views: Vec<ClientViewContract<'a>>,
	api_endpoints: Vec<ApiEndpointContract<'a>>,
}

/// The contract as the build reads it: the declarations and their hash.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ContractFile<'contract, 'declarations> {
	/// BLAKE3, in lowercase hexadecimal, of the contract without its
	/// `location` fields. Loaders are sorted by pattern and endpoints by
	/// method and pattern, so moving or reordering declarations in the source
	/// does not change it.
	declarations_hash: &'contract str,
	#[serde(flatten)]
	contract: &'contract DeclarationContract<'declarations>,
}

/// The declarations as the build reads them.
pub(crate) struct DeclarationDescription {
	/// The contract file's JSON text.
	pub(crate) contract_json: String,
	/// The declarations hash that the contract carries.
	pub(crate) declarations_hash: String,
}

/// The hash of the contract's canonical form: its JSON without the
/// `location` fields, which hold source locations, and with all object keys
/// sorted lexicographically regardless of whether `serde_json/preserve_order`
/// is unified elsewhere in the workspace.
fn compute_declarations_hash(contract: &DeclarationContract<'_>) -> String {
	let mut canonical =
		serde_json::to_value(contract).expect("the declaration contract serializes");
	for list in ["viewLoaders", "clientViews", "apiEndpoints"] {
		let Some(declarations) = canonical
			.get_mut(list)
			.and_then(|value| value.as_array_mut())
		else {
			continue;
		};
		for declaration in declarations {
			declaration
				.as_object_mut()
				.expect("a declaration is an object")
				.remove("location");
		}
	}
	let sorted = CanonicalJsonValue::from_json(canonical);
	let text = serde_json::to_vec(&sorted).expect("the canonical contract serializes");
	blake3::hash(&text).to_hex().to_string()
}

/// JSON value whose object keys are always stored in a [`std::collections::BTreeMap`]
/// so canonical hashing is independent of Cargo's `serde_json/preserve_order` feature.
#[derive(Serialize)]
#[serde(untagged)]
enum CanonicalJsonValue {
	Null,
	Bool(bool),
	Number(serde_json::Number),
	String(String),
	Array(Vec<Self>),
	Object(std::collections::BTreeMap<String, Self>),
}

impl CanonicalJsonValue {
	fn from_json(value: serde_json::Value) -> Self {
		match value {
			serde_json::Value::Null => Self::Null,
			serde_json::Value::Bool(b) => Self::Bool(b),
			serde_json::Value::Number(n) => Self::Number(n),
			serde_json::Value::String(s) => Self::String(s),
			serde_json::Value::Array(items) => {
				Self::Array(items.into_iter().map(Self::from_json).collect())
			}
			serde_json::Value::Object(map) => Self::Object(
				map.into_iter()
					.map(|(k, v)| (k, Self::from_json(v)))
					.collect(),
			),
		}
	}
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
	) -> Result<(TypeModule, Vec<TypeDeclaration>), ContractError> {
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
			match render_local_type_def(def, &mut declaration) {
				Ok(()) => declarations.push(TypeDeclaration {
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
				Some(TypeText { text, references })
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
	declarations: &Declarations<State>,
) -> Result<DeclarationDescription, ContractError> {
	let mut collector = TypeCollector {
		registry: TypeRegistry::default(),
		problems: Vec::new(),
	};
	struct PendingViewLoader {
		location: String,
		pattern: &'static str,
		client_view_file: Option<String>,
		search_shape: Option<SearchShape>,
		types: PendingTypeRefs,
	}
	struct PendingApiEndpoint {
		location: String,
		api_endpoint_kind: &'static str,
		method: String,
		pattern: &'static str,
		api_endpoint_input_kind: ApiEndpointInputKind,
		search_shape: Option<SearchShape>,
		types: PendingTypeRefs,
	}

	let mut pending_loaders = Vec::with_capacity(declarations.view_loaders.len());
	let mut client_views = Vec::new();
	for loader in &declarations.view_loaders {
		let location = loader.describe();
		let client_view_file = loader
			.client_view_file
			.as_ref()
			.map(|path| path.to_string_lossy().replace('\\', "/"));
		match &loader.kind {
			ViewLoaderKind::ServerLoader(server) => {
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
					search_shape,
					types,
				});
			}
			ViewLoaderKind::ClientOnly => {
				let Some(client_view_file) = client_view_file else {
					collector.problems.push(format!(
						"{location}: a client-only view declaration must specify a client view file"
					));
					continue;
				};
				if client_view_file.is_empty() {
					collector.problems.push(format!(
						"{location}: a client-only view declaration must specify a non-empty client view file"
					));
					continue;
				}
				client_views.push(ClientViewContract {
					location,
					pattern: loader.pattern,
					client_view_file,
				});
			}
		}
	}
	let mut pending_endpoints = Vec::with_capacity(declarations.api_endpoints.len());
	for endpoint in &declarations.api_endpoints {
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
			api_endpoint_kind: match endpoint.kind {
				ApiEndpointKind::Query => "query",
				ApiEndpointKind::Mutation => "mutation",
			},
			method: endpoint.method.as_str().to_owned(),
			pattern: endpoint.pattern,
			api_endpoint_input_kind: input_kind,
			search_shape,
			types,
		});
	}
	let (module, type_declarations) = collector.into_module_and_declarations()?;
	let mut render_problems = Vec::new();
	let mut view_loaders: Vec<ViewLoaderContract> = pending_loaders
		.into_iter()
		.map(|pending| {
			let types = render_pending_types(
				&module,
				&pending.location,
				pending.types,
				&mut render_problems,
			);
			ViewLoaderContract {
				location: pending.location,
				pattern: pending.pattern,
				client_view_file: pending.client_view_file,
				search_shape: pending.search_shape,
				types,
			}
		})
		.collect();
	let mut api_endpoints: Vec<ApiEndpointContract<'_>> = pending_endpoints
		.into_iter()
		.map(|pending| {
			let types = render_pending_types(
				&module,
				&pending.location,
				pending.types,
				&mut render_problems,
			);
			ApiEndpointContract {
				location: pending.location,
				api_endpoint_kind: pending.api_endpoint_kind,
				method: pending.method,
				pattern: pending.pattern,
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
	view_loaders.sort_by(|left, right| left.pattern.cmp(right.pattern));
	client_views.sort_by(|left, right| left.pattern.cmp(right.pattern));
	api_endpoints.sort_by(|left, right| {
		(left.method.as_str(), left.pattern).cmp(&(right.method.as_str(), right.pattern))
	});
	let contract = DeclarationContract {
		format_version: CONTRACT_FORMAT_VERSION,
		type_declarations,
		view_loaders,
		client_views,
		api_endpoints,
	};
	let declarations_hash = compute_declarations_hash(&contract);
	let contract_json = serde_json::to_string(&ContractFile {
		declarations_hash: &declarations_hash,
		contract: &contract,
	})
	.expect("the declaration contract serializes");
	Ok(DeclarationDescription {
		contract_json,
		declarations_hash,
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
