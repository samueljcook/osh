//! The request plan: one build's client views and the application's
//! declarations compiled into matchers. One nested matcher covers every view
//! position that has a loader, a client view, or both. One flat matcher per
//! method covers endpoints, and one flat matcher per task middleware covers
//! its own patterns.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use http::Method;
use primitives_rs::path_matcher::{
	FlatMatcher, FlatPattern, NestedMatcher, NestedPattern, Pattern, PatternComparison, Segment,
	compare_matching_patterns, patterns_can_match_one_path,
};
use vorma_contract::contract::{
	INDEX_SEGMENT, ImmediatePackContract, ImmediatePackMetadata, SPLAT_SEGMENT, TransitionMode,
	is_valid_immediate_pack_id, is_valid_visibility_scope,
};
use vorma_contract::search::{ChainSearchOwner, SearchOwnerKind, find_chain_search_collisions};
use vorma_contract::{
	PathWireError, compile_api_pattern, compile_view_pattern, decode_path_segment,
	view_ancestor_chains,
};

use crate::build_output::{BuildOutputError, BuildSnapshot, ClientModule, RuntimeMode};
use crate::declarations::{
	ApiEndpoint, ApiEndpointInputKind, ApiEndpointKind, FormInputLimits, ImmediatePackDeclaration,
	MiddlewarePatternFilter, NotFoundView, NotFoundViewKind, ServerNotFoundLoader,
	ServerViewLoader, TaskMiddleware, ViewLoader, ViewLoaderKind,
};
use crate::pattern::DecodedMatch;
use crate::search::SearchShape;

/// The application's declarations, shared by every plan.
pub(crate) struct Declarations<State> {
	pub(crate) task_middlewares: Vec<TaskMiddleware<State>>,
	pub(crate) view_loaders: Vec<ViewLoader<State>>,
	pub(crate) not_found_view: Option<NotFoundView<State>>,
	pub(crate) api_endpoints: Vec<ApiEndpoint<State>>,
	pub(crate) immediate_packs: Vec<ImmediatePackDeclaration>,
}

/// Compiled dedicated in-layout not-found view node.
pub(crate) struct NotFoundViewNode<State> {
	pub(crate) kind: NotFoundViewNodeKind<State>,
}

/// What defines a compiled not-found view position.
pub(crate) enum NotFoundViewNodeKind<State> {
	Loader(Arc<ServerNotFoundLoader<State>>),
	ClientView(ClientModule),
	LoaderAndClientView {
		loader: Arc<ServerNotFoundLoader<State>>,
		client_view_module: ClientModule,
	},
}

impl<State> NotFoundViewNode<State> {
	pub(crate) fn loader(&self) -> Option<&Arc<ServerNotFoundLoader<State>>> {
		match &self.kind {
			NotFoundViewNodeKind::Loader(loader)
			| NotFoundViewNodeKind::LoaderAndClientView { loader, .. } => Some(loader),
			NotFoundViewNodeKind::ClientView(_) => None,
		}
	}

	pub(crate) fn client_view_module(&self) -> Option<&ClientModule> {
		match &self.kind {
			NotFoundViewNodeKind::ClientView(module)
			| NotFoundViewNodeKind::LoaderAndClientView {
				client_view_module: module,
				..
			} => Some(module),
			NotFoundViewNodeKind::Loader(_) => None,
		}
	}
}

/// A view loader with its server handler metadata and search shape.
pub(crate) struct ViewLoaderNode<State> {
	pub(crate) pattern: &'static str,
	location: &'static std::panic::Location<'static>,
	pub(crate) server: ServerViewLoader<State>,
	pub(crate) search: Option<SearchShape>,
}

/// A view's validated client-only search contract.
pub(crate) struct ClientOnlySearchNode {
	pub(crate) pattern: &'static str,
	pub(crate) shape: SearchShape,
	pub(crate) is_search_input_valid_fn: fn(serde_json::Value) -> bool,
}

/// One view: a loader, a client definition, or both. A view that defines no
/// explicit component, such as one with a loader and no client definition or a
/// client definition without a `component`, is a pass-through view: the client
/// renders its child in its place.
pub(crate) struct ViewNode<State> {
	/// The authored identity exposed to application and browser code.
	pub(crate) pattern: &'static str,
	pub(crate) compiled_pattern: NestedPattern,
	pub(crate) kind: ViewKind<State>,
	/// The loaders at and above this position with search fields that compose
	/// into its input, outermost first.
	pub(crate) search_owners: Vec<Arc<ViewLoaderNode<State>>>,
	/// Validated client-only search contract declared on this view position.
	pub(crate) client_only_search: Option<Arc<ClientOnlySearchNode>>,
	/// The client-only search contracts at and above this position, outermost first.
	pub(crate) client_only_search_owners: Vec<Arc<ClientOnlySearchNode>>,
	/// Whether requests matching this view (or its descendants) reject unknown
	/// query parameter keys with HTTP 400.
	pub(crate) reject_unknown_search_params: bool,
	/// Navigation transition mode declared for this view.
	pub(crate) transition_mode: TransitionMode,
	/// Sorted, deduplicated visibility scopes resolved for this view.
	#[allow(dead_code)]
	pub(crate) visibility_scopes: Vec<String>,
}

/// What defines a view position.
pub(crate) enum ViewKind<State> {
	/// A view loader without a view module in the build.
	Loader(Arc<ViewLoaderNode<State>>),
	/// A view module of the build without a view loader.
	ClientView(ClientModule),
	/// A view loader and the build's view module of its pattern.
	LoaderAndClientView {
		loader: Arc<ViewLoaderNode<State>>,
		client_view_module: ClientModule,
	},
}

impl<State> ViewKind<State> {
	pub(crate) fn loader(&self) -> Option<&Arc<ViewLoaderNode<State>>> {
		match self {
			Self::Loader(loader) | Self::LoaderAndClientView { loader, .. } => Some(loader),
			Self::ClientView(_) => None,
		}
	}

	pub(crate) fn client_view_module(&self) -> Option<&ClientModule> {
		match self {
			Self::ClientView(client_view_module)
			| Self::LoaderAndClientView {
				client_view_module, ..
			} => Some(client_view_module),
			Self::Loader(_) => None,
		}
	}
}

pub(crate) struct ApiEndpointNode<State> {
	pub(crate) compiled_pattern: FlatPattern,
	pub(crate) declaration: ApiEndpoint<State>,
	pub(crate) input: ApiEndpointInputPlan,
}

/// How Vorma reads an endpoint's input.
pub(crate) enum ApiEndpointInputPlan {
	/// The endpoint reads no input.
	None,
	/// A `GET` endpoint reads the query with this search shape.
	Search(SearchShape),
	/// The endpoint reads a JSON body.
	Json,
	/// The endpoint reads a form body with these limits.
	FormData(FormInputLimits),
}

impl<State> ApiEndpointNode<State> {
	pub(crate) fn search_shape(&self) -> Option<&SearchShape> {
		match &self.input {
			ApiEndpointInputPlan::Search(shape) => Some(shape),
			ApiEndpointInputPlan::None
			| ApiEndpointInputPlan::Json
			| ApiEndpointInputPlan::FormData(_) => None,
		}
	}
}

pub(crate) struct MiddlewareNode<State> {
	pub(crate) declaration: TaskMiddleware<State>,
	/// The patterns that the middleware lists, joined with spaces, as its
	/// reports name them.
	pub(crate) pattern: Arc<str>,
	paths: MiddlewarePaths,
}

/// The request paths that task middleware runs for.
enum MiddlewarePaths {
	/// Every path, because the middleware lists no patterns.
	Every,
	/// The paths that match one of the middleware's patterns.
	Matching(FlatMatcher<()>),
}

/// One matched view position and the params and splat values of its own pattern.
pub(crate) struct ViewPosition<'plan, State> {
	pub(crate) node: &'plan ViewNode<State>,
	pub(crate) decoded_match: DecodedMatch,
}

