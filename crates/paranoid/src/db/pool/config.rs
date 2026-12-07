use crate::contract::constants::{
	PG_IDENTITY_URL_QUERY_PARAMETERS, PG_URL_QUERY_DBNAME, PG_URL_QUERY_HOST,
	PG_URL_QUERY_HOSTADDR, PG_URL_QUERY_PASSWORD, PG_URL_QUERY_PORT, PG_URL_QUERY_USER,
	PG_URL_SCHEME_POSTGRES, PG_URL_SCHEME_POSTGRESQL, PGHOSTADDR_ENV_VAR, PGOPTIONS_ENV_VAR,
	PGPASSWORD_ENV_VAR, PGSSLCERT_ENV_VAR, PGSSLKEY_ENV_VAR, PGSSLROOTCERT_ENV_VAR,
};
use crate::db::DatabaseError;
use secrecy::{ExposeSecret, SecretString};
use sqlx::ConnectOptions;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions, PgSslMode};
use std::time::Duration;

const POOLER_SAFE_STATEMENT_CACHE_CAPACITY: usize = 0;
const MAX_CLIENT_CONNECTION_CHECK_INTERVAL_MILLIS: u32 = i32::MAX as u32;

/// Pool configuration for Paranoid-owned Postgres connections.
///
/// Every field is a choice that the application makes. `database_url` carries only the
/// connection's identity and credentials: its host, port, database, user, and password,
/// including the `host`, `hostaddr`, `port`, `dbname`, `user`, and `password` query
/// parameters. A URL that carries any other query parameter, such as `sslmode`,
/// `sslrootcert`, `application_name`, `connect_timeout`, or `options`, is rejected with
/// [`PoolConfigError::InvalidConfig`]. The rejection never shows
/// the URL.
///
/// The driver also reads connection settings from `PG*` environment variables. Paranoid
/// replaces each of them with the value of the URL or of the configuration, except
/// `PGOPTIONS`, `PGSSLCERT`, `PGSSLKEY`, `PGSSLROOTCERT`, `PGPASSWORD` when the URL has no
/// password, and `PGHOSTADDR` when the URL has no `hostaddr` parameter, which the driver offers
/// no way to replace. The application must leave these variables unset: connecting fails with
/// [`PoolConfigError::InvalidConfig`] when the process environment sets one of them.
///
/// The driver's statement logging is off for every connection of the pool, also for the
/// application's own SQL on it. SQLx otherwise logs every statement at the debug level and
/// every statement that takes one second or longer at the warning level, with the statement's
/// text, and the text of a portable query holds its bound values as literals. An application
/// observes Paranoid's operations with a
/// [`DatabaseOperationObserver`](crate::db::DatabaseOperationObserver).
#[derive(Clone, Debug)]
pub struct PoolConfig {
	/// Postgres connection URL: identity and credentials only.
	pub database_url: SecretString,
	/// How the connection uses TLS.
	pub tls: DatabaseTls,
	/// Postgres application name. It must be non-empty and must not contain null bytes.
	pub application_name: String,
	/// Maximum number of open pool connections.
	///
	/// A transaction that the application holds keeps one connection until it ends. An
	/// operation that runs independently of that transaction, such as a guard or its heartbeat,
	/// a worker, a cron, or an operation that takes the pool itself, needs a connection of its
	/// own from the same pool. The application must choose a value that leaves a connection for
	/// that work while its transactions hold theirs. When no connection is free, the work waits
	/// for `acquire_timeout` and then fails.
	pub max_connections: u32,
	/// Minimum number of idle pool connections to maintain.
	pub min_connections: u32,
	/// Maximum time to wait when acquiring or opening a connection.
	pub acquire_timeout: Duration,
	/// Maximum time an idle connection may remain in the pool; `None` keeps idle connections
	/// until the pool closes or they reach their maximum lifetime.
	pub idle_timeout: Option<Duration>,
	/// Maximum lifetime for a pooled connection; `None` places no limit on it.
	pub max_lifetime: Option<Duration>,
	/// How often PostgreSQL checks, while a statement of a Paranoid-owned transaction runs or
	/// waits, that the client's connection is still open. Paranoid sets
	/// `client_connection_check_interval` with `SET LOCAL` in the same round trip as the
	/// `BEGIN` of every transaction that it owns, read-only and read-write.
	///
	/// An operation that the caller abandons closes its connection (see [`Tx`](super::Tx)).
	/// PostgreSQL then ends that connection's backend, including a backend that waits for a lock,
	/// within this interval, so the backend does not outlive the operation and no second
	/// connection is needed to cancel it. A statement of an abandoned operation therefore ends
	/// within the interval, not at once. A shorter interval ends it sooner and makes PostgreSQL
	/// check the connection more often.
	///
	/// The value must be a whole number of milliseconds from 1 millisecond to
	/// 2,147,483,647 milliseconds. The setting does not cover application SQL that runs on a
	/// bare `&Pool` outside a transaction: that statement runs without a Paranoid-owned
	/// transaction, so it keeps the connection's own setting.
	pub client_connection_check_interval: Duration,
}

