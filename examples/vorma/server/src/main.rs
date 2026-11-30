//! One application-owned server shared by the React, Preact, and Solid examples.
//! Run a renderer's `dev` script from its directory. After its `build` script finishes,
//! run `PORT=8080 cargo run --manifest-path ../server/Cargo.toml` from that same directory.

use std::path::PathBuf;

use axum::handler::HandlerWithoutStateExt;
use axum::middleware;
use axum::response::Response;
use axum::routing::get;
use http::{HeaderValue, Method, StatusCode, header};
use serde::Serialize;
use vorma::memoized_tasks::TaskRuntime;
use vorma::{
	ApiEndpoint, ApiEndpointCtx, ApiEndpointKind, ApiEndpointResult, App, Continue, CspSources,
	HeadEl, NoDeclaredError, Render, RequestMatch, RequestRejected, Respond, TaskMiddleware,
	TaskMiddlewareCtx, TerminalOutcome, TsGen, ViewLoader, ViewLoaderCtx,
};

vorma::view_pattern!(struct RootParams = "/");
vorma::view_pattern!(struct HomeParams = "/_index");
vorma::view_pattern!(struct AboutParams = "/about");
vorma::api_pattern!(struct PingParams = "/api/ping");

#[derive(Serialize, TsGen)]
struct RootOutput {
	title: String,
}

#[derive(Serialize, TsGen)]
struct PingOutput {
	status: String,
}

fn format_csp_directive(name: &str, values: &[String]) -> String {
	if values.is_empty() {
		format!("{name} 'none'")
	} else {
		format!("{name} {}", values.join(" "))
	}
}

fn format_page_csp(sources: &CspSources) -> String {
	[
		"default-src 'none'".to_owned(),
		format_csp_directive("script-src", &sources.script_src),
		format_csp_directive("style-src", &sources.style_src),
		format_csp_directive("connect-src", &sources.connect_src),
		format_csp_directive("img-src", &sources.img_src),
		format_csp_directive("font-src", &sources.font_src),
		format_csp_directive("worker-src", &sources.worker_src),
		"base-uri 'none'".to_owned(),
		"frame-ancestors 'none'".to_owned(),
		"form-action 'self'".to_owned(),
	]
	.join("; ")
}

async fn apply_page_csp(
	ctx: TaskMiddlewareCtx<()>,
) -> Result<Continue, TerminalOutcome<RequestRejected>> {
	if matches!(ctx.request_match, RequestMatch::Page(_)) {
		return Ok(Continue::new().set_header(
			header::CONTENT_SECURITY_POLICY,
			format_page_csp(&ctx.csp_sources),
		));
	}
	Ok(Continue::new())
}

async fn add_security_headers(mut response: Response) -> Response {
	let headers = response.headers_mut();
	headers
		.entry(header::X_CONTENT_TYPE_OPTIONS)
		.or_insert_with(|| HeaderValue::from_static("nosniff"));
	headers
		.entry(header::REFERRER_POLICY)
		.or_insert_with(|| HeaderValue::from_static("no-referrer"));
	headers
		.entry(header::CONTENT_SECURITY_POLICY)
		.or_insert_with(|| {
			HeaderValue::from_static("default-src 'none'; frame-ancestors 'none'; sandbox")
		});
	response
}

async fn load_root(
	ctx: ViewLoaderCtx<(), RootParams, ()>,
) -> Result<Render<RootOutput>, TerminalOutcome<NoDeclaredError>> {
	let mut render = Render::new(RootOutput {
		title: "Vorma renderer example".to_owned(),
	})
	.set_html_attr("lang", "en")
	.add_head_el(HeadEl::new("title").add_child("Vorma renderer example"));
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

async fn load_about(
	_ctx: ViewLoaderCtx<(), AboutParams, ()>,
) -> Result<Render<()>, TerminalOutcome<NoDeclaredError>> {
	Ok(Render::new(()))
}

async fn handle_ping(
	_ctx: ApiEndpointCtx<(), PingParams, ()>,
) -> Result<ApiEndpointResult<PingOutput>, TerminalOutcome<NoDeclaredError>> {
	Ok(Respond::new(PingOutput {
		status: "ok".to_owned(),
	})
	.into())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
	let app = App {
		// Each renderer configures its own dist directory relative to its working directory.
		dist_dir: PathBuf::from("dist"),
		max_request_body_size: 64 * 1024,
		task_middlewares: vec![TaskMiddleware::new(apply_page_csp)],
		api_endpoints: vec![ApiEndpoint::new(
			ApiEndpointKind::Query,
			Method::GET,
			handle_ping,
		)],
		head_dedupe_rules: vec![],
		trusted_origins: vec![],
		view_loaders: vec![
			ViewLoader::new(load_root),
			ViewLoader::new(load_home),
			ViewLoader::new(load_about),
		],
	}
	.load()
	.await?;
	let service = app.service(TaskRuntime::new(()));
	let router = axum::Router::new()
		.route("/healthz", get(|| async { "ok" }))
		.fallback_service(
			service
				.set_fallback((|| async { (StatusCode::NOT_FOUND, "Not found") }).into_service()),
		)
		.layer(app.static_public_assets_layer())
		.layer(middleware::map_response(add_security_headers));
	let raw_port = std::env::var("PORT").map_err(|_| {
		"PORT environment variable is not set; set PORT (for example, PORT=8080) before starting the server"
	})?;
	let port: u16 = raw_port.parse().map_err(|error| {
		format!("PORT must be a valid TCP port number (got {raw_port:?}): {error}")
	})?;
	let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
	axum::serve(listener, router).await?;
	Ok(())
}
