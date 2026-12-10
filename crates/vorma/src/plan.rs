//! The request plan: one build's client views and the application's
//! declarations compiled into matchers. One nested matcher covers every view
//! position that has a loader, a client view, or both. One flat matcher per
//! method covers endpoints, and one flat matcher per task middleware covers
//! its own patterns.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use http::Method;
use primitives_rs::path_matcher::{
	FlatMatcher, FlatPattern, NestedMatcher, NestedPattern, Pattern, PatternComparison, Segment,
	compare_matching_patterns, patterns_can_match_one_path,
};
use vorma_path_wire::contract::{INDEX_SEGMENT, SPLAT_SEGMENT};
use vorma_path_wire::{
	PathWireError, compile_api_pattern, compile_view_pattern, decode_path_segment,
	view_ancestor_chains,
};

use crate::build_output::{BuildOutputError, BuildSnapshot, ClientModule, RuntimeMode};
use crate::declarations::{
	ApiEndpoint, ApiEndpointInputKind, ApiEndpointKind, FormInputLimits, MiddlewarePatternFilter,
	NotFoundView, NotFoundViewKind, ServerNotFoundLoader, ServerViewLoader, TaskMiddleware,
	ViewLoader, ViewLoaderKind,
};
use crate::pattern::DecodedMatch;
use crate::search::SearchShape;

/// The application's declarations, shared by every plan.
pub(crate) struct Declarations<State> {
	pub(crate) task_middlewares: Vec<TaskMiddleware<State>>,
	pub(crate) view_loaders: Vec<ViewLoader<State>>,
	pub(crate) not_found_view: Option<NotFoundView<State>>,
	pub(crate) api_endpoints: Vec<ApiEndpoint<State>>,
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
							let normalized = if prefix.len() > 1 && prefix.ends_with('/') {
								prefix.trim_end_matches('/')
							} else {
								prefix.as_str()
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
		Self::compile_parts(declarations, client_views, not_found_view_module).map(|_| ())
	}

	fn compile_parts(
		declarations: &Declarations<State>,
		client_views: &std::collections::BTreeMap<String, ClientModule>,
		not_found_view_module: Option<&ClientModule>,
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
		check_map_search_owners(&view_nodes, &mut problems);
		check_client_only_search(&view_nodes, &mut problems);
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

/// Validates declared client-only search contracts across every route chain.
/// Client-only search fields must not collide with any server loader search
/// field (or wildcard map search owner) or with another client-only search
/// field on the same route chain.
fn check_client_only_search<State>(nodes: &[ViewNode<State>], problems: &mut Vec<String>) {
	let mut reported_server = HashSet::new();
	let mut reported_client = HashSet::new();
	for node in nodes {
		for (owner_index, client_owner) in node.client_only_search_owners.iter().enumerate() {
			let SearchShape::Object { fields, .. } = &client_owner.shape else {
				continue;
			};
			for field in fields {
				for search_owner in &node.search_owners {
					let collides = match &search_owner.search {
						Some(SearchShape::Record { .. }) => true,
						Some(SearchShape::Object {
							fields: server_fields,
							..
						}) => server_fields.iter().any(|sf| sf.name == field.name),
						Some(SearchShape::Scalar(_) | SearchShape::Array { .. }) | None => false,
					};
					if collides
						&& reported_server.insert((
							client_owner.pattern.to_owned(),
							field.name.clone(),
							search_owner.pattern.to_owned(),
						)) {
						problems.push(format!(
							"view {:?}: client-only search field {:?} collides with the server search input of view loader {:?} on page {:?}",
							client_owner.pattern, field.name, search_owner.pattern, node.pattern
						));
					}
				}
				for other_owner in &node.client_only_search_owners[owner_index + 1..] {
					let SearchShape::Object {
						fields: other_fields,
						..
					} = &other_owner.shape
					else {
						continue;
					};
					if other_fields.iter().any(|of| of.name == field.name)
						&& reported_client.insert((
							client_owner.pattern.to_owned(),
							field.name.clone(),
							other_owner.pattern.to_owned(),
						)) {
						problems.push(format!(
							"view {:?}: client-only search field {:?} collides with the client-only search input of view {:?} on page {:?}",
							other_owner.pattern, field.name, client_owner.pattern, node.pattern
						));
					}
				}
			}
		}
	}
}

/// Reports each view loader with a map as its search input that shares a page
/// with another view loader that reads search keys. A map reads every key of a
/// query, so it would read the other loader's keys too, and no TypeScript type
/// describes the search inputs that both loaders accept. A map in a named
/// field of a struct reads only the keys below its own name.
fn check_map_search_owners<State>(nodes: &[ViewNode<State>], problems: &mut Vec<String>) {
	let mut reported = std::collections::HashSet::new();
	for node in nodes {
		for (index, map_owner) in node.search_owners.iter().enumerate() {
			if !matches!(map_owner.search, Some(SearchShape::Record { .. })) {
				continue;
			}
			for (other_index, other) in node.search_owners.iter().enumerate() {
				let reads_search_keys = match &other.search {
					// The earlier map of two maps reports the pair.
					Some(SearchShape::Record { .. }) => other_index > index,
					Some(SearchShape::Object { fields, .. }) => !fields.is_empty(),
					Some(SearchShape::Scalar(_) | SearchShape::Array { .. }) | None => false,
				};
				if other_index == index
					|| !reads_search_keys
					|| !reported.insert((Arc::as_ptr(map_owner), Arc::as_ptr(other)))
				{
					continue;
				}
				problems.push(format!(
					"{} view_loaders {:?}: its search input is a map, which reads every key of a query, and the view loader {:?} reads search input for the same page {:?}; make the map a named field of a struct, so that each loader reads only its own keys",
					map_owner.location, map_owner.pattern,
					other.pattern,
					node.pattern
				));
			}
		}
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