/// The target of a request that matches a Vorma pattern.
pub(crate) enum ClassifiedRequest<'plan, State> {
	ApiEndpoint {
		node: &'plan ApiEndpointNode<State>,
		decoded_match: DecodedMatch,
	},
	/// Outermost to innermost.
	View {
		positions: Vec<ViewPosition<'plan, State>>,
	},
}

pub(crate) struct Plan<State> {
	pub(crate) snapshot: Arc<BuildSnapshot>,
	view_nodes: Vec<ViewNode<State>>,
	view_matcher: NestedMatcher<usize>,
	view_by_authored_pattern: HashMap<&'static str, usize>,
	pub(crate) not_found_view: Option<NotFoundViewNode<State>>,
	api_endpoint_nodes: Vec<ApiEndpointNode<State>>,
	api_endpoint_matchers: HashMap<Method, FlatMatcher<usize>>,
	api_endpoint_by_method_and_pattern: HashMap<(Method, &'static str), usize>,
	middleware: Vec<MiddlewareNode<State>>,
}

/// The plan for the current build, shared by the handler and the loaded app.
/// In development, a new build gets a new plan when the handler first sees it.
pub(crate) struct CurrentPlan<State>(PlanSource<State>);

enum PlanSource<State> {
	Production(Arc<Plan<State>>),
	Development {
		declarations: Declarations<State>,
		state: Mutex<PlanState<State>>,
	},
}

enum PlanState<State> {
	/// The latest build that a request read has this plan.
	Ready { plan: Arc<Plan<State>> },
	/// The latest build that a request read cannot be served. `plan` is the
	/// plan of the build before it.
	Rejected {
		plan: Arc<Plan<State>>,
		rejection: BuildRejection,
	},
}

/// The latest development build that the application service inspected could not be read or planned.
#[derive(Clone, Debug)]
pub struct UnavailableBuildError {
	cause: Arc<dyn std::error::Error + Send + Sync>,
}

impl fmt::Display for UnavailableBuildError {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(
			formatter,
			"Vorma rejects the latest development build: {}",
			self.cause
		)
	}
}

impl std::error::Error for UnavailableBuildError {
	fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
		Some(self.cause.as_ref())
	}
}

/// Why the latest development build cannot be served.
enum BuildRejection {
	/// Its metadata cannot be read.
	Build(Arc<BuildOutputError>),
	/// It cannot form a plan. The snapshot and the error are kept so that
	/// Vorma neither plans nor reports the same snapshot again.
	Plan {
		snapshot: Arc<BuildSnapshot>,
		error: Arc<PlanError>,
	},
}

impl<State> PlanState<State> {
	fn plan(&self) -> &Arc<Plan<State>> {
		match self {
			Self::Ready { plan } | Self::Rejected { plan, .. } => plan,
		}
	}
}

impl<State: Send + Sync + 'static> CurrentPlan<State> {
	pub(crate) fn new(plan: Arc<Plan<State>>, declarations: Declarations<State>) -> Self {
		Self(match plan.snapshot.metadata.runtime_mode {
			RuntimeMode::Prod => PlanSource::Production(plan),
			RuntimeMode::Dev => PlanSource::Development {
				declarations,
				state: Mutex::new(PlanState::Ready { plan }),
			},
		})
	}

	/// Returns the most recent valid plan without failing on a rejected
	/// development build. In production the loaded plan is immutable.
	pub(crate) fn read_latest_valid_plan(&self) -> Arc<Plan<State>> {
		match &self.0 {
			PlanSource::Production(plan) => Arc::clone(plan),
			PlanSource::Development { state, .. } => {
				Arc::clone(state.lock().unwrap_or_else(PoisonError::into_inner).plan())
			}
		}
	}

	/// The plan of the latest build that a request read, or the reason that
	/// Vorma rejects that build.
	pub(crate) fn read_serving_plan(&self) -> Result<Arc<Plan<State>>, UnavailableBuildError> {
		let state = match &self.0 {
			PlanSource::Production(plan) => return Ok(Arc::clone(plan)),
			PlanSource::Development { state, .. } => {
				state.lock().unwrap_or_else(PoisonError::into_inner)
			}
		};
		match &*state {
			PlanState::Ready { plan } => Ok(Arc::clone(plan)),
			PlanState::Rejected {
				rejection: BuildRejection::Build(error),
				..
			} => Err(UnavailableBuildError {
				cause: error.clone(),
			}),
			PlanState::Rejected {
				rejection: BuildRejection::Plan { error, .. },
				..
			} => Err(UnavailableBuildError {
				cause: error.clone(),
			}),
		}
	}

	/// The plan for `snapshot`: the current plan when it was compiled from
	/// that snapshot, and otherwise a new plan, which becomes the current one.
	/// A snapshot that cannot form a plan is reported to the log once, and
	/// later calls with the same snapshot return the same error.
	pub(crate) fn update(
		&self,
		build: Result<Arc<BuildSnapshot>, Arc<BuildOutputError>>,
	) -> Option<Arc<Plan<State>>> {
		let (mut state, declarations) = match &self.0 {
			PlanSource::Production(plan) => return Some(Arc::clone(plan)),
			PlanSource::Development {
				state,
				declarations,
			} => (
				state.lock().unwrap_or_else(PoisonError::into_inner),
				declarations,
			),
		};
		let snapshot = match build {
			Ok(snapshot) => snapshot,
			Err(error) => {
				*state = PlanState::Rejected {
					plan: Arc::clone(state.plan()),
					rejection: BuildRejection::Build(error),
				};
				return None;
			}
		};
		if Arc::ptr_eq(&state.plan().snapshot, &snapshot) {
			let plan = Arc::clone(state.plan());
			if matches!(*state, PlanState::Rejected { .. }) {
				*state = PlanState::Ready {
					plan: Arc::clone(&plan),
				};
			}
			return Some(plan);
		}
		if let PlanState::Rejected {
			rejection: BuildRejection::Plan {
				snapshot: failed, ..
			},
			..
		} = &*state
			&& Arc::ptr_eq(failed, &snapshot)
		{
			return None;
		}
		match Plan::compile(declarations, Arc::clone(&snapshot)) {
			Ok(plan) => {
				let plan = Arc::new(plan);
				*state = PlanState::Ready {
					plan: Arc::clone(&plan),
				};
				Some(plan)
			}
			Err(error) => {
				tracing::error!(error = %error, "Vorma could not plan the new build");
				let error = Arc::new(error);
				*state = PlanState::Rejected {
					plan: Arc::clone(state.plan()),
					rejection: BuildRejection::Plan { snapshot, error },
				};
				None
			}
		}
	}
}

/// The declarations or the build's client views cannot form a plan.
#[derive(Debug)]
pub(crate) struct PlanError {
	pub(crate) problems: Vec<String>,
}

impl fmt::Display for PlanError {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str("the Vorma app's declarations are invalid:")?;
		for problem in &self.problems {
			write!(formatter, "\n- {problem}")?;
		}
		Ok(())
	}
}

impl std::error::Error for PlanError {}

/// Methods that an endpoint may declare. A `HEAD` request is answered as the
/// `GET` request for its URL.
fn is_api_endpoint_method(method: &Method) -> bool {
	[
		Method::GET,
		Method::POST,
		Method::PUT,
		Method::PATCH,
		Method::DELETE,
		Method::OPTIONS,
	]
	.contains(method)
}

struct MiddlewareFilterCheck<'a> {
	middleware_index: usize,
	authored: &'a str,
	is_subtree: bool,
	compiled: Vec<FlatPattern>,
}

