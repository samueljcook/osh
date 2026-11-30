use bollard::auth::DockerCredentials;
use primitives_rs::encoding::binary_to_text::{ByteEncoding, DecodeOptions};
use primitives_rs::io::bounded_reads::{ReadOptions, read_to_end_async};
use primitives_rs::processes::child_processes::{
	ChildProcessOptions, CmdExecutionOptions, OutputHandling, ProcessCmd, ProcessEnvironment,
	TerminationOptions, TerminationScope, execute_cmd,
};
use primitives_rs::serialization::json::{JsonError, JsonLimits, deserialize_slice};
use serde::Deserialize;
use std::collections::HashMap;
use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Maximum byte size of a Docker `config.json` file or `DOCKER_AUTH_CONFIG` value.
const MAX_DOCKER_CONFIG_BYTES: usize = 1024 * 1024;

/// Maximum JSON container depth of a Docker `config.json` file or `DOCKER_AUTH_CONFIG` value.
const MAX_DOCKER_CONFIG_DEPTH: usize = 16;

/// Maximum byte size of a `docker-credential-<helper>` response on standard output.
const MAX_HELPER_RESPONSE_BYTES: usize = 1024 * 1024;

/// Maximum JSON container depth of a `docker-credential-<helper>` response.
const MAX_HELPER_RESPONSE_DEPTH: usize = 8;

const DOCKER_CONFIG_JSON_LIMITS: JsonLimits = JsonLimits {
	max_size: MAX_DOCKER_CONFIG_BYTES,
	max_depth: MAX_DOCKER_CONFIG_DEPTH,
};