impl PoolConfig {
	/// Checks that every field and the database URL form a valid pooler-safe pool configuration
	/// without opening a database connection.
	pub fn validate(&self) -> Result<(), PoolConfigError> {
		validate_and_build_connect_options(self).map(|_| ())
	}
}

/// The pool configuration cannot produce a connection.
///
/// No variant shows the database URL or any part of it.
#[derive(Debug, thiserror::Error)]
pub enum PoolConfigError {
	/// A field of [`PoolConfig`], or its URL, is outside what a connection accepts.
	#[error("invalid Postgres pool configuration: {reason}")]
	InvalidConfig {
		/// Human-readable reason.
		reason: &'static str,
	},
	/// The configured database URL could not be parsed.
	#[error("invalid Postgres database URL")]
	InvalidDatabaseUrl {
		/// Underlying parse error.
		#[source]
		source: Box<dyn std::error::Error + Send + Sync>,
	},
}

impl PoolConfigError {
	pub(crate) fn invalid_database_url(
		error: impl std::error::Error + Send + Sync + 'static,
	) -> Self {
		Self::InvalidDatabaseUrl {
			source: Box::new(error),
		}
	}
}

/// A Postgres pool could not be opened.
#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
	/// The pool configuration cannot produce a connection.
	#[error(transparent)]
	Config(#[from] PoolConfigError),
	/// Connecting to Postgres failed.
	#[error(transparent)]
	Database(#[from] DatabaseError),
}

/// How a Paranoid-owned Postgres connection uses TLS.
///
/// The TLS-enabled variants require encryption and never retry without it.
/// `Disabled` explicitly selects plaintext. Both verifying variants trust the
/// public root certificates that `sqlx` includes, and
/// [`VerifyFull`](Self::VerifyFull) also trusts the root certificates that the
/// application supplies as PEM bytes. Neither reads a file named in the URL, and both check
/// the server's host name.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DatabaseTls {
	/// Plaintext. Use it only where the transport is otherwise protected, such as a local
	/// socket in development.
	Disabled,
	/// TLS that encrypts the connection without authenticating the server. An attacker who
	/// can intercept the connection can impersonate the server, so this variant protects
	/// against passive observers only.
	Required,
	/// TLS that verifies that the server's certificate chains to one of the supplied root
	/// certificates or to one of the public root certificates that `sqlx` includes, and that
	/// the certificate matches the host name of the URL.
	VerifyFull {
		/// The trusted root certificates, as PEM bytes. They are trusted in addition to the
		/// public root certificates that `sqlx` includes.
		root_certificates: Vec<u8>,
	},
	/// TLS that verifies that the server's certificate chains to one of the public root
	/// certificates that `sqlx` includes, and that the certificate matches the host name of
	/// the URL. Use it for a server with a certificate from a public certificate authority.
	VerifyFullWithPublicRoots,
}

