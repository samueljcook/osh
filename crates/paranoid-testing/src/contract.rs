//! Shared container runtime, environment-variable, role, network, and port-reservation constants
//! for `paranoid-testing`.

/// Environment variable naming the container runtime address.
pub const DOCKER_HOST_ENV_VAR: &str = "DOCKER_HOST";
/// Environment variable enabling container runtime TLS verification.
pub const DOCKER_TLS_VERIFY_ENV_VAR: &str = "DOCKER_TLS_VERIFY";
/// Environment variable overriding the default container platform.
pub const DOCKER_DEFAULT_PLATFORM_ENV_VAR: &str = "DOCKER_DEFAULT_PLATFORM";
/// Environment variable carrying inline Docker registry auth configuration JSON.
pub const DOCKER_AUTH_CONFIG_ENV_VAR: &str = "DOCKER_AUTH_CONFIG";
/// Environment variable naming the Docker configuration directory.
pub const DOCKER_CONFIG_ENV_VAR: &str = "DOCKER_CONFIG";
/// Environment variable naming the XDG user runtime directory checked for rootless container sockets.
pub const XDG_RUNTIME_DIR_ENV_VAR: &str = "XDG_RUNTIME_DIR";
/// POSIX temporary directory environment variable.
pub const TMPDIR_ENV_VAR: &str = "TMPDIR";
/// Secondary temporary directory environment variable.
pub const TMP_ENV_VAR: &str = "TMP";

/// Loopback IPv4 address that harness containers bind and harness clients connect to.
pub const LOOPBACK_HOST: &str = "127.0.0.1";
/// Docker network mode required for harness containers.
pub const HOST_NETWORK_MODE: &str = "host";
/// Application name used by internal harness database connections.
pub const CLIENT_APPLICATION_NAME: &str = "paranoid-testing";
/// Thread name used for asynchronous drop-time container cleanup.
pub const CLEANUP_THREAD_NAME: &str = "paranoid-testing-cleanup";

/// Default application database created by the harness.
pub const DATABASE_NAME: &str = "test";
/// PgBouncer admin console database name.
pub const PGBOUNCER_ADMIN_DATABASE_NAME: &str = "pgbouncer";
/// Cluster bootstrap superuser role name.
pub const SUPERUSER_ROLE_NAME: &str = "paranoid_superuser";
/// Default writer role name.
pub const WRITER_ROLE_NAME: &str = "test";
/// Role subject to PostgreSQL row-level security.
pub const SUBJECT_TO_ROW_SECURITY_ROLE_NAME: &str = "paranoid_nobypass";
/// Read-only role name.
pub const READ_ONLY_ROLE_NAME: &str = "paranoid_read_only";
/// Role configured with a statement timeout.
pub const STATEMENT_TIMEOUT_ROLE_NAME: &str = "paranoid_statement_timeout";

/// Container label recording a harness run identifier.
pub const RUN_LABEL: &str = "paranoid-testing.run";
/// Container name prefix for harness-managed containers.
pub const CONTAINER_NAME_PREFIX: &str = "paranoid-testing-";
/// Container name suffix for the PostgreSQL container.
pub const POSTGRES_CONTAINER_SERVER_SUFFIX: &str = "postgres";
/// Container name suffix for the transaction-pooling PgBouncer container.
pub const PGBOUNCER_TRANSACTION_CONTAINER_SERVER_SUFFIX: &str = "pgbouncer-transaction";
/// Container name suffix for the statement-pooling PgBouncer container.
pub const PGBOUNCER_STATEMENT_CONTAINER_SERVER_SUFFIX: &str = "pgbouncer-statement";
/// PgBouncer `pool_mode` value for transaction pooling.
pub const PGBOUNCER_TRANSACTION_POOL_MODE: &str = "transaction";
/// PgBouncer `pool_mode` value for statement pooling.
pub const PGBOUNCER_STATEMENT_POOL_MODE: &str = "statement";
/// Container path of the generated PgBouncer configuration file.
pub const PGBOUNCER_CONFIG_PATH: &str = "/tmp/paranoid-pgbouncer.ini";
/// Container path from which the PostgreSQL entry point reads the superuser password.
pub const SUPERUSER_PASSWORD_PATH: &str = "/tmp/paranoid-superuser-password";
/// Container path of the generated PgBouncer userlist file.
pub const PGBOUNCER_USERLIST_PATH: &str = "/tmp/paranoid-userlist.txt";
/// Container path mounted as `tmpfs` for PostgreSQL's ephemeral data directory.
pub const POSTGRES_DATA_MOUNT_PATH: &str = "/var/lib/postgresql";
/// Mount options passed for PostgreSQL's ephemeral `tmpfs` mount.
pub const POSTGRES_TMPFS_OPTIONS: &str = "";
/// Filesystem type name reported by `stat -f -c %T` for a `tmpfs` mount.
pub const POSTGRES_TMPFS_FS_TYPE: &str = "tmpfs";
/// Non-durable PostgreSQL server settings applied to ephemeral test containers.
pub const POSTGRES_EPHEMERAL_SERVER_SETTINGS: [(&str, &str); 5] = [
	("fsync", "off"),
	("synchronous_commit", "off"),
	("full_page_writes", "off"),
	("checkpoint_timeout", "1h"),
	("max_wal_size", "2GB"),
];