fn compile_endpoints<State>(
	declarations: &[ApiEndpoint<State>],
	problems: &mut Vec<String>,
) -> Vec<ApiEndpointNode<State>> {
	let mut endpoints = Vec::new();
	for declaration in declarations {
		let describe_declaration = || declaration.describe();
		if !is_api_endpoint_method(&declaration.method) {
			problems.push(format!(
				"{}: {} is not an endpoint method",
				describe_declaration(),
				declaration.method
			));
			continue;
		}
		if declaration.kind == ApiEndpointKind::Mutation && declaration.method == Method::GET {
			problems.push(format!(
				"{}: a mutation endpoint cannot use GET because GET must be safe",
				describe_declaration()
			));
			continue;
		}
		if !crate::declarations::endpoint_requires_cross_origin_protection(
			declaration.kind,
			&declaration.method,
		) && declaration.allow_cross_origin
		{
			problems.push(format!(
				"{}: allow_cross_origin applies only to a mutation or non-safe-method endpoint",
				describe_declaration()
			));
		}
		if declaration.reject_unknown_search_params && declaration.method != Method::GET {
			problems.push(format!(
				"{}: reject_unknown_search_params applies only to GET endpoints",
				describe_declaration()
			));
		}
		let input_kind = match (declaration.determine_input_kind_fn)(&declaration.method) {
			Ok(input_kind) => input_kind,
			Err(problem) => {
				problems.push(format!("{}: {problem}", describe_declaration()));
				continue;
			}
		};
		if input_kind != ApiEndpointInputKind::FormData && declaration.form_input_limits.is_some() {
			problems.push(format!(
				"{}: set_form_input_limits applies only to an endpoint with FormInput input, and this endpoint has no form input",
				describe_declaration()
			));
		}
		let input = match input_kind {
			ApiEndpointInputKind::None => ApiEndpointInputPlan::None,
			ApiEndpointInputKind::Json => ApiEndpointInputPlan::Json,
			ApiEndpointInputKind::Search => match (declaration.derive_search_shape_fn)() {
				Ok(search) => ApiEndpointInputPlan::Search(search),
				Err(error) => {
					problems.push(format!(
						"{}: its search input {error}",
						describe_declaration()
					));
					continue;
				}
			},
			ApiEndpointInputKind::FormData => match &declaration.form_input_limits {
				Some(limits) => ApiEndpointInputPlan::FormData(limits.clone()),
				None => {
					problems.push(format!(
						"{}: an endpoint with FormInput input must state its form limits with set_form_input_limits",
						describe_declaration()
					));
					continue;
				}
			},
		};
		match compile_api_pattern(declaration.pattern) {
			Ok(compiled_pattern) => endpoints.push(ApiEndpointNode {
				compiled_pattern,
				declaration: declaration.clone(),
				input,
			}),
			Err(error) => problems.push(format!("{}: {error}", describe_declaration())),
		}
	}
	endpoints
}

fn compile_middlewares<'a, State>(
	declarations: &'a [TaskMiddleware<State>],
	problems: &mut Vec<String>,
) -> (Vec<MiddlewareNode<State>>, Vec<MiddlewareFilterCheck<'a>>) {
	let splat_suffix = format!("/{SPLAT_SEGMENT}");
	let mut middleware = Vec::new();
	let mut middleware_patterns = Vec::new();
	for (middleware_index, declaration) in declarations.iter().enumerate() {
		let paths = match &declaration.patterns {
			None => Some(MiddlewarePaths::Every),
			Some(filters) => {
				let mut registered: Vec<(String, FlatPattern)> = Vec::new();
				for filter in filters {
					match filter {
						MiddlewarePatternFilter::Exact(pattern) => {
							match compile_api_pattern(pattern) {
								Ok(compiled) => {
									middleware_patterns.push(MiddlewareFilterCheck {
										middleware_index,
										authored: pattern.as_str(),
										is_subtree: false,
										compiled: vec![compiled.clone()],
									});
									registered.push((pattern.clone(), compiled));
								}
								Err(error) => problems.push(format!(
									"{}, pattern {pattern:?}: {error}",
									declaration.describe()
								)),
							}
						}
						MiddlewarePatternFilter::Subtree(prefix) => {
							if prefix.ends_with(&splat_suffix) {
								problems.push(format!(
									"{}, subtree {prefix:?}: pass the subtree prefix without a trailing `{splat_suffix}` (set_subtrees already covers both the prefix and its descendants)",
									declaration.describe()
								));
								continue;
							}
							let normalized = match prefix.strip_suffix('/') {
								Some(stripped)
									if !stripped.is_empty() && !stripped.ends_with('/') =>
								{
									stripped
								}
								_ => prefix.as_str(),
							};
							let descendant = if normalized == "/" {
								splat_suffix.clone()
							} else {
								format!("{normalized}{splat_suffix}")
							};
							match (
								compile_api_pattern(normalized),
								compile_api_pattern(&descendant),
							) {
								(Ok(root_compiled), Ok(descendant_compiled)) => {
									middleware_patterns.push(MiddlewareFilterCheck {
										middleware_index,
										authored: prefix.as_str(),
										is_subtree: true,
										compiled: vec![
											root_compiled.clone(),
											descendant_compiled.clone(),
										],
									});
									registered.push((normalized.to_owned(), root_compiled));
									registered.push((descendant, descendant_compiled));
								}
								(root_result, descendant_result) => {
									if let Err(error) = root_result {
										problems.push(format!(
											"{}, subtree {prefix:?}: {error}",
											declaration.describe()
										));
									} else if let Err(error) = descendant_result {
										problems.push(format!(
											"{}, subtree {prefix:?}: {error}",
											declaration.describe()
										));
									}
								}
							}
						}
					}
				}
				match FlatMatcher::new(
					registered
						.iter()
						.map(|(_, compiled)| (compiled.clone(), ())),
				) {
					Ok(matcher) => Some(MiddlewarePaths::Matching(matcher)),
					Err(error) => {
						for duplicate in &error.duplicates {
							problems.push(format!(
								"{}, pattern {:?}: it matches the same paths as the pattern {:?} that the middleware lists before it",
								declaration.describe(),
								registered[duplicate.later_index].0,
								registered[duplicate.earlier_index].0
							));
						}
						None
					}
				}
			}
		};
		if let Some(methods) = &declaration.methods {
			for method in methods {
				if *method == Method::HEAD {
					problems.push(format!(
						"{}: a HEAD request selects middleware as the GET request for its URL, so list GET instead of HEAD",
						declaration.describe()
					));
				} else if !is_api_endpoint_method(method) {
					problems.push(format!(
						"{}: Vorma does not handle {method} requests, so middleware never runs for them",
						declaration.describe()
					));
				}
			}
		}
		if let Some(paths) = paths {
			let label = declaration
				.patterns
				.as_deref()
				.unwrap_or_default()
				.iter()
				.map(MiddlewarePatternFilter::label)
				.collect::<Vec<_>>()
				.join(" ");
			middleware.push(MiddlewareNode {
				pattern: Arc::from(label),
				declaration: declaration.clone(),
				paths,
			});
		}
	}
	(middleware, middleware_patterns)
}