impl DatabaseTls {
	fn configure(&self, options: PgConnectOptions) -> PgConnectOptions {
		match self {
			Self::Disabled => options.ssl_mode(PgSslMode::Disable),
			Self::Required => options.ssl_mode(PgSslMode::Require),
			Self::VerifyFull { root_certificates } => options
				.ssl_mode(PgSslMode::VerifyFull)
				.ssl_root_cert_from_pem(root_certificates.clone()),
			Self::VerifyFullWithPublicRoots => options.ssl_mode(PgSslMode::VerifyFull),
		}
	}
}

pub(super) fn validate_and_build_connect_options(
	config: &PoolConfig,
) -> Result<PgConnectOptions, PoolConfigError> {
	validate_pg_pool_fields(config)?;

	let url = parse_database_url_identity(config.database_url.expose_secret())?;
	// A statement's text can contain values, and a portable query's text always contains its bound
	// values as literals. The driver would log every statement at the debug level and every
	// statement that takes one second or longer at the warning level, with that text.
	// A pooler can reject a startup parameter that it does not recognize: PgBouncer rejects
	// `extra_float_digits` unless its `ignore_startup_parameters` setting names it.
	let options = connect_options_from_identity_url(&url, &config.tls)?
		.statement_cache_capacity(POOLER_SAFE_STATEMENT_CACHE_CAPACITY)
		.application_name(&config.application_name)
		.extra_float_digits(None)
		.disable_statement_logging();

	Ok(config.tls.configure(options))
}

/// Environment variables that `sqlx` reads when it creates connect options and that it offers
/// no way to clear. Setting any of them would add a second source for a setting that the
/// URL or [`PoolConfig`] owns.
const UNCLEARABLE_CONNECTION_ENVIRONMENT_VARIABLES: [(&str, &str); 4] = [
	(
		PGOPTIONS_ENV_VAR,
		"the PGOPTIONS environment variable is set; sqlx would send it as startup options, so unset it",
	),
	(
		PGSSLCERT_ENV_VAR,
		"the PGSSLCERT environment variable is set; sqlx would use it as the client certificate, so unset it",
	),
	(
		PGSSLKEY_ENV_VAR,
		"the PGSSLKEY environment variable is set; sqlx would use it as the client key, so unset it",
	),
	(
		PGSSLROOTCERT_ENV_VAR,
		"the PGSSLROOTCERT environment variable is set; sqlx would trust its certificates as root certificates, so unset it",
	),
];

const PGPASSWORD_WITHOUT_URL_PASSWORD_REASON: &str = "the PGPASSWORD environment variable is set and database_url has no password; sqlx would use the variable as the password, so unset it or put the password in database_url";

const PGHOSTADDR_WITHOUT_URL_HOSTADDR_REASON: &str = "the PGHOSTADDR environment variable is set and database_url has no hostaddr parameter; sqlx would connect to PGHOSTADDR, so unset it or pass hostaddr in database_url";