/// PostgreSQL container environment variable naming the default database.
pub const POSTGRES_DB_ENV_VAR: &str = "POSTGRES_DB";
/// PostgreSQL container environment variable naming the bootstrap superuser.
pub const POSTGRES_USER_ENV_VAR: &str = "POSTGRES_USER";
/// PostgreSQL container environment variable naming the file containing the superuser password.
pub const POSTGRES_PASSWORD_FILE_ENV_VAR: &str = "POSTGRES_PASSWORD_FILE";
/// PostgreSQL container environment variable passing arguments to `initdb`.
pub const POSTGRES_INITDB_ARGS_ENV_VAR: &str = "POSTGRES_INITDB_ARGS";
/// Container locale environment variable `LANG`.
pub const LANG_ENV_VAR: &str = "LANG";
/// Container locale environment variable `LC_ALL`.
pub const LC_ALL_ENV_VAR: &str = "LC_ALL";
/// POSIX C locale name applied to harness containers and default databases.
pub const POSIX_C_LOCALE: &str = "C";
/// PostgreSQL container environment variable carrying an inline superuser password (never set by
/// the harness, checked as absent in container inspections).
pub const POSTGRES_PASSWORD_ENV_VAR: &str = "POSTGRES_PASSWORD";

/// PostgreSQL log marker indicating readiness to accept connections.
pub const POSTGRES_READY_LOG_MARKER: &[u8] = b"database system is ready to accept connections";
/// PgBouncer log marker indicating startup completion.
pub const PGBOUNCER_UP_LOG_MARKER: &[u8] = b"process up: PgBouncer ";

/// PgBouncer `SHOW CONFIG` key for the listen address.
pub const PGBOUNCER_CONFIG_KEY_LISTEN_ADDR: &str = "listen_addr";
/// PgBouncer `SHOW CONFIG` key for the Unix socket directory.
pub const PGBOUNCER_CONFIG_KEY_UNIX_SOCKET_DIR: &str = "unix_socket_dir";
/// PgBouncer `SHOW CONFIG` key for the pooling mode.
pub const PGBOUNCER_CONFIG_KEY_POOL_MODE: &str = "pool_mode";
/// PgBouncer `SHOW CONFIG` key for `max_client_conn`.
pub const PGBOUNCER_CONFIG_KEY_MAX_CLIENT_CONN: &str = "max_client_conn";
/// PgBouncer `SHOW CONFIG` key for `default_pool_size`.
pub const PGBOUNCER_CONFIG_KEY_DEFAULT_POOL_SIZE: &str = "default_pool_size";
/// PgBouncer `SHOW CONFIG` key for `max_prepared_statements`.
pub const PGBOUNCER_CONFIG_KEY_MAX_PREPARED_STATEMENTS: &str = "max_prepared_statements";

/// Server address under which the Docker CLI stores Docker Hub registry credentials.
pub const DOCKER_HUB_SERVER_ADDRESS: &str = "https://index.docker.io/v1/";
/// Standard output line emitted by Docker credential helpers when no credentials exist.
pub const HELPER_CREDENTIALS_NOT_FOUND: &str = "credentials not found in native keychain";
/// Executable name prefix for Docker credential helper binaries.
pub const DOCKER_CREDENTIAL_HELPER_PREFIX: &str = "docker-credential-";
/// Username token indicating that a Docker credential helper returned an identity token.
pub const DOCKER_IDENTITY_TOKEN_USERNAME: &str = "<token>";
/// Default directory name under `$HOME` containing Docker client configuration.
pub const DOCKER_CONFIG_DIR_NAME: &str = ".docker";
/// Configuration filename inside the Docker configuration directory.
pub const DOCKER_CONFIG_FILE_NAME: &str = "config.json";
/// HTTP header carrying base64-encoded Docker registry credentials on image pull requests.
pub const REGISTRY_AUTH_HEADER: &str = "x-registry-auth";

/// Linux procfs path exposing the kernel's automatic ephemeral TCP port range.
pub const AUTOMATIC_PORT_RANGE_FILE: &str = "/proc/sys/net/ipv4/ip_local_port_range";

/// Filename prefix for port reservation lock files in the temporary directory.
pub const RESERVATION_FILE_PREFIX: &str = "paranoid-testing-port-";
/// Filename suffix for port reservation lock files in the temporary directory.
pub const RESERVATION_FILE_SUFFIX: &str = ".lock";
/// Prefix marking a port reservation associated with a primary harness reservation.
pub const ASSOCIATED_RESERVATION_PREFIX: &str = "reserved-with:";
/// Abstract Unix socket name prefix used on Linux to serialize loopback port reservations across
/// processes even when they use separate temporary directories.
pub const HOST_PORT_CLAIM_PREFIX: &str = "paranoid-testing-loopback-port-";

/// Reason reported when `PGOPTIONS` is set in the process environment.
pub const PGOPTIONS_REJECTION: &str =
	"the PGOPTIONS environment variable is set; sqlx would send it as startup options, so unset it";
/// Reason reported when `DOCKER_TLS_VERIFY` is set in the process environment.
pub const DOCKER_TLS_VERIFY_REJECTION: &str = "the DOCKER_TLS_VERIFY environment variable is set; the harness connects to the container runtime without TLS, so unset it";
