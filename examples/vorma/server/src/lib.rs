//! Route and endpoint declarations shared by the React and Effect UI
//! Vorma examples and linked directly into `vorma-renderer-example-build`.

use http::header;
use serde::{Deserialize, Serialize};
use vorma::{
	ApiEndpoint, ApiEndpointCtx, ApiEndpointResult, App, Continue, HeadEl, NoDeclaredError,
	PageRequestMode, Render, RequestMatch, RequestRejected, Respond, TaskMiddleware,
	TaskMiddlewareCtx, TerminalOutcome, TsGen, ViewLoader, ViewLoaderCtx,
};

vorma::view_pattern!(pub struct RootParams = "/");
vorma::view_pattern!(pub struct HomeParams = "/_index");
vorma::view_pattern!(pub struct AboutParams = "/about");
vorma::api_pattern!(pub struct PingParams = "/api/ping");
vorma::api_pattern!(pub struct NoteParams = "/api/note");

/// Server output for the root layout route (`/`).
#[derive(Serialize, TsGen)]
pub struct RootOutput {
	pub title: String,
}

/// Server output for `GET /api/ping`.
#[derive(Serialize, TsGen)]
pub struct PingOutput {
	pub status: String,
}

/// Request input for `POST /api/note`.
#[derive(Deserialize, TsGen)]
pub struct NoteInput {
	pub text: String,
}

/// Server output for `POST /api/note`.
#[derive(Serialize, TsGen)]
pub struct NoteOutput {
	pub saved: String,
}

async fn apply_page_csp(
	ctx: TaskMiddlewareCtx<()>,
) -> Result<Continue, TerminalOutcome<RequestRejected>> {
	if matches!(
		ctx.request_match,
		RequestMatch::Page {
			mode: PageRequestMode::Document,
			..
		}
	) {
		return Ok(Continue::new().set_header(
			header::CONTENT_SECURITY_POLICY,
			ctx.csp_sources.strict_policy(),
		));
	}
	Ok(Continue::new())
}

async fn load_root(
	ctx: ViewLoaderCtx<(), RootParams, ()>,
) -> Result<Render<RootOutput>, TerminalOutcome<NoDeclaredError>> {
	let mut render = Render::new(RootOutput {
		title: "Vorma renderer example".to_owned(),
	})
	.set_html_attr("lang", "en")
	.add_head_el(HeadEl::title("Vorma renderer example"));
	if let Some(favicon_url) = ctx.static_public_assets.get("favicon.svg") {
		render = render.add_head_el(
			HeadEl::new("link")
				.set_attr("rel", "icon")
				.set_attr("type", "image/svg+xml")
				.set_attr("href", favicon_url),
		);
	}
	Ok(render)
}

async fn load_home(
	_ctx: ViewLoaderCtx<(), HomeParams, ()>,
) -> Result<Render<String>, TerminalOutcome<NoDeclaredError>> {
	Ok(Render::new(
		"The Rust loader supplied this message.".to_owned(),
	))
}

async fn handle_ping(
	_ctx: ApiEndpointCtx<(), PingParams, ()>,
) -> Result<ApiEndpointResult<PingOutput>, TerminalOutcome<NoDeclaredError>> {
	Ok(Respond::new(PingOutput {
		status: "ok".to_owned(),
	})
	.into())
}

async fn handle_note(
	ctx: ApiEndpointCtx<(), NoteParams, NoteInput>,
) -> Result<ApiEndpointResult<NoteOutput>, TerminalOutcome<NoDeclaredError>> {
	Ok(Respond::new(NoteOutput {
		saved: ctx.input.text,
	})
	.into())
}

/// Declares the example Vorma application without starting any I/O.
pub fn declare_app() -> App<()> {
	App::builder("dist")
		.max_request_body_size(64 * 1024)
		.middleware(TaskMiddleware::new(apply_page_csp))
		.endpoint(ApiEndpoint::get_query(handle_ping))
		.endpoint(ApiEndpoint::post_mutation(handle_note))
		.views([
			ViewLoader::new(load_root).set_client_view("client/views/root.tsx"),
			ViewLoader::new(load_home).set_client_view("client/views/home.tsx"),
			ViewLoader::client_only::<AboutParams>("client/views/about.tsx"),
		])
		.build()
}
