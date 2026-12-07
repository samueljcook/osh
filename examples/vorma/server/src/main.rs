//! Application-owned server binary shared by the React and Effect UI examples.

use std::path::Path;

use axum::handler::HandlerWithoutStateExt;
use axum::middleware;
use axum::response::Response;
use axum::routing::get;
use http::{HeaderValue, StatusCode, header};
use vorma::memoized_tasks::TaskRuntime;
use vorma::{DEV_SERVER_PORT_ENV_VAR, EXPORT_CONTRACT_ARG};
use vorma_renderer_example::declare_app;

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

fn main() -> Result<(), Box<dyn std::error::Error>> {
	let args: Vec<String> = std::env::args().skip(1).collect();
	if let [flag, path] = args.as_slice()
		&& flag == EXPORT_CONTRACT_ARG
	{
		declare_app().export_contract_to_file(Path::new(path))?;
		return Ok(());
	}
	tokio::runtime::Builder::new_multi_thread()
		.enable_all()
		.build()?
		.block_on(serve())
}

async fn serve() -> Result<(), Box<dyn std::error::Error>> {
	let app = declare_app().load().await?;
	let service = app.service(TaskRuntime::new(()));
	let router = axum::Router::new()
		.route("/healthz", get(|| async { "ok" }))
		.fallback_service(
			service
				.set_fallback((|| async { (StatusCode::NOT_FOUND, "Not found") }).into_service()),
		)
		.layer(app.static_public_assets_layer())
		.layer(middleware::map_response(add_security_headers));
	let raw_port = std::env::var(DEV_SERVER_PORT_ENV_VAR).map_err(|_| {
		format!(
			"{DEV_SERVER_PORT_ENV_VAR} environment variable is not set; set {DEV_SERVER_PORT_ENV_VAR} (for example, {DEV_SERVER_PORT_ENV_VAR}=8080) before starting the server"
		)
	})?;
	let port: u16 = raw_port.parse().map_err(|error| {
		format!(
			"{DEV_SERVER_PORT_ENV_VAR} must be a valid TCP port number (got {raw_port:?}): {error}"
		)
	})?;
	let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
	eprintln!("Listening on http://{}", listener.local_addr()?);
	axum::serve(listener, router).await?;
	Ok(())
}