/// Builds `sqlx` connect options from the identity that the URL names, without the `PG*`
/// environment variables and without the `.pgpass` file as sources of any setting.
fn connect_options_from_identity_url(
	url: &url::Url,
	tls: &DatabaseTls,
) -> Result<PgConnectOptions, PoolConfigError> {
	for (variable, reason) in UNCLEARABLE_CONNECTION_ENVIRONMENT_VARIABLES {
		if std::env::var_os(variable).is_some() {
			return Err(PoolConfigError::InvalidConfig { reason });
		}
	}
	let query_password = url
		.query_pairs()
		.any(|(name, _)| name.as_ref() == PG_URL_QUERY_PASSWORD);
	if url.password().is_none() && !query_password && std::env::var_os(PGPASSWORD_ENV_VAR).is_some()
	{
		return Err(PoolConfigError::InvalidConfig {
			reason: PGPASSWORD_WITHOUT_URL_PASSWORD_REASON,
		});
	}
	let query_hostaddr = url
		.query_pairs()
		.any(|(name, _)| name.as_ref() == PG_URL_QUERY_HOSTADDR);
	if !query_hostaddr && std::env::var_os(PGHOSTADDR_ENV_VAR).is_some() {
		return Err(PoolConfigError::InvalidConfig {
			reason: PGHOSTADDR_WITHOUT_URL_HOSTADDR_REASON,
		});
	}

	// An empty host and the default port replace the environment's values; the URL's values
	// replace these.
	let mut options = PgConnectOptions::new_without_pgpass().host("").port(5432);
	let mut dns_host_named = false;
	let mut socket_host_named = false;
	let mut hostaddr_named = false;
	let mut user_named = false;
	let mut database_named = false;

	if let Some(host) = url.host_str().filter(|host| !host.is_empty()) {
		let decoded = percent_decode_utf8(host)?;
		if decoded.starts_with('/') {
			options = options.socket(decoded.as_ref());
			socket_host_named = true;
		} else {
			options = options.host(decoded.as_ref());
			dns_host_named = true;
		}
	}
	if let Some(port) = url.port() {
		options = options.port(port);
	}
	if !url.username().is_empty() {
		options = options.username(&percent_decode_utf8(url.username())?);
		user_named = true;
	}
	if let Some(password) = url.password() {
		options = options.password(&percent_decode_utf8(password)?);
	}
	let path = url.path().trim_start_matches('/');
	if !path.is_empty() {
		options = options.database(&percent_decode_utf8(path)?);
		database_named = true;
	}
	for (name, value) in url.query_pairs() {
		match name.as_ref() {
			PG_URL_QUERY_HOST => {
				if value.is_empty() {
					return Err(PoolConfigError::InvalidConfig {
						reason: "database_url host parameter must not be empty",
					});
				}
				if value.starts_with('/') {
					options = options.socket(value.as_ref());
					socket_host_named = true;
				} else {
					options = options.host(&value);
					dns_host_named = true;
				}
			}
			PG_URL_QUERY_HOSTADDR => {
				let ip = value
					.parse::<std::net::IpAddr>()
					.map_err(PoolConfigError::invalid_database_url)?;
				options = options.hostaddr(ip);
				hostaddr_named = true;
			}
			PG_URL_QUERY_PORT => {
				options = options.port(
					value
						.parse()
						.map_err(PoolConfigError::invalid_database_url)?,
				);
			}
			PG_URL_QUERY_DBNAME => {
				if value.is_empty() {
					return Err(PoolConfigError::InvalidConfig {
						reason: "database_url dbname parameter must not be empty",
					});
				}
				options = options.database(&value);
				database_named = true;
			}
			PG_URL_QUERY_USER => {
				if value.is_empty() {
					return Err(PoolConfigError::InvalidConfig {
						reason: "database_url user parameter must not be empty",
					});
				}
				options = options.username(&value);
				user_named = true;
			}
			PG_URL_QUERY_PASSWORD => options = options.password(&value),
			_ => unreachable!("parse_database_url_identity admits only identity parameters"),
		}
	}

	if !dns_host_named && !socket_host_named && !hostaddr_named {
		return Err(PoolConfigError::InvalidConfig {
			reason: "database_url must name the host",
		});
	}
	if hostaddr_named
		&& !dns_host_named
		&& matches!(
			tls,
			DatabaseTls::VerifyFull { .. } | DatabaseTls::VerifyFullWithPublicRoots
		) {
		return Err(PoolConfigError::InvalidConfig {
			reason: "database_url with hostaddr and VerifyFull TLS must also name a DNS host for certificate verification",
		});
	}
	if !user_named {
		return Err(PoolConfigError::InvalidConfig {
			reason: "database_url must name the user",
		});
	}
	if !database_named {
		return Err(PoolConfigError::InvalidConfig {
			reason: "database_url must name the database",
		});
	}
	Ok(options)
}

fn percent_decode_utf8(text: &str) -> Result<std::borrow::Cow<'_, str>, PoolConfigError> {
	percent_encoding::percent_decode_str(text)
		.decode_utf8()
		.map_err(PoolConfigError::invalid_database_url)
}