fn check_unused_middlewares<State>(
	declarations: &[TaskMiddleware<State>],
	middleware_patterns: &[MiddlewareFilterCheck<'_>],
	view_nodes: &[ViewNode<State>],
	endpoints: &[ApiEndpointNode<State>],
	problems: &mut Vec<String>,
) {
	let mut selects_nothing: Vec<bool> = declarations
		.iter()
		.map(|declaration| {
			declaration.patterns.as_ref().is_some_and(Vec::is_empty)
				|| declaration.methods.as_ref().is_some_and(Vec::is_empty)
		})
		.collect();
	for (index, declaration) in declarations.iter().enumerate() {
		if declaration.allow_unused || selects_nothing[index] {
			continue;
		}
		if let Some(methods) = &declaration.methods
			&& !methods.is_empty()
			&& !has_target_for_methods(declaration, view_nodes, endpoints)
		{
			let method_names: Vec<_> = methods.iter().map(Method::as_str).collect();
			let pages = if methods.contains(&Method::GET) {
				"and no page exists"
			} else {
				"and pages are selected only by GET"
			};
			problems.push(format!(
				"{}: no API endpoint has one of this middleware's methods ({}) {pages}, so the middleware never runs",
				declaration.describe(),
				method_names.join(", ")
			));
			selects_nothing[index] = true;
		}
	}
	for check in middleware_patterns {
		let declaration = &declarations[check.middleware_index];
		// Middleware with methods that select no target is reported once above.
		if declaration.allow_unused || selects_nothing[check.middleware_index] {
			continue;
		}
		let matches_any = check.compiled.iter().any(|filter| {
			is_filter_applicable(declaration, filter.as_pattern(), view_nodes, endpoints)
		});
		if !matches_any {
			if check.is_subtree {
				problems.push(format!(
					"{}, subtree {:?}: no page and no API endpoint that this middleware's methods select matches any path in this subtree, so the middleware never runs for it",
					declaration.describe(),
					check.authored
				));
			} else {
				problems.push(format!(
					"{}, pattern {:?}: no page and no API endpoint that this middleware's methods select matches any path of this pattern, so the middleware never runs for it",
					declaration.describe(),
					check.authored
				));
			}
		}
	}
}

fn check_get_endpoint_view_ties<State>(
	view_nodes: &[ViewNode<State>],
	endpoints: &[ApiEndpointNode<State>],
	problems: &mut Vec<String>,
) {
	let mut get_endpoints = endpoints
		.iter()
		.filter(|node| node.declaration.method == Method::GET)
		.peekable();
	if get_endpoints.peek().is_none() {
		return;
	}
	let mut views_by_match = HashMap::new();
	for view in view_nodes {
		views_by_match
			.entry(view.compiled_pattern.as_pattern().match_tie_key())
			.or_insert_with(Vec::new)
			.push(view.pattern);
	}
	for node in get_endpoints {
		if let Some(patterns) =
			views_by_match.get(&node.compiled_pattern.as_pattern().match_tie_key())
		{
			for pattern in patterns {
				problems.push(format!(
					"{}: this endpoint and the view pattern {pattern:?} can match the same path, and neither pattern is more specific than the other",
					node.declaration.describe()
				));
			}
		}
	}
}

struct CompiledPlanParts<State> {
	view_nodes: Vec<ViewNode<State>>,
	view_matcher: NestedMatcher<usize>,
	view_by_authored_pattern: HashMap<&'static str, usize>,
	not_found_view: Option<NotFoundViewNode<State>>,
	api_endpoint_nodes: Vec<ApiEndpointNode<State>>,
	api_endpoint_matchers: HashMap<Method, FlatMatcher<usize>>,
	api_endpoint_by_method_and_pattern: HashMap<(Method, &'static str), usize>,
	middleware: Vec<MiddlewareNode<State>>,
}

impl<State> Plan<State> {
	pub(crate) fn compile(
		declarations: &Declarations<State>,
		snapshot: Arc<BuildSnapshot>,
	) -> Result<Self, PlanError> {
		let parts = Self::compile_parts(
			declarations,
			&snapshot.metadata.client_views,
			snapshot.metadata.not_found_view.as_ref(),
			Some(&snapshot.metadata.immediate_packs),
		)?;
		Ok(Self {
			snapshot,
			view_nodes: parts.view_nodes,
			view_matcher: parts.view_matcher,
			view_by_authored_pattern: parts.view_by_authored_pattern,
			not_found_view: parts.not_found_view,
			api_endpoint_nodes: parts.api_endpoint_nodes,
			api_endpoint_matchers: parts.api_endpoint_matchers,
			api_endpoint_by_method_and_pattern: parts.api_endpoint_by_method_and_pattern,
			middleware: parts.middleware,
		})
	}

	/// Runs all plan validation checks against `client_views` without requiring a
	/// full [`BuildSnapshot`].
	pub(crate) fn check_declarations(
		declarations: &Declarations<State>,
		client_views: &std::collections::BTreeMap<String, ClientModule>,
		not_found_view_module: Option<&ClientModule>,
	) -> Result<(), PlanError> {
		Self::compile_parts(declarations, client_views, not_found_view_module, None).map(|_| ())
	}

	fn compile_parts(
		declarations: &Declarations<State>,
		client_views: &std::collections::BTreeMap<String, ClientModule>,
		not_found_view_module: Option<&ClientModule>,
		immediate_packs_metadata: Option<&BTreeMap<String, ImmediatePackMetadata>>,
	) -> Result<CompiledPlanParts<State>, PlanError> {
		let mut problems = Vec::new();
		let mut view_nodes =
			build_view_nodes(&declarations.view_loaders, client_views, &mut problems);
		let not_found_view = build_not_found_view_node(
			declarations.not_found_view.as_ref(),
			not_found_view_module,
			&mut problems,
		);
		let endpoints = compile_endpoints(&declarations.api_endpoints, &mut problems);
		let (middleware, middleware_patterns) =
			compile_middlewares(&declarations.task_middlewares, &mut problems);

		let chains = view_ancestor_chains(view_nodes.iter().map(|node| &node.compiled_pattern));
		link_search_owners(&mut view_nodes, &chains);
		check_chain_search_collisions(&view_nodes, &chains, &mut problems);
		let resolved_visibility = resolve_visibility_and_validate_packs(
			&declarations.task_middlewares,
			&declarations.view_loaders,
			declarations.not_found_view.is_some(),
			&declarations.immediate_packs,
			Some(client_views),
			immediate_packs_metadata,
			&mut problems,
		);
		for node in &mut view_nodes {
			if let Some(scopes) = resolved_visibility.view_scopes_by_pattern.get(node.pattern) {
				node.visibility_scopes = scopes.clone();
			}
		}
		let view_registrations: Vec<_> = view_nodes
			.iter()
			.map(|node| (node.pattern, node.compiled_pattern.as_pattern()))
			.collect();
		for conflict in find_param_conflicts(&view_registrations) {
			problems.push(format!("view patterns: {conflict}"));
		}
		let view_matcher = NestedMatcher::new(
			view_nodes
				.iter()
				.enumerate()
				.map(|(index, node)| (node.compiled_pattern.clone(), index)),
		)
		.map_err(|error| {
			for duplicate in &error.duplicates {
				problems.push(format!(
					"view patterns: {:?} matches the same paths as {:?}",
					view_nodes[duplicate.later_index].pattern,
					view_nodes[duplicate.earlier_index].pattern
				));
			}
		});
		check_unused_middlewares(
			&declarations.task_middlewares,
			&middleware_patterns,
			&view_nodes,
			&endpoints,
			&mut problems,
		);
		let mut registrations_by_method: Vec<(Method, Vec<(FlatPattern, usize)>)> = Vec::new();
		for (index, node) in endpoints.iter().enumerate() {
			let method = &node.declaration.method;
			let registration = (node.compiled_pattern.clone(), index);
			match registrations_by_method
				.iter_mut()
				.find(|(existing, _)| existing == method)
			{
				Some((_, registrations)) => registrations.push(registration),
				None => registrations_by_method.push((method.clone(), vec![registration])),
			}
		}
		let api_endpoint_matchers: Vec<_> = registrations_by_method
			.into_iter()
			.map(|(method, registrations)| {
				let endpoint_indexes: Vec<usize> =
					registrations.iter().map(|(_, index)| *index).collect();
				let matcher = FlatMatcher::new(registrations).map_err(|error| {
					for duplicate in &error.duplicates {
						let later = &endpoints[endpoint_indexes[duplicate.later_index]];
						let earlier = &endpoints[endpoint_indexes[duplicate.earlier_index]];
						problems.push(format!(
							"{}: another API endpoint has the same method and the pattern {:?}, which matches the same paths",
							later.declaration.describe(),
							earlier.declaration.pattern
						));
					}
				});
				(method, matcher)
			})
			.collect();
		check_get_endpoint_view_ties(&view_nodes, &endpoints, &mut problems);
		if !problems.is_empty() {
			return Err(PlanError { problems });
		}

		let Ok(view_matcher) = view_matcher else {
			unreachable!("a view matcher that cannot be built adds a problem");
		};
		let api_endpoint_matchers = api_endpoint_matchers
			.into_iter()
			.map(|(method, matcher)| {
				let Ok(matcher) = matcher else {
					unreachable!("an endpoint matcher that cannot be built adds a problem");
				};
				(method, matcher)
			})
			.collect();
		let api_endpoint_nodes = endpoints;
		Ok(CompiledPlanParts {
			view_by_authored_pattern: view_nodes
				.iter()
				.enumerate()
				.map(|(index, node)| (node.pattern, index))
				.collect(),
			view_nodes,
			view_matcher,
			not_found_view,
			api_endpoint_by_method_and_pattern: api_endpoint_nodes
				.iter()
				.enumerate()
				.map(|(index, node)| {
					(
						(node.declaration.method.clone(), node.declaration.pattern),
						index,
					)
				})
				.collect(),
			api_endpoint_nodes,
			api_endpoint_matchers,
			middleware,
		})
	}

	/// A request belongs to the endpoint with the method and pattern that match it. A
	/// `GET` request can also belong to a view pattern; when both match, the more
	/// specific pattern wins, by [`compare_matching_patterns`]. Plan
	/// compilation rejects a `GET` endpoint and a view pattern that can match
	/// one path and that are equally specific, so no tie occurs.
	/// `None` for a request that matches no pattern.
	pub(crate) fn classify(
		&self,
		method: &Method,
		path: &str,
	) -> Result<Option<ClassifiedRequest<'_, State>>, PathWireError> {
		let endpoint = self
			.api_endpoint_matchers
			.get(method)
			.and_then(|matcher| matcher.find_best_match(path));
		let view = if method == Method::GET {
			self.view_matcher.find_nested_matches(path)
		} else {
			None
		};
		if let Some(endpoint) = endpoint {
			let wins = view
				.as_ref()
				.and_then(|matches| matches.last())
				.is_none_or(|leaf| {
					compare_matching_patterns(PatternComparison {
						left: endpoint.pattern,
						right: leaf.pattern,
					}) != Ordering::Greater
				});
			if wins {
				return Ok(Some(ClassifiedRequest::ApiEndpoint {
					node: &self.api_endpoint_nodes[*endpoint.value],
					decoded_match: decode_match(&endpoint.params, &endpoint.splat_values)?,
				}));
			}
		}
		let Some(matches) = view else {
			return Ok(None);
		};
		let mut positions = Vec::with_capacity(matches.len());
		for matched in matches {
			positions.push(ViewPosition {
				node: &self.view_nodes[*matched.value],
				decoded_match: decode_match(&matched.params, &matched.splat_values)?,
			});
		}
		Ok(Some(ClassifiedRequest::View { positions }))
	}

	/// The task middleware for a request, in declaration order. A request must
	/// match a listed pattern and a listed method, and middleware without a
	/// list of patterns or of methods runs for every path or every method.
	pub(crate) fn select_middleware(
		&self,
		method: &Method,
		path: &str,
	) -> Vec<&MiddlewareNode<State>> {
		self.middleware
			.iter()
			.filter(|node| {
				node.declaration.selects_method(method)
					&& match &node.paths {
						MiddlewarePaths::Every => true,
						MiddlewarePaths::Matching(matcher) => {
							matcher.find_best_match(path).is_some()
						}
					}
			})
			.collect()
	}

	/// The endpoint with this method and the pattern as the application wrote
	/// it.
	pub(crate) fn find_api_endpoint_node(
		&self,
		method: &Method,
		pattern: &'static str,
	) -> Option<&ApiEndpointNode<State>> {
		self.api_endpoint_by_method_and_pattern
			.get(&(method.clone(), pattern))
			.map(|index| &self.api_endpoint_nodes[*index])
	}

	/// Returns the view node that has this exact authored pattern, without
	/// checking for an `_index` leaf view.
	pub(crate) fn find_exact_view_node(&self, pattern: &str) -> Option<&ViewNode<State>> {
		self.view_by_authored_pattern
			.get(pattern)
			.map(|index| &self.view_nodes[*index])
	}

	/// Returns the view node for a `PageTarget` pattern by checking for the
	/// pattern's `_index` leaf view first and then checking the exact authored
	/// pattern.
	pub(crate) fn find_page_target_view_node(&self, pattern: &str) -> Option<&ViewNode<State>> {
		let index_pattern = format!(
			"{}/{INDEX_SEGMENT}",
			if pattern == "/" { "" } else { pattern }
		);
		self.view_by_authored_pattern
			.get(index_pattern.as_str())
			.or_else(|| self.view_by_authored_pattern.get(pattern))
			.map(|index| &self.view_nodes[*index])
	}
}

/// Whether a declared target has a method that the middleware selects: an
/// endpoint with one of its methods or, when the methods include `GET`, a
/// page. Middleware without a list of methods selects every method.
fn has_target_for_methods<State>(
	middleware: &TaskMiddleware<State>,
	view_nodes: &[ViewNode<State>],
	endpoints: &[ApiEndpointNode<State>],
) -> bool {
	(middleware.selects_method(&Method::GET) && !view_nodes.is_empty())
		|| endpoints
			.iter()
			.any(|node| middleware.selects_method(&node.declaration.method))
}

/// Whether a request that reaches the middleware can match `filter`. Every
/// such request matches a view position, for a `GET` request, or an endpoint
/// pattern with the request's method. The check holds when the filter and
/// one of those patterns can match one path.
fn is_filter_applicable<State>(
	middleware: &TaskMiddleware<State>,
	filter: &Pattern,
	view_nodes: &[ViewNode<State>],
	endpoints: &[ApiEndpointNode<State>],
) -> bool {
	let selects = |method: &Method| middleware.selects_method(method);
	let overlaps = |target: &Pattern| {
		patterns_can_match_one_path(PatternComparison {
			left: filter,
			right: target,
		})
	};
	(selects(&Method::GET)
		&& view_nodes
			.iter()
			.any(|node| overlaps(node.compiled_pattern.as_pattern())))
		|| endpoints.iter().any(|node| {
			selects(&node.declaration.method) && overlaps(node.compiled_pattern.as_pattern())
		})
}

fn decode_match(
	params: &std::collections::BTreeMap<&str, &str>,
	splat_values: &[&str],
) -> Result<DecodedMatch, PathWireError> {
	let mut decoded_params = Vec::with_capacity(params.len());
	for (name, value) in params {
		decoded_params.push(((*name).to_owned(), decode_path_segment(value)?));
	}
	let mut decoded_splat = Vec::with_capacity(splat_values.len());
	for value in splat_values {
		decoded_splat.push(decode_path_segment(value)?);
	}
	Ok(DecodedMatch::new(decoded_params, decoded_splat))
}

/// Joins the application’s view declarations with their built browser modules.
fn build_view_nodes<State>(
	declarations: &[ViewLoader<State>],
	client_views: &std::collections::BTreeMap<String, ClientModule>,
	problems: &mut Vec<String>,
) -> Vec<ViewNode<State>> {
	let mut nodes = Vec::with_capacity(declarations.len());
	let mut registered = HashSet::new();
	let mut modules: std::collections::BTreeMap<_, _> = client_views
		.iter()
		.map(|(pattern, module)| (pattern.as_str(), module))
		.collect();
	for declaration in declarations {
		let module = modules.remove(declaration.pattern);
		let compiled_pattern = match compile_view_pattern(declaration.pattern) {
			Ok(pattern) => pattern,
			Err(error) => {
				problems.push(format!("{}: {error}", declaration.describe()));
				continue;
			}
		};
		if !registered.insert(compiled_pattern.as_pattern().as_str().to_owned()) {
			let kind = match &declaration.kind {
				ViewLoaderKind::ServerLoader { .. } => "loader",
				ViewLoaderKind::ClientOnly(_) => "declaration",
			};
			problems.push(format!(
				"{}: another view {kind} has the same pattern",
				declaration.describe()
			));
			continue;
		}
		if declaration.client_view_file().is_some() && module.is_none() {
			problems.push(format!(
				"{}: the build has no module for its declared client view",
				declaration.describe()
			));
		}
		let kind = match &declaration.kind {
			ViewLoaderKind::ServerLoader { server, .. } => {
				let search = match (server.derive_search_shape_fn)() {
					Ok(search) => search,
					Err(error) => {
						problems.push(format!(
							"{}: its search input {error}",
							declaration.describe()
						));
						continue;
					}
				};
				let loader = Arc::new(ViewLoaderNode {
					pattern: declaration.pattern,
					location: declaration.location,
					server: server.clone(),
					search,
				});
				match module {
					Some(module) => ViewKind::LoaderAndClientView {
						loader,
						client_view_module: module.clone(),
					},
					None => ViewKind::Loader(loader),
				}
			}
			ViewLoaderKind::ClientOnly(_) => match module {
				Some(module) => ViewKind::ClientView(module.clone()),
				None => continue,
			},
		};
		let client_only_search = match declaration.client_only_search {
			Some(spec) => match (spec.derive_search_shape_fn)() {
				Ok(shape) => Some(Arc::new(ClientOnlySearchNode {
					pattern: declaration.pattern,
					shape,
					is_search_input_valid_fn: spec.is_search_input_valid_fn,
				})),
				Err(error) => {
					problems.push(format!(
						"{}: its client-only search input {error}",
						declaration.describe()
					));
					None
				}
			},
			None => None,
		};
		nodes.push(ViewNode {
			pattern: declaration.pattern,
			compiled_pattern,
			kind,
			search_owners: Vec::new(),
			client_only_search,
			client_only_search_owners: Vec::new(),
			reject_unknown_search_params: declaration.reject_unknown_search_params,
			transition_mode: declaration.transition_mode,
			visibility_scopes: Vec::new(),
		});
	}
	for pattern in modules.keys() {
		problems.push(format!(
			"the build's client view {pattern:?} has no matching Rust view declaration"
		));
	}
	nodes
}

fn build_not_found_view_node<State>(
	declaration: Option<&NotFoundView<State>>,
	module: Option<&ClientModule>,
	problems: &mut Vec<String>,
) -> Option<NotFoundViewNode<State>> {
	let Some(declaration) = declaration else {
		if module.is_some() {
			problems.push(
				"the build's not-found client view has no matching Rust not_found_view declaration"
					.to_owned(),
			);
		}
		return None;
	};
	if declaration.client_view_file().is_some() && module.is_none() {
		problems.push(format!(
			"{}: the build has no module for its declared client view",
			declaration.describe()
		));
	}
	let kind = match &declaration.kind {
		NotFoundViewKind::ServerLoader { server, .. } => {
			let loader = Arc::new(server.clone());
			match module {
				Some(module) => NotFoundViewNodeKind::LoaderAndClientView {
					loader,
					client_view_module: module.clone(),
				},
				None => NotFoundViewNodeKind::Loader(loader),
			}
		}
		NotFoundViewKind::ClientOnly(_) => NotFoundViewNodeKind::ClientView(module?.clone()),
	};
	Some(NotFoundViewNode { kind })
}

/// Validates top-level search key ownership across every route chain.
///
/// Rejects server-vs-server field collisions, server-vs-client-only collisions,
/// client-only-vs-client-only collisions, and root map/record owners sharing a
/// route chain with any other active search owner.
fn check_chain_search_collisions<State>(
	nodes: &[ViewNode<State>],
	chains: &[Vec<usize>],
	problems: &mut Vec<String>,
) {
	let loader_locations: Vec<Option<String>> = nodes
		.iter()
		.map(|node| node.kind.loader().map(|loader| loader.location.to_string()))
		.collect();
	let chain_owners = nodes.iter().zip(chains).map(|(node, chain)| {
		let mut owners = Vec::new();
		for &index in chain {
			if let Some(loader) = nodes[index].kind.loader()
				&& let Some(shape) = loader.search.as_ref()
			{
				owners.push(ChainSearchOwner {
					pattern: loader.pattern,
					location: loader_locations[index].as_deref(),
					kind: SearchOwnerKind::Server,
					shape,
				});
			}
			if let Some(client_only) = nodes[index].client_only_search.as_ref() {
				owners.push(ChainSearchOwner {
					pattern: client_only.pattern,
					location: None,
					kind: SearchOwnerKind::ClientOnly,
					shape: &client_only.shape,
				});
			}
		}
		(node.pattern, owners)
	});
	for collision in find_chain_search_collisions(chain_owners) {
		problems.push(collision.to_string());
	}
}

/// Collects each view's search loaders in ancestor order. An index or splat
/// can contribute to its own page after the loaders of its parent branches.
fn link_search_owners<State>(nodes: &mut [ViewNode<State>], chains: &[Vec<usize>]) {
	let owners: Vec<_> = nodes
		.iter()
		.map(|node| {
			node.kind
				.loader()
				.filter(|loader| loader.search.is_some())
				.cloned()
		})
		.collect();
	let client_only_owners: Vec<_> = nodes
		.iter()
		.map(|node| node.client_only_search.clone())
		.collect();
	for (node, chain) in nodes.iter_mut().zip(chains) {
		node.search_owners = chain
			.iter()
			.filter_map(|&index| owners[index].clone())
			.collect();
		node.client_only_search_owners = chain
			.iter()
			.filter_map(|&index| client_only_owners[index].clone())
			.collect();
	}
}

/// View patterns must use one parameter name at each shared dynamic
/// position. Vorma and its build find the views at and above a view pattern,
/// which contribute search input and render the parent views, by comparing
/// pattern segments with their parameter names, while the nested matcher
/// ignores parameter names, so a second name at a shared position would make
/// the two disagree. Each conflict names the pattern that arrived second.
fn find_param_conflicts(registrations: &[(&str, &Pattern)]) -> Vec<String> {
	#[derive(Default)]
	struct Branch {
		static_children: HashMap<String, Branch>,
		dynamic: Option<(String, Box<Branch>)>,
	}
	let mut root = Branch::default();
	let mut conflicts = Vec::new();
	for (authored, pattern) in registrations {
		let mut branch = &mut root;
		for segment in pattern.segments() {
			match segment {
				Segment::Splat | Segment::Index => break,
				Segment::Static { value } => {
					branch = branch.static_children.entry(value.clone()).or_default();
				}
				Segment::Dynamic { param_name } => {
					let dynamic = branch
						.dynamic
						.get_or_insert_with(|| (param_name.clone(), Box::default()));
					if dynamic.0 != *param_name {
						conflicts.push(format!(
							"{authored:?} names the dynamic segment {param_name:?} where another pattern names it {:?}",
							dynamic.0
						));
						break;
					}
					branch = &mut dynamic.1;
				}
			}
		}
	}
	conflicts
}

/// Resolved per-view visibility scopes and validated immediate-pack contracts.
pub(crate) struct ResolvedVisibilityAndPacks {
	pub(crate) view_scopes_by_pattern: HashMap<&'static str, Vec<String>>,
	pub(crate) not_found_scopes: Vec<String>,
	pub(crate) pack_contracts: Vec<ImmediatePackContract>,
}

struct ViewPathForm<'a> {
	prefix: &'a [Segment],
	open: bool,
}