const HELPER_RESPONSE_JSON_LIMITS: JsonLimits = JsonLimits {
	max_size: MAX_HELPER_RESPONSE_BYTES,
	max_depth: MAX_HELPER_RESPONSE_DEPTH,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegistryConfig {
	cred_helpers: Option<HashMap<String, String>>,
	creds_store: Option<String>,
	auths: Option<HashMap<String, StaticCredentials>>,
}

#[derive(Deserialize)]
struct StaticCredentials {
	auth: Option<String>,
	username: Option<String>,
	password: Option<String>,
	identitytoken: Option<String>,
}

enum ResolvedCredential {
	IdentityToken(String),
	UsernamePassword(String, String),
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct HelperResponse {
	username: String,
	secret: String,
}

/// The server address under which the Docker CLI keeps the credentials of Docker Hub.
const DOCKER_HUB_SERVER_ADDRESS: &str = "https://index.docker.io/v1/";

/// What a credential helper writes to its standard output when it has no credentials for the
/// server, as the Docker CLI recognizes it.
const HELPER_CREDENTIALS_NOT_FOUND: &str = "credentials not found in native keychain";

/// A failure to resolve registry credentials that the Docker configuration names. The reason
/// names the configuration, the registry, and the helper, and never contains a credential or
/// the output of a helper.
#[derive(Debug)]
pub(crate) struct RegistryCredentialError {
	reason: String,
}

impl fmt::Display for RegistryCredentialError {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str(&self.reason)
	}
}

impl std::error::Error for RegistryCredentialError {}

fn credential_error(reason: String) -> RegistryCredentialError {
	RegistryCredentialError { reason }
}

/// Resolves the registry credentials of an image pull as the Docker CLI resolves them, or
/// `None` when the configuration names none for the image's registry. The configuration is the
/// JSON text of `DOCKER_AUTH_CONFIG`, or else `config.json` in `DOCKER_CONFIG` or in
/// `$HOME/.docker`, bounded to [`MAX_DOCKER_CONFIG_BYTES`] bytes; a missing file is no
/// configuration. The registry's `credHelpers` entry comes first, then `credsStore`, and then
/// the `auths` entry; a helper that reports that it has no credentials gives none.
///
/// The caller owns the deadline: dropping the future kills an executing helper. Credentials
/// and helper output never enter an error or diagnostic.
pub(crate) async fn credentials_for_image(
	image_reference: &str,
) -> Result<Option<DockerCredentials>, RegistryCredentialError> {
	let Some(configuration) = read_auth_config().await? else {
		return Ok(None);
	};
	let config: RegistryConfig = deserialize_slice(&configuration.bytes, DOCKER_CONFIG_JSON_LIMITS)
		.map_err(|error| match error {
			JsonError::TooLarge { max, .. } => credential_error(format!(
				"the Docker configuration in {} exceeds {max} bytes",
				configuration.source
			)),
			_ => credential_error(format!(
				"the Docker configuration in {} is not a JSON object of the Docker configuration form",
				configuration.source
			)),
		})?;
	let server = registry_server_address(image_reference);
	let helper = config
		.cred_helpers
		.as_ref()
		.and_then(|helpers| helpers.get(server))
		.filter(|helper| !helper.is_empty())
		.or(config
			.creds_store
			.as_ref()
			.filter(|helper| !helper.is_empty()));
	let credential = match helper {
		Some(helper) => credential_from_helper(server, helper).await?,
		None => credential_from_auths(&config, &configuration.source, server)?,
	};
	let Some(credential) = credential else {
		return Ok(None);
	};
	let mut result = DockerCredentials {
		serveraddress: Some(server.to_owned()),
		..DockerCredentials::default()
	};
	match credential {
		ResolvedCredential::IdentityToken(token) => result.identitytoken = Some(token),
		ResolvedCredential::UsernamePassword(username, password) => {
			result.username = Some(username);
			result.password = Some(password);
		}
	}
	Ok(Some(result))
}

/// The raw bytes of a Docker configuration and a description of where it came from.
struct AuthConfiguration {
	source: String,
	bytes: Vec<u8>,
}

/// The Docker configuration, or `None` when no configuration exists.
async fn read_auth_config() -> Result<Option<AuthConfiguration>, RegistryCredentialError> {
	match std::env::var("DOCKER_AUTH_CONFIG") {
		Ok(text) => {
			return Ok(Some(AuthConfiguration {
				source: "DOCKER_AUTH_CONFIG".to_owned(),
				bytes: text.into_bytes(),
			}));
		}
		Err(std::env::VarError::NotUnicode(_)) => {
			return Err(credential_error(
				"DOCKER_AUTH_CONFIG is not valid Unicode".to_owned(),
			));
		}
		Err(std::env::VarError::NotPresent) => {}
	}
	let Some(dir) = std::env::var_os("DOCKER_CONFIG")
		.map(PathBuf::from)
		.or_else(|| std::env::home_dir().map(|home| home.join(".docker")))
	else {
		return Ok(None);
	};
	read_auth_config_from_dir(&dir).await
}

async fn read_auth_config_from_dir(
	dir: &Path,
) -> Result<Option<AuthConfiguration>, RegistryCredentialError> {
	let path = dir.join("config.json");
	let mut file = match tokio::fs::File::open(&path).await {
		Ok(file) => file,
		Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
		Err(error) => {
			return Err(credential_error(format!(
				"could not read the Docker configuration {}: {error}",
				path.display()
			)));
		}
	};
	let mut bytes = Vec::new();
	read_to_end_async(
		&mut file,
		&mut bytes,
		ReadOptions {
			max_size: MAX_DOCKER_CONFIG_BYTES,
		},
	)
	.await
	.map_err(|error| {
		credential_error(format!(
			"could not read the Docker configuration {}: {error}",
			path.display()
		))
	})?;
	Ok(Some(AuthConfiguration {
		source: path.display().to_string(),
		bytes,
	}))
}

/// Normalizes a Docker `auths` key or registry server address into its canonical host identity
/// (matching Docker CLI `convertToHostname` behavior for scheme stripping and Docker Hub aliases).
fn normalize_auth_registry_key(raw: &str) -> String {
	let without_scheme = raw
		.strip_prefix("https://")
		.or_else(|| raw.strip_prefix("http://"))
		.unwrap_or(raw);
	let host = without_scheme
		.split('/')
		.next()
		.unwrap_or(without_scheme)
		.to_ascii_lowercase();
	match host.as_str() {
		"docker.io" | "index.docker.io" | "registry-1.docker.io" => "index.docker.io".to_owned(),
		_ => host,
	}
}

/// Decodes a Docker `auths` base64 `"username:password"` string using `primitives-rs`.
fn decode_auth_base64(encoded: &str) -> Option<(String, String)> {
	let trimmed = encoded.trim();
	let encoding = if trimmed.contains('=') {
		ByteEncoding::Base64
	} else {
		ByteEncoding::Base64Unpadded
	};
	let decoded = encoding
		.decode(
			trimmed,
			DecodeOptions {
				max_decoded_size: MAX_DOCKER_CONFIG_BYTES,
			},
		)
		.ok()?;
	let text = String::from_utf8(decoded).ok()?;
	let (username, password) = text.split_once(':')?;
	Some((username.to_owned(), password.to_owned()))
}

/// The credentials of the configuration's `auths` entry for `server`, resolving both exact keys
/// and normalized Docker registry host/scheme aliases without invoking helpers.
fn credential_from_auths(
	config: &RegistryConfig,
	source: &str,
	server: &str,
) -> Result<Option<ResolvedCredential>, RegistryCredentialError> {
	let malformed = || {
		credential_error(format!(
			"the auths entry for {server} in the Docker configuration in {source} cannot be decoded"
		))
	};
	let Some(auths) = config.auths.as_ref() else {
		return Ok(None);
	};
	let entry = if let Some(exact) = auths.get(server) {
		Some(exact)
	} else {
		let target_host = normalize_auth_registry_key(server);
		let mut matches: Vec<(&String, &StaticCredentials)> = auths
			.iter()
			.filter(|(key, _)| normalize_auth_registry_key(key) == target_host)
			.collect();
		matches.sort_by_key(|(left, _)| *left);
		matches.into_iter().next().map(|(_, creds)| creds)
	};
	let Some(entry) = entry else {
		return Ok(None);
	};
	if let Some(token) = entry.identitytoken.as_deref().filter(|t| !t.is_empty()) {
		return Ok(Some(ResolvedCredential::IdentityToken(token.to_owned())));
	}
	if let Some(auth) = entry.auth.as_deref().filter(|a| !a.is_empty()) {
		let (username, password) = decode_auth_base64(auth).ok_or_else(malformed)?;
		return Ok(Some(ResolvedCredential::UsernamePassword(
			username, password,
		)));
	}
	match (entry.username.as_deref(), entry.password.as_deref()) {
		(Some(username), Some(password)) if !username.is_empty() || !password.is_empty() => {
			Ok(Some(ResolvedCredential::UsernamePassword(
				username.to_owned(),
				password.to_owned(),
			)))
		}
		(Some(_), None) | (None, Some(_)) => Err(malformed()),
		_ => Ok(None),
	}
}

fn validate_credential_helper_name(helper: &str) -> Result<(), RegistryCredentialError> {
	if helper.is_empty() || helper == "." || helper == ".." || helper.contains(['/', '\\', '\0']) {
		return Err(credential_error(format!(
			"the Docker credential helper name {helper:?} contains an invalid path character"
		)));
	}
	Ok(())
}

/// Runs `docker-credential-<helper> get` for `server`. A helper that reports that it has no
/// credentials gives `None`.
async fn credential_from_helper(
	server: &str,
	helper: &str,
) -> Result<Option<ResolvedCredential>, RegistryCredentialError> {
	validate_credential_helper_name(helper)?;
	let failure = |what: &str| {
		credential_error(format!(
			"the credential helper docker-credential-{helper} {what} for the registry {server}"
		))
	};
	// Credential responses are small JSON objects. The limit bounds a defective
	// helper without recording either its output or its discarded diagnostics.
	let command = ProcessCmd {
		program: format!("docker-credential-{helper}").into(),
		args: vec!["get".into()],
		current_dir: None,
		environment: ProcessEnvironment::Inherit {
			remove: Vec::new(),
			set: Default::default(),
		},
	};
	let output = execute_cmd(
		&command,
		server.as_bytes(),
		CmdExecutionOptions {
			process: ChildProcessOptions {
				termination_scope: TerminationScope::ProcessGroup,
				termination: TerminationOptions {
					grace_period: Duration::ZERO,
					reap_timeout: Duration::from_secs(5),
				},
			},
			stdout: OutputHandling::Capture {
				max_size: MAX_HELPER_RESPONSE_BYTES,
			},
			stderr: OutputHandling::Discard,
		},
		// The caller's deadline drops this future, which kills the helper, so nothing cancels
		// this token. `execute_cmd` requires one.
		&CancellationToken::new(),
	)
	.await
	.map_err(|_| failure("could not run or wrote too much output"))?;
	let stdout = output.stdout.as_deref().unwrap_or_default();
	if !output.status.success() {
		if String::from_utf8_lossy(stdout).trim() == HELPER_CREDENTIALS_NOT_FOUND {
			return Ok(None);
		}
		return Err(failure(&format!("failed with {}", output.status)));
	}
	let response: HelperResponse = deserialize_slice(stdout, HELPER_RESPONSE_JSON_LIMITS)
		.map_err(|_| failure("wrote a malformed response"))?;
	Ok(Some(if response.username == "<token>" {
		ResolvedCredential::IdentityToken(response.secret)
	} else {
		ResolvedCredential::UsernamePassword(response.username, response.secret)
	}))
}

/// The server address under which the Docker CLI keeps the credentials of the image's
/// registry. As in the Docker CLI, the first component of a name with a `/` is a registry when
/// it contains `.` or `:`, is `localhost`, or contains an uppercase letter; every other name is
/// on Docker Hub, which also has the registry names `docker.io` and `index.docker.io`.
fn registry_server_address(image_reference: &str) -> &str {
	let registry = match image_reference.split_once('/') {
		Some((first, _))
			if first.contains(['.', ':'])
				|| first == "localhost"
				|| first.bytes().any(|byte| byte.is_ascii_uppercase()) =>
		{
			first
		}
		_ => return DOCKER_HUB_SERVER_ADDRESS,
	};
	match registry {
		"docker.io" | "index.docker.io" => DOCKER_HUB_SERVER_ADDRESS,
		_ => registry,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	struct TempDirGuard(PathBuf);
	impl Drop for TempDirGuard {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0);
		}
	}

	#[tokio::test]
	async fn read_auth_config_from_dir_enforces_byte_limit_and_handles_missing_file() {
		let dir = TempDirGuard(std::env::temp_dir().join(format!(
			"paranoid-testing-registry-config-{}",
			std::process::id()
		)));
		let _ = std::fs::remove_dir_all(&dir.0);
		std::fs::create_dir_all(&dir.0).expect("create temp dir");

		assert!(
			read_auth_config_from_dir(&dir.0)
				.await
				.expect("missing config")
				.is_none()
		);

		let config_path = dir.0.join("config.json");
		std::fs::write(&config_path, vec![b' '; MAX_DOCKER_CONFIG_BYTES + 1])
			.expect("write oversized config");
		let error = read_auth_config_from_dir(&dir.0)
			.await
			.err()
			.expect("oversized config must fail");
		assert!(
			error
				.to_string()
				.contains(&format!("input exceeds {MAX_DOCKER_CONFIG_BYTES} bytes")),
			"{error}"
		);
	}

	#[test]
	fn credential_from_auths_decodes_base64_normalizes_registry_hosts_and_rejects_malformed() {
		let encoded = ByteEncoding::Base64.encode(b"alice:p:a:s:s");
		let json = format!(
			r#"{{
				"auths": {{
					"docker.io": {{ "auth": "{encoded}" }},
					"https://ghcr.io/v2/": {{ "identitytoken": "tok-123" }},
					"empty.example.test": {{}},
					"bad.example.test": {{ "auth": "!!!not-base64!!!" }}
				}}
			}}"#
		);
		let config: RegistryConfig =
			deserialize_slice(json.as_bytes(), DOCKER_CONFIG_JSON_LIMITS).expect("parse");

		// Docker Hub canonical URL matches `docker.io` alias in `auths`.
		match credential_from_auths(&config, "test", DOCKER_HUB_SERVER_ADDRESS)
			.expect("docker hub lookup")
			.expect("present")
		{
			ResolvedCredential::UsernamePassword(user, pass) => {
				assert_eq!(user, "alice");
				assert_eq!(pass, "p:a:s:s");
			}
			ResolvedCredential::IdentityToken(_) => panic!("expected username/password"),
		}

		// Bare host matches `https://ghcr.io/v2/` entry in `auths`.
		match credential_from_auths(&config, "test", "ghcr.io")
			.expect("ghcr lookup")
			.expect("present")
		{
			ResolvedCredential::IdentityToken(token) => assert_eq!(token, "tok-123"),
			ResolvedCredential::UsernamePassword(..) => panic!("expected identitytoken"),
		}

		assert!(
			credential_from_auths(&config, "test", "empty.example.test")
				.expect("empty entry")
				.is_none()
		);
		assert!(credential_from_auths(&config, "test", "bad.example.test").is_err());
	}

	#[test]
	fn credential_helper_name_rejects_path_separators_and_traversal() {
		for bad in [
			"",
			".",
			"..",
			"../evil",
			"dir/helper",
			"dir\\helper",
			"a\0b",
		] {
			assert!(
				validate_credential_helper_name(bad).is_err(),
				"expected helper {bad:?} to be rejected"
			);
		}
		for good in [
			"desktop",
			"osxkeychain",
			"secretservice",
			"pass",
			"ecr-login",
		] {
			assert!(
				validate_credential_helper_name(good).is_ok(),
				"expected helper {good:?} to be accepted"
			);
		}
	}
}