pub(super) fn pg_pool_options_from_validated(config: &PoolConfig) -> PgPoolOptions {
	PgPoolOptions::new()
		.max_connections(config.max_connections)
		.min_connections(config.min_connections)
		.acquire_timeout(config.acquire_timeout)
		.idle_timeout(config.idle_timeout)
		.max_lifetime(config.max_lifetime)
}

/// The validated interval in milliseconds, which PostgreSQL's setting takes.
pub(super) fn client_connection_check_interval_millis(config: &PoolConfig) -> u32 {
	u32::try_from(config.client_connection_check_interval.as_millis())
		.expect("PoolConfig validation bounds the interval")
}

fn validate_pg_pool_fields(config: &PoolConfig) -> Result<(), PoolConfigError> {
	let interval = config.client_connection_check_interval;
	if !interval.subsec_nanos().is_multiple_of(1_000_000)
		|| interval.is_zero()
		|| interval.as_millis() > u128::from(MAX_CLIENT_CONNECTION_CHECK_INTERVAL_MILLIS)
	{
		return Err(PoolConfigError::InvalidConfig {
			reason: "client_connection_check_interval must be a whole number of milliseconds from 1 to 2147483647",
		});
	}
	if config.max_connections == 0 {
		return Err(PoolConfigError::InvalidConfig {
			reason: "max_connections must be at least 1",
		});
	}
	if config.min_connections > config.max_connections {
		return Err(PoolConfigError::InvalidConfig {
			reason: "min_connections must not exceed max_connections",
		});
	}
	if config.acquire_timeout.is_zero() {
		return Err(PoolConfigError::InvalidConfig {
			reason: "acquire_timeout must be non-zero",
		});
	}
	if config
		.idle_timeout
		.is_some_and(|duration| duration.is_zero())
	{
		return Err(PoolConfigError::InvalidConfig {
			reason: "idle_timeout must be non-zero when configured",
		});
	}
	if config
		.max_lifetime
		.is_some_and(|duration| duration.is_zero())
	{
		return Err(PoolConfigError::InvalidConfig {
			reason: "max_lifetime must be non-zero when configured",
		});
	}
	if config.database_url.expose_secret().trim().is_empty() {
		return Err(PoolConfigError::InvalidConfig {
			reason: "database_url must not be empty",
		});
	}
	if config.application_name.trim().is_empty() || config.application_name.as_bytes().contains(&0)
	{
		return Err(PoolConfigError::InvalidConfig {
			reason: "application_name must contain a visible character and must not contain null bytes",
		});
	}
	if let DatabaseTls::VerifyFull { root_certificates } = &config.tls
		&& root_certificates.is_empty()
	{
		return Err(PoolConfigError::InvalidConfig {
			reason: "root_certificates must not be empty",
		});
	}

	Ok(())
}

/// Parses the database URL and rejects any query parameter that names a setting other than
/// the connection's identity and credentials. No error contains the URL or any of its parts.
fn parse_database_url_identity(database_url: &str) -> Result<url::Url, PoolConfigError> {
	let url = url::Url::parse(database_url).map_err(PoolConfigError::invalid_database_url)?;
	if !matches!(
		url.scheme(),
		PG_URL_SCHEME_POSTGRES | PG_URL_SCHEME_POSTGRESQL
	) {
		return Err(PoolConfigError::InvalidConfig {
			reason: "database_url must use the postgres or postgresql scheme",
		});
	}
	let carries_other_setting = url
		.query_pairs()
		.any(|(name, _)| !PG_IDENTITY_URL_QUERY_PARAMETERS.contains(&name.as_ref()));
	if carries_other_setting {
		return Err(PoolConfigError::InvalidConfig {
			reason: "database_url query parameters other than host, hostaddr, port, dbname, user, and password are not accepted; PoolConfig fields own TLS, application name, and every other setting",
		});
	}
	Ok(url)
}