fn view_path_forms(pattern: &NestedPattern) -> Vec<ViewPathForm<'_>> {
	let segments = pattern.as_pattern().segments();
	match segments.split_last() {
		Some((Segment::Splat, prefix)) => {
			let mut forms = vec![ViewPathForm { prefix, open: true }];
			if prefix.is_empty() {
				forms.push(ViewPathForm {
					prefix,
					open: false,
				});
			}
			forms
		}
		Some((Segment::Index, prefix)) => vec![ViewPathForm {
			prefix,
			open: false,
		}],
		_ => vec![ViewPathForm {
			prefix: segments,
			open: false,
		}],
	}
}

fn segment_covers(filter_seg: &Segment, view_seg: &Segment) -> bool {
	match (filter_seg, view_seg) {
		(Segment::Dynamic { .. }, Segment::Static { .. } | Segment::Dynamic { .. }) => true,
		(Segment::Static { value: left }, Segment::Static { value: right }) => left == right,
		_ => false,
	}
}

fn flat_pattern_covers_form(filter: &FlatPattern, form: &ViewPathForm<'_>) -> bool {
	let pattern = filter.as_pattern();
	if pattern.has_trailing_slash() {
		return false;
	}
	let (filter_prefix, filter_splat) = match pattern.segments().split_last() {
		Some((Segment::Splat, prefix)) => (prefix, true),
		_ => (pattern.segments(), false),
	};
	if form.open {
		if !filter_splat || filter_prefix.len() > form.prefix.len() {
			return false;
		}
		filter_prefix
			.iter()
			.zip(&form.prefix[..filter_prefix.len()])
			.all(|(filter_seg, view_seg)| segment_covers(filter_seg, view_seg))
	} else if filter_splat {
		if filter_prefix.is_empty() {
			true
		} else {
			form.prefix.len() > filter_prefix.len()
				&& filter_prefix
					.iter()
					.zip(&form.prefix[..filter_prefix.len()])
					.all(|(filter_seg, view_seg)| segment_covers(filter_seg, view_seg))
		}
	} else {
		filter_prefix.len() == form.prefix.len()
			&& filter_prefix
				.iter()
				.zip(form.prefix)
				.all(|(filter_seg, view_seg)| segment_covers(filter_seg, view_seg))
	}
}

fn flat_filters_cover_nested_pattern(filters: &[FlatPattern], view: &NestedPattern) -> bool {
	view_path_forms(view).iter().all(|form| {
		filters
			.iter()
			.any(|filter| flat_pattern_covers_form(filter, form))
	})
}

fn flat_filters_cover_all_paths(filters: &[FlatPattern]) -> bool {
	let root = ViewPathForm {
		prefix: &[],
		open: false,
	};
	let non_root = ViewPathForm {
		prefix: &[],
		open: true,
	};
	filters
		.iter()
		.any(|filter| flat_pattern_covers_form(filter, &root))
		&& filters
			.iter()
			.any(|filter| flat_pattern_covers_form(filter, &non_root))
}

enum MiddlewareCoverage {
	Every,
	Filters(Vec<FlatPattern>),
}

impl MiddlewareCoverage {
	fn covers_view(&self, view: &NestedPattern) -> bool {
		match self {
			Self::Every => true,
			Self::Filters(filters) => flat_filters_cover_nested_pattern(filters, view),
		}
	}

	fn covers_all_paths(&self) -> bool {
		match self {
			Self::Every => true,
			Self::Filters(filters) => flat_filters_cover_all_paths(filters),
		}
	}
}

fn compile_middleware_coverage<State>(declaration: &TaskMiddleware<State>) -> MiddlewareCoverage {
	let Some(filters) = &declaration.patterns else {
		return MiddlewareCoverage::Every;
	};
	let splat_suffix = format!("/{SPLAT_SEGMENT}");
	let mut compiled = Vec::new();
	for filter in filters {
		match filter {
			MiddlewarePatternFilter::Exact(pattern) => {
				if let Ok(pat) = compile_api_pattern(pattern) {
					compiled.push(pat);
				}
			}
			MiddlewarePatternFilter::Subtree(prefix) => {
				if prefix.ends_with(&splat_suffix) {
					continue;
				}
				let normalized = match prefix.strip_suffix('/') {
					Some(stripped) if !stripped.is_empty() && !stripped.ends_with('/') => stripped,
					_ => prefix.as_str(),
				};
				let descendant = if normalized == "/" {
					splat_suffix.clone()
				} else {
					format!("{normalized}{splat_suffix}")
				};
				if let (Ok(root_pat), Ok(desc_pat)) = (
					compile_api_pattern(normalized),
					compile_api_pattern(&descendant),
				) {
					compiled.push(root_pat);
					compiled.push(desc_pat);
				}
			}
		}
	}
	MiddlewareCoverage::Filters(compiled)
}

/// Validates declared visibility scopes and immediate packs and computes each
/// view's resolved visibility scopes.
pub(crate) fn resolve_visibility_and_validate_packs<State>(
	task_middlewares: &[TaskMiddleware<State>],
	view_loaders: &[ViewLoader<State>],
	has_not_found_view: bool,
	immediate_packs: &[ImmediatePackDeclaration],
	client_views: Option<&BTreeMap<String, ClientModule>>,
	immediate_packs_metadata: Option<&BTreeMap<String, ImmediatePackMetadata>>,
	problems: &mut Vec<String>,
) -> ResolvedVisibilityAndPacks {
	let mut scoped_middlewares: Vec<(MiddlewareCoverage, Vec<&str>)> = Vec::new();
	for middleware in task_middlewares {
		let mut valid_scopes = Vec::new();
		for scope in &middleware.visibility_scopes {
			if is_valid_visibility_scope(scope) {
				valid_scopes.push(scope.as_str());
			} else {
				problems.push(format!(
					"{}: visibility scope {scope:?} must be a non-empty identifier containing only ASCII letters, digits, '_', '-', '.', or ':'",
					middleware.describe()
				));
			}
		}
		if !valid_scopes.is_empty() && middleware.selects_method(&Method::GET) {
			scoped_middlewares.push((compile_middleware_coverage(middleware), valid_scopes));
		}
	}

	struct CompiledViewEntry<'a, State> {
		declaration: &'a ViewLoader<State>,
		compiled: NestedPattern,
		valid_direct_scopes: Vec<&'a str>,
	}

	let mut compiled_views: Vec<CompiledViewEntry<'_, State>> =
		Vec::with_capacity(view_loaders.len());
	let mut seen_canonical = HashSet::new();
	for view in view_loaders {
		let mut valid_direct_scopes = Vec::new();
		for scope in &view.visibility_scopes {
			if is_valid_visibility_scope(scope) {
				valid_direct_scopes.push(scope.as_str());
			} else {
				problems.push(format!(
					"{}: visibility scope {scope:?} must be a non-empty identifier containing only ASCII letters, digits, '_', '-', '.', or ':'",
					view.describe()
				));
			}
		}
		let Ok(compiled) = compile_view_pattern(view.pattern) else {
			continue;
		};
		if !seen_canonical.insert(compiled.as_pattern().as_str().to_owned()) {
			continue;
		}
		compiled_views.push(CompiledViewEntry {
			declaration: view,
			compiled,
			valid_direct_scopes,
		});
	}

	let chains = view_ancestor_chains(compiled_views.iter().map(|entry| &entry.compiled));
	let mut direct_mw_scopes: Vec<BTreeSet<String>> = vec![BTreeSet::new(); compiled_views.len()];
	let mut all_paths_mw_scopes: BTreeSet<String> = BTreeSet::new();
	for (coverage, scopes) in &scoped_middlewares {
		if coverage.covers_all_paths() {
			for &scope in scopes {
				all_paths_mw_scopes.insert(scope.to_owned());
			}
		}
		for (index, entry) in compiled_views.iter().enumerate() {
			if coverage.covers_view(&entry.compiled) {
				for &scope in scopes {
					direct_mw_scopes[index].insert(scope.to_owned());
				}
			}
		}
	}

	let mut resolved_scopes: Vec<Vec<String>> = Vec::with_capacity(compiled_views.len());
	let mut index_by_pattern: HashMap<&'static str, usize> =
		HashMap::with_capacity(compiled_views.len());
	for (index, entry) in compiled_views.iter().enumerate() {
		index_by_pattern.insert(entry.declaration.pattern, index);
		let mut effective_mw = direct_mw_scopes[index].clone();
		for (desc_index, chain) in chains.iter().enumerate() {
			if desc_index != index && chain.contains(&index) {
				effective_mw.retain(|scope| direct_mw_scopes[desc_index].contains(scope));
			}
		}
		if has_not_found_view && entry.declaration.pattern == "/" {
			effective_mw.retain(|scope| all_paths_mw_scopes.contains(scope));
		}
		let mut combined = effective_mw;
		for &ancestor_index in &chains[index] {
			for &scope in &compiled_views[ancestor_index].valid_direct_scopes {
				combined.insert(scope.to_owned());
			}
		}
		resolved_scopes.push(combined.into_iter().collect());
	}

	let mut not_found_scope_set = all_paths_mw_scopes;
	if let Some(&root_index) = index_by_pattern.get("/") {
		for &scope in &compiled_views[root_index].valid_direct_scopes {
			not_found_scope_set.insert(scope.to_owned());
		}
	}
	let not_found_scopes: Vec<String> = not_found_scope_set.into_iter().collect();

	let mut seen_pack_ids = HashSet::new();
	let mut seen_shell_routes: HashSet<(&str, &str)> = HashSet::new();
	let mut pack_contracts: Vec<ImmediatePackContract> = Vec::new();
	for pack in immediate_packs {
		let mut pack_valid = true;
		if !is_valid_immediate_pack_id(&pack.id) {
			problems.push(format!(
				"immediate_pack {:?}: pack ID must be a non-empty identifier containing only ASCII letters, digits, '_', or '-'",
				pack.id
			));
			pack_valid = false;
		} else if !seen_pack_ids.insert(pack.id.as_str()) {
			problems.push(format!("immediate_pack {:?}: duplicate pack ID", pack.id));
			pack_valid = false;
		}
		if pack.route_patterns.is_empty() {
			problems.push(format!(
				"immediate_pack {:?}: pack must list at least one route pattern",
				pack.id
			));
			pack_valid = false;
		}
		let Some(&shell_index) = index_by_pattern.get(pack.shell_pattern.as_str()) else {
			problems.push(format!(
				"immediate_pack {:?}: shell_pattern {:?} is not a registered view pattern",
				pack.id, pack.shell_pattern
			));
			continue;
		};
		let shell_scopes = &resolved_scopes[shell_index];

		let mut seen_in_pack = HashSet::new();
		let mut valid_route_indices: Vec<usize> = Vec::new();
		for route_pattern in &pack.route_patterns {
			if !seen_in_pack.insert(route_pattern.as_str()) {
				problems.push(format!(
					"immediate_pack {:?}: duplicate route pattern {:?}",
					pack.id, route_pattern
				));
				pack_valid = false;
				continue;
			}
			let Some(&route_index) = index_by_pattern.get(route_pattern.as_str()) else {
				problems.push(format!(
					"immediate_pack {:?}: route pattern {:?} is not a registered view pattern",
					pack.id, route_pattern
				));
				pack_valid = false;
				continue;
			};
			if !seen_shell_routes.insert((pack.shell_pattern.as_str(), route_pattern.as_str())) {
				problems.push(format!(
					"immediate_pack {:?}: route pattern {:?} is already included in another immediate pack under shell {:?}",
					pack.id, route_pattern, pack.shell_pattern
				));
				pack_valid = false;
			}
			let chain = &chains[route_index];
			let Some(shell_pos) = chain.iter().position(|&idx| idx == shell_index) else {
				problems.push(format!(
					"immediate_pack {:?}: route pattern {:?} is not equal to or a descendant of shell_pattern {:?}",
					pack.id, route_pattern, pack.shell_pattern
				));
				pack_valid = false;
				continue;
			};
			if compiled_views[route_index].declaration.transition_mode != TransitionMode::Immediate
			{
				problems.push(format!(
					"immediate_pack {:?}: route pattern {:?} must opt into TransitionMode::Immediate",
					pack.id, route_pattern
				));
				pack_valid = false;
			}
			for &mid_index in &chain[shell_pos..] {
				let mid_pattern = compiled_views[mid_index].declaration.pattern;
				let mid_scopes = &resolved_scopes[mid_index];
				if mid_scopes != shell_scopes {
					problems.push(format!(
						"immediate_pack {:?}: view {:?} has visibility scopes {mid_scopes:?}, which differs from shell {:?} visibility scopes {shell_scopes:?}; immediate packs cannot cross visibility-scope boundaries",
						pack.id, mid_pattern, pack.shell_pattern
					));
					pack_valid = false;
				}
			}
			valid_route_indices.push(route_index);
		}

		for &route_index in &valid_route_indices {
			let is_pass_through_parent = valid_route_indices
				.iter()
				.any(|&other| other != route_index && chains[other].contains(&route_index));
			if !is_pass_through_parent
				&& let Some(client_views) = client_views
				&& !client_views.contains_key(compiled_views[route_index].declaration.pattern)
			{
				problems.push(format!(
					"immediate_pack {:?}: immediate leaf route {:?} has no built client view module",
					pack.id, compiled_views[route_index].declaration.pattern
				));
				pack_valid = false;
			}
		}

		if pack_valid {
			let mut route_patterns: Vec<String> = valid_route_indices
				.iter()
				.map(|&idx| compiled_views[idx].declaration.pattern.to_owned())
				.collect();
			route_patterns.sort();
			pack_contracts.push(ImmediatePackContract {
				id: pack.id.clone(),
				shell_pattern: pack.shell_pattern.clone(),
				route_patterns,
				visibility_scopes: shell_scopes.clone(),
			});
		}
	}
	pack_contracts.sort_by(|left, right| left.id.cmp(&right.id));

	if let Some(meta_packs) = immediate_packs_metadata {
		let declared_ids: HashSet<&str> =
			pack_contracts.iter().map(|pack| pack.id.as_str()).collect();
		for contract in &pack_contracts {
			let Some(meta) = meta_packs.get(&contract.id) else {
				problems.push(format!(
					"immediate_pack {:?}: the build has no bundled metadata for this immediate pack",
					contract.id
				));
				continue;
			};
			if meta.shell_pattern != contract.shell_pattern {
				problems.push(format!(
					"immediate_pack {:?}: the build metadata shell_pattern {:?} does not match declared shell_pattern {:?}",
					contract.id, meta.shell_pattern, contract.shell_pattern
				));
			}
			if meta.visibility_scopes != contract.visibility_scopes {
				problems.push(format!(
					"immediate_pack {:?}: the build metadata visibility_scopes {:?} do not match declared visibility_scopes {:?}",
					contract.id, meta.visibility_scopes, contract.visibility_scopes
				));
			}
			let mut meta_routes: Vec<&str> = meta
				.routes
				.iter()
				.map(|route| route.pattern.as_str())
				.collect();
			meta_routes.sort_unstable();
			let declared_routes: Vec<&str> =
				contract.route_patterns.iter().map(String::as_str).collect();
			if meta_routes != declared_routes {
				problems.push(format!(
					"immediate_pack {:?}: the build metadata routes {meta_routes:?} do not match declared routes {declared_routes:?}",
					contract.id
				));
			}
		}
		for extra_id in meta_packs.keys() {
			if !declared_ids.contains(extra_id.as_str()) {
				problems.push(format!(
					"the build's immediate pack {extra_id:?} has no matching Rust immediate_pack declaration"
				));
			}
		}
	}

	let view_scopes_by_pattern = compiled_views
		.into_iter()
		.zip(resolved_scopes)
		.map(|(entry, scopes)| (entry.declaration.pattern, scopes))
		.collect();

	ResolvedVisibilityAndPacks {
		view_scopes_by_pattern,
		not_found_scopes,
		pack_contracts,
	}
}
