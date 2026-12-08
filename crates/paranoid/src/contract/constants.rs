//! Shared PostgreSQL environment variables, SQLSTATE codes, storage and component identifiers,
//! operation labels, and SQL fragments.
//!
//! Publicly documented constants remain re-exported from their domain modules. This module holds
//! one canonical definition for strings shared across Paranoid modules, sibling crates, and
//! verification suites.

// ---------------------------------------------------------------------------
// PostgreSQL environment variables and catalog literals
// ---------------------------------------------------------------------------

/// PostgreSQL client startup-options environment variable.
pub const PGOPTIONS_ENV_VAR: &str = "PGOPTIONS";
/// PostgreSQL client certificate path environment variable.
pub const PGSSLCERT_ENV_VAR: &str = "PGSSLCERT";
/// PostgreSQL client private-key path environment variable.
pub const PGSSLKEY_ENV_VAR: &str = "PGSSLKEY";
/// PostgreSQL client CA bundle path environment variable.
pub const PGSSLROOTCERT_ENV_VAR: &str = "PGSSLROOTCERT";
/// PostgreSQL client password environment variable.
pub const PGPASSWORD_ENV_VAR: &str = "PGPASSWORD";
/// PostgreSQL client numeric host address environment variable.
pub const PGHOSTADDR_ENV_VAR: &str = "PGHOSTADDR";
/// PostgreSQL server data directory environment variable.
pub const PGDATA_ENV_VAR: &str = "PGDATA";

/// PostgreSQL connection URL scheme (`postgres`).
pub const PG_URL_SCHEME_POSTGRES: &str = "postgres";
/// PostgreSQL connection URL scheme (`postgresql`).
pub const PG_URL_SCHEME_POSTGRESQL: &str = "postgresql";
/// PostgreSQL URL query parameter naming the host or socket directory.
pub const PG_URL_QUERY_HOST: &str = "host";
/// PostgreSQL URL query parameter naming the numeric IP address.
pub const PG_URL_QUERY_HOSTADDR: &str = "hostaddr";
/// PostgreSQL URL query parameter naming the TCP port.
pub const PG_URL_QUERY_PORT: &str = "port";
/// PostgreSQL URL query parameter naming the database.
pub const PG_URL_QUERY_DBNAME: &str = "dbname";
/// PostgreSQL URL query parameter naming the database user.
pub const PG_URL_QUERY_USER: &str = "user";
/// PostgreSQL URL query parameter naming the database password.
pub const PG_URL_QUERY_PASSWORD: &str = "password";
/// The only URL query parameters that `PoolConfig::database_url` accepts.
pub const PG_IDENTITY_URL_QUERY_PARAMETERS: [&str; 6] = [
	PG_URL_QUERY_HOST,
	PG_URL_QUERY_HOSTADDR,
	PG_URL_QUERY_PORT,
	PG_URL_QUERY_DBNAME,
	PG_URL_QUERY_USER,
	PG_URL_QUERY_PASSWORD,
];

/// PostgreSQL default schema name.
pub const PG_PUBLIC_SCHEMA: &str = "public";
/// PostgreSQL deterministic C collation name.
pub const PG_C_COLLATION: &str = "C";
/// PostgreSQL transaction isolation string for `READ COMMITTED`.
pub const PG_ISOLATION_READ_COMMITTED: &str = "read committed";
/// Database encodings whose bytewise `C`/`POSIX` collation matches UTF-8 byte order.
pub const PG_UTF8_ORDERED_ENCODINGS: [&str; 2] = ["UTF8", "SQL_ASCII"];
/// PostgreSQL internal catalog unique index name reported on concurrent `CREATE TABLE` races.
pub const PG_TYPE_TYPNAME_NSP_INDEX_CONSTRAINT: &str = "pg_type_typname_nsp_index";
/// PostgreSQL built-in operator class for `timestamptz` btree indexes.
pub const PG_TIMESTAMPTZ_OPERATOR_CLASS: &str = "timestamptz_ops";

/// PostgreSQL built-in `boolean` type name in `pg_catalog`.
pub const PG_TYPE_BOOL: &str = "pg_catalog.bool";
/// PostgreSQL built-in `int2` type name in `pg_catalog`.
pub const PG_TYPE_INT2: &str = "pg_catalog.int2";
/// PostgreSQL built-in `int4` type name in `pg_catalog`.
pub const PG_TYPE_INT4: &str = "pg_catalog.int4";
/// PostgreSQL built-in `int8` type name in `pg_catalog`.
pub const PG_TYPE_INT8: &str = "pg_catalog.int8";
/// PostgreSQL built-in `float8` type name in `pg_catalog`.
pub const PG_TYPE_FLOAT8: &str = "pg_catalog.float8";
/// PostgreSQL built-in `timestamptz` type name in `pg_catalog`.
pub const PG_TYPE_TIMESTAMPTZ: &str = "pg_catalog.timestamptz";
/// PostgreSQL built-in `date` type name in `pg_catalog`.
pub const PG_TYPE_DATE: &str = "pg_catalog.date";
/// PostgreSQL built-in `jsonb` type name in `pg_catalog`.
pub const PG_TYPE_JSONB: &str = "pg_catalog.jsonb";
/// PostgreSQL built-in `uuid` type name in `pg_catalog`.
pub const PG_TYPE_UUID: &str = "pg_catalog.uuid";
/// PostgreSQL built-in `bytea` type name in `pg_catalog`.
pub const PG_TYPE_BYTEA: &str = "pg_catalog.bytea";
/// PostgreSQL built-in `text[]` array type name in `pg_catalog`.
pub const PG_TYPE_TEXT_ARRAY: &str = "pg_catalog.text[]";
/// PostgreSQL built-in `bytea[]` array type name in `pg_catalog`.
pub const PG_TYPE_BYTEA_ARRAY: &str = "pg_catalog.bytea[]";
/// PostgreSQL built-in `int8[]` array type name in `pg_catalog`.
pub const PG_TYPE_INT8_ARRAY: &str = "pg_catalog.int8[]";

/// PostgreSQL positive infinity `timestamptz` text token.
pub const PG_TIMESTAMPTZ_INFINITY: &str = "infinity";
/// PostgreSQL negative infinity `timestamptz` text token.
pub const PG_TIMESTAMPTZ_NEG_INFINITY: &str = "-infinity";
/// PostgreSQL `timestamptz` era suffix for years before 1 AD.
pub const PG_TIMESTAMPTZ_BC_SUFFIX: &str = " BC";

// ---------------------------------------------------------------------------
// PostgreSQL SQLSTATE classes and codes
// ---------------------------------------------------------------------------

/// SQLSTATE class prefix for connection exceptions (`08`).
pub const SQLSTATE_CLASS_CONNECTION_EXCEPTION: &str = "08";
/// SQLSTATE class prefix for insufficient resources (`53`).
pub const SQLSTATE_CLASS_INSUFFICIENT_RESOURCES: &str = "53";
/// SQLSTATE class prefix for system errors (`58`).
pub const SQLSTATE_CLASS_SYSTEM_ERROR: &str = "58";

/// SQLSTATE for a division-by-zero error.
pub const SQLSTATE_DIVISION_BY_ZERO: &str = "22012";
/// SQLSTATE for a unique constraint violation.
pub const SQLSTATE_UNIQUE_VIOLATION: &str = "23505";
/// SQLSTATE for a foreign key constraint violation.
pub const SQLSTATE_FOREIGN_KEY_VIOLATION: &str = "23503";
/// SQLSTATE for a check constraint violation.
pub const SQLSTATE_CHECK_VIOLATION: &str = "23514";
/// SQLSTATE for a not-null constraint violation.
pub const SQLSTATE_NOT_NULL_VIOLATION: &str = "23502";
/// SQLSTATE for a write attempted inside a read-only SQL transaction.
pub const SQLSTATE_READ_ONLY_SQL_TRANSACTION: &str = "25006";
/// SQLSTATE for a command issued inside an already aborted SQL transaction.
pub const SQLSTATE_IN_FAILED_SQL_TRANSACTION: &str = "25P02";
/// SQLSTATE for a non-existent database catalog name.
pub const SQLSTATE_INVALID_CATALOG_NAME: &str = "3D000";
/// SQLSTATE for a non-existent schema name.
pub const SQLSTATE_INVALID_SCHEMA_NAME: &str = "3F000";
/// SQLSTATE for a serialization failure.
pub const SQLSTATE_SERIALIZATION_FAILURE: &str = "40001";
/// SQLSTATE for a detected deadlock.
pub const SQLSTATE_DEADLOCK_DETECTED: &str = "40P01";
/// SQLSTATE for insufficient privilege.
pub const SQLSTATE_INSUFFICIENT_PRIVILEGE: &str = "42501";
/// SQLSTATE for an undefined column.
pub const SQLSTATE_UNDEFINED_COLUMN: &str = "42703";
/// SQLSTATE for a duplicate database object.
pub const SQLSTATE_DUPLICATE_OBJECT: &str = "42710";
/// SQLSTATE for an incompatible object type.
pub const SQLSTATE_WRONG_OBJECT_TYPE: &str = "42809";
/// SQLSTATE for an undefined table or relation.
pub const SQLSTATE_UNDEFINED_TABLE: &str = "42P01";
/// SQLSTATE for a duplicate table or relation.
pub const SQLSTATE_DUPLICATE_TABLE: &str = "42P07";
/// SQLSTATE for a non-blocking lock request that could not acquire a lock.
pub const SQLSTATE_LOCK_NOT_AVAILABLE: &str = "55P03";
/// SQLSTATE for a canceled query or statement timeout.
pub const SQLSTATE_QUERY_CANCELED: &str = "57014";
/// SQLSTATE for an administrator-initiated shutdown.
pub const SQLSTATE_ADMIN_SHUTDOWN: &str = "57P01";
/// SQLSTATE for a server crash shutdown.
pub const SQLSTATE_CRASH_SHUTDOWN: &str = "57P02";
/// SQLSTATE for a server that is not yet accepting connections.
pub const SQLSTATE_CANNOT_CONNECT_NOW: &str = "57P03";

// ---------------------------------------------------------------------------
// Shared SQL statements and fragments
// ---------------------------------------------------------------------------

/// SQL statement emitted to start a read-only pool transaction.
pub const DB_BEGIN_READ_ONLY_SQL: &str = "BEGIN ISOLATION LEVEL READ COMMITTED READ ONLY";
/// SQL statement emitted to start a write-pool transaction.
pub const DB_BEGIN_WRITE_POOL_SQL: &str = "BEGIN ISOLATION LEVEL READ COMMITTED";
/// SQL prefix setting `client_connection_check_interval` locally inside a transaction.
pub const DB_SET_LOCAL_CLIENT_CONNECTION_CHECK_INTERVAL_PREFIX_SQL: &str =
	"SET LOCAL client_connection_check_interval = ";
/// SQL probe statement run before `COMMIT` when a prior statement in the transaction failed.
pub const DB_TX_COMMIT_PROBE_SQL: &str = "SELECT 1";
/// SQL statement sent to abort a PostgreSQL transaction when a fault hook rejects a statement.
pub const DB_TX_FAULT_ABORT_SQL: &str = "/* Paranoid: the fault hook of a database operation observer failed an operation of this transaction */ SELECT 1 OPERATOR(pg_catalog./) 0";
/// SQL comment prefix prepended to autocommit statements so abandoning an in-flight statement
/// identifies and cancels only that exact PostgreSQL backend.
pub const PG_AUTOCOMMIT_CANCEL_MARKER_PREFIX: &str = "/* paranoid_autocommit:";
/// SQL comment suffix closing the autocommit backend cancellation marker.
pub const PG_AUTOCOMMIT_CANCEL_MARKER_SUFFIX: &str = " */ ";
/// SQL query canceling the exact active PostgreSQL backend running a tagged autocommit statement.
pub const PG_CANCEL_AUTOCOMMIT_BACKEND_SQL: &str = "
SELECT pg_catalog.pg_cancel_backend(pid)
FROM pg_catalog.pg_stat_activity
WHERE pid OPERATOR(pg_catalog.<>) pg_catalog.pg_backend_pid()
  AND datname::pg_catalog.text COLLATE pg_catalog.\"C\" OPERATOR(pg_catalog.=) pg_catalog.current_database()::pg_catalog.text COLLATE pg_catalog.\"C\"
  AND usename::pg_catalog.text COLLATE pg_catalog.\"C\" OPERATOR(pg_catalog.=) session_user::pg_catalog.text COLLATE pg_catalog.\"C\"
  AND state COLLATE pg_catalog.\"C\" OPERATOR(pg_catalog.=) 'active'::pg_catalog.text COLLATE pg_catalog.\"C\"
  AND pg_catalog.left(query, $1::pg_catalog.int4) COLLATE pg_catalog.\"C\" OPERATOR(pg_catalog.=) $2::pg_catalog.text COLLATE pg_catalog.\"C\"
";
macro_rules! pg_clock_timestamp_unix_micros_sql {
	() => {
		"pg_catalog.floor(EXTRACT(EPOCH FROM pg_catalog.clock_timestamp()) OPERATOR(pg_catalog.*) 1000000)::pg_catalog.int8"
	};
}

/// SQL expression returning the current PostgreSQL wall-clock instant in Unix microseconds.
pub const PG_CLOCK_TIMESTAMP_UNIX_MICROS_SQL: &str = pg_clock_timestamp_unix_micros_sql!();

/// SQL query returning the current PostgreSQL wall-clock instant in Unix microseconds.
pub const PG_OBSERVE_TIME_SQL: &str = concat!("SELECT ", pg_clock_timestamp_unix_micros_sql!());

/// SQL query returning the current wall-clock instant in Unix microseconds and transaction isolation.
pub const PG_CLOCK_AND_ISOLATION_SQL: &str = concat!(
	"SELECT ",
	pg_clock_timestamp_unix_micros_sql!(),
	" AS observed_at, pg_catalog.current_setting('transaction_isolation') AS isolation"
);

/// SQL query checking whether a relation exists via `pg_catalog.to_regclass`.
pub const PG_RELATION_EXISTS_SQL: &str = "SELECT pg_catalog.to_regclass($1) IS NOT NULL";
/// SQL query checking whether a schema exists in `pg_catalog.pg_namespace`.
pub const PG_SCHEMA_EXISTS_SQL: &str = "SELECT EXISTS (SELECT 1 FROM pg_catalog.pg_namespace \
	WHERE nspname OPERATOR(pg_catalog.=) $1)";
/// SQL query returning the current database encoding name.
pub const PG_DATABASE_ENCODING_SQL: &str =
	"SELECT pg_catalog.getdatabaseencoding()::pg_catalog.text";
/// SQL statement configuring transaction-local `search_path` and `lock_timeout` for index migration.
pub const PG_INDEX_MIGRATION_SETTINGS_SQL: &str = "SET LOCAL search_path TO pg_catalog; \
	SELECT pg_catalog.set_config('lock_timeout', $1::pg_catalog.text, true)";
/// SQL statement configuring transaction-local `search_path` to `pg_catalog` for catalog checks.
pub const PG_SET_LOCAL_PG_CATALOG_SEARCH_PATH_SQL: &str = "SET LOCAL search_path TO pg_catalog";
/// SQL query inspecting a selection index's validity, table attachment, and active concurrent build lock.
pub const PG_INSPECT_SELECTION_INDEX_SQL: &str = "
SELECT
    idx.indisvalid AND idx.indisready AND idx.indislive AS is_valid,
    idx.indrelid OPERATOR(pg_catalog.=) pg_catalog.to_regclass($2) AS on_expected_table,
    EXISTS (
        SELECT 1
        FROM pg_catalog.pg_locks l
        WHERE l.locktype OPERATOR(pg_catalog.=) 'relation'
          AND l.database OPERATOR(pg_catalog.=) (
              SELECT oid FROM pg_catalog.pg_database
              WHERE datname OPERATOR(pg_catalog.=) pg_catalog.current_database()
          )
          AND l.relation OPERATOR(pg_catalog.=) idx.indrelid
          AND l.mode OPERATOR(pg_catalog.=) 'ShareUpdateExclusiveLock'
          AND l.granted
    ) AS concurrent_build_in_progress
FROM pg_catalog.pg_index idx
WHERE idx.indexrelid OPERATOR(pg_catalog.=) pg_catalog.to_regclass($1)";
/// SQL statement configuring transaction-local `statement_timeout` for Queue worker transactions.
pub const QUEUE_SET_LOCAL_STATEMENT_TIMEOUT_SQL: &str =
	"SELECT pg_catalog.set_config('statement_timeout', $1, true)";
/// SQL expression referencing PostgreSQL's `statement_timestamp()`.
pub const PG_STATEMENT_TIMESTAMP_SQL: &str = "pg_catalog.statement_timestamp()";
/// SQL expression computing `statement_timestamp()` as Unix microseconds.
pub const PG_STATEMENT_UNIX_MICROS_SQL: &str = "pg_catalog.floor(EXTRACT(EPOCH FROM \
	pg_catalog.statement_timestamp()) OPERATOR(pg_catalog.*) 1000000)";
/// SQL query verifying that every expected Queue selection index is present and valid on a table.
pub const PG_QUEUE_VALIDATE_SELECTION_INDEXES_SQL: &str = "
SELECT NOT EXISTS (
    SELECT 1 FROM pg_catalog.unnest($1::pg_catalog.text[]) AS expected(name)
    WHERE NOT EXISTS (
        SELECT 1 FROM pg_catalog.pg_index
        WHERE indexrelid OPERATOR(pg_catalog.=) pg_catalog.to_regclass(expected.name)
          AND indrelid OPERATOR(pg_catalog.=) pg_catalog.to_regclass($2)
          AND indisvalid
          AND indisready
          AND indislive
    )
)";

/// SQL statement creating the v10 source-pin savepoint.
pub const V10_PIN_SOURCE_SAVEPOINT_CREATE_SQL: &str = "SAVEPOINT paranoid_v10_source_pin";
/// SQL statement rolling back and releasing the v10 source-pin savepoint.
pub const V10_PIN_SOURCE_SAVEPOINT_ROLLBACK_SQL: &str =
	"ROLLBACK TO SAVEPOINT paranoid_v10_source_pin; RELEASE SAVEPOINT paranoid_v10_source_pin";
/// SQL statement releasing the v10 source-pin savepoint.
pub const V10_PIN_SOURCE_SAVEPOINT_RELEASE_SQL: &str = "RELEASE SAVEPOINT paranoid_v10_source_pin";

/// v10 coexistence column projection for Queue job rows.
pub const QUEUE_COEXISTENCE_JOB_PROJECTION_SQL: &str = "id, task_name, payload::pg_catalog.text AS payload_json, status, \
	(EXTRACT(EPOCH FROM run_at_or_after) OPERATOR(pg_catalog.*) 1000000)::pg_catalog.int8 AS run_at_or_after_unix_micros, \
	last_error AS last_error_message, retry_count, max_retries, timeout_nanos, dedupe_key, worker_id, \
	(EXTRACT(EPOCH FROM claimed_by_worker_at) OPERATOR(pg_catalog.*) 1000000)::pg_catalog.int8 AS claimed_by_worker_at_unix_micros, \
	(EXTRACT(EPOCH FROM execution_started_at) OPERATOR(pg_catalog.*) 1000000)::pg_catalog.int8 AS execution_started_at_unix_micros, \
	(EXTRACT(EPOCH FROM execution_heartbeat_at) OPERATOR(pg_catalog.*) 1000000)::pg_catalog.int8 AS execution_heartbeat_at_unix_micros, \
	(EXTRACT(EPOCH FROM finished_at) OPERATOR(pg_catalog.*) 1000000)::pg_catalog.int8 AS finished_at_unix_micros, \
	(EXTRACT(EPOCH FROM created_at) OPERATOR(pg_catalog.*) 1000000)::pg_catalog.int8 AS created_at_unix_micros, \
	(EXTRACT(EPOCH FROM updated_at) OPERATOR(pg_catalog.*) 1000000)::pg_catalog.int8 AS updated_at_unix_micros";
/// v10 coexistence column projection for Queue dead-letter rows.
pub const QUEUE_COEXISTENCE_DEAD_LETTER_PROJECTION_SQL: &str = "id, original_job_id, task_name, \
	payload::pg_catalog.text AS payload_json, last_error AS last_error_message, retry_count, \
	max_retries, timeout_nanos, dedupe_key, reason, \
	(EXTRACT(EPOCH FROM dead_lettered_at) OPERATOR(pg_catalog.*) 1000000)::pg_catalog.int8 AS dead_lettered_at_unix_micros, \
	(EXTRACT(EPOCH FROM created_at) OPERATOR(pg_catalog.*) 1000000)::pg_catalog.int8 AS created_at_unix_micros, \
	(EXTRACT(EPOCH FROM updated_at) OPERATOR(pg_catalog.*) 1000000)::pg_catalog.int8 AS updated_at_unix_micros";
/// v10 coexistence column assignments clearing a worker claim on a Queue job row.
pub const QUEUE_COEXISTENCE_CLEAR_CLAIM_ASSIGNMENTS_SQL: &str = "worker_id = NULL, claimed_by_worker_at = NULL, \
	execution_started_at = NULL, execution_heartbeat_at = NULL";

/// Conditions on the `idx` and `index_class` aliases of a catalog query that verify an index is a
/// ready btree depending only on its table, key constraint, and column collations.
macro_rules! builtin_btree_index_conditions {
	() => {
		r#"
		  AND idx.indisvalid
		  AND idx.indisready
		  AND idx.indislive
		  AND index_class.relam OPERATOR(pg_catalog.=) 403
		  AND NOT EXISTS (
			SELECT 1
			FROM pg_catalog.pg_depend dep
			WHERE dep.classid OPERATOR(pg_catalog.=) 'pg_catalog.pg_class'::pg_catalog.regclass
			  AND dep.objid OPERATOR(pg_catalog.=) idx.indexrelid
			  AND NOT (
				(dep.refclassid OPERATOR(pg_catalog.=) 'pg_catalog.pg_class'::pg_catalog.regclass
				 AND dep.refobjid OPERATOR(pg_catalog.=) idx.indrelid)
				OR (dep.refclassid OPERATOR(pg_catalog.=) 'pg_catalog.pg_collation'::pg_catalog.regclass
				 AND dep.refobjid OPERATOR(pg_catalog.=) ANY (idx.indcollation))
				OR (dep.refclassid OPERATOR(pg_catalog.=) 'pg_catalog.pg_constraint'::pg_catalog.regclass
				 AND EXISTS (
					SELECT 1
					FROM pg_catalog.pg_constraint con
					WHERE con.oid OPERATOR(pg_catalog.=) dep.refobjid
					  AND con.conindid OPERATOR(pg_catalog.=) idx.indexrelid
					  AND con.conrelid OPERATOR(pg_catalog.=) idx.indrelid
					  AND con.contype OPERATOR(pg_catalog.=) ANY (ARRAY['p', 'u']::pg_catalog."char"[])
				))
			  )
		  )
		"#
	};
}
pub(crate) use builtin_btree_index_conditions;

/// Catalog query inspecting a table's built-in column types, collations, and writability.
pub const PG_COLUMN_METADATA_SQL: &str = r#"
	SELECT
		attr.attname,
		CASE WHEN attr.atttypmod OPERATOR(pg_catalog.=) -1 AND attr.atttypid OPERATOR(pg_catalog.=) ANY (ARRAY[17, 20, 23, 25, 1184, 3802]::pg_catalog.oid[])
			THEN CASE attr.atttypid
				WHEN 17 THEN 'bytea'
				WHEN 20 THEN 'bigint'
				WHEN 23 THEN 'integer'
				WHEN 25 THEN 'text'
				WHEN 1184 THEN 'timestamp with time zone'
				ELSE 'jsonb'
			END
			ELSE 'a type that is not the required built-in type (type identity ' OPERATOR(pg_catalog.||) attr.atttypid::pg_catalog.text
				OPERATOR(pg_catalog.||) ', modifier ' OPERATOR(pg_catalog.||) attr.atttypmod::pg_catalog.text OPERATOR(pg_catalog.||) ')'
		END,
		attr.attnotnull,
		CASE
			WHEN coll.oid IS NULL THEN NULL
			WHEN coll.collprovider OPERATOR(pg_catalog.=) 'c'
			 AND coll.collisdeterministic
			 AND coll.collcollate OPERATOR(pg_catalog.=) ANY (ARRAY['C', 'POSIX']::pg_catalog.text[])
			 AND coll.collctype OPERATOR(pg_catalog.=) ANY (ARRAY['C', 'POSIX']::pg_catalog.text[])
			THEN coll.collname::pg_catalog.text
			ELSE 'a collation that does not compare bytes (' OPERATOR(pg_catalog.||) coll.collname::pg_catalog.text OPERATOR(pg_catalog.||) ')'
		END,
		(attr.attgenerated OPERATOR(pg_catalog.=) '' AND attr.attidentity OPERATOR(pg_catalog.<>) 'a')
	FROM pg_catalog.pg_attribute attr
	LEFT JOIN pg_catalog.pg_collation coll ON coll.oid OPERATOR(pg_catalog.=) attr.attcollation
	WHERE attr.attrelid OPERATOR(pg_catalog.=) pg_catalog.to_regclass($1)
	  AND attr.attnum OPERATOR(pg_catalog.>) 0
	  AND NOT attr.attisdropped
	"#;

/// Catalog query checking for an ascending single-column built-in btree index.
pub const PG_SINGLE_COLUMN_INDEX_EXISTS_SQL: &str = concat!(
	r#"
	SELECT EXISTS (
		SELECT 1
		FROM pg_catalog.pg_index idx
		JOIN pg_catalog.pg_class index_class ON index_class.oid OPERATOR(pg_catalog.=) idx.indexrelid
		JOIN pg_catalog.pg_attribute attr
		  ON attr.attrelid OPERATOR(pg_catalog.=) idx.indrelid
		 AND attr.attnum OPERATOR(pg_catalog.=) idx.indkey[0]
		 AND NOT attr.attisdropped
		JOIN pg_catalog.pg_opclass opclass
		  ON opclass.oid OPERATOR(pg_catalog.=) idx.indclass[0]
		 AND opclass.opcmethod OPERATOR(pg_catalog.=) index_class.relam
		 AND opclass.opcnamespace OPERATOR(pg_catalog.=) 'pg_catalog'::pg_catalog.regnamespace
		WHERE idx.indrelid OPERATOR(pg_catalog.=) pg_catalog.to_regclass($1)
		  AND index_class.relname OPERATOR(pg_catalog.=) $2
		  AND idx.indnkeyatts OPERATOR(pg_catalog.=) 1
		  AND idx.indpred IS NULL
		  AND idx.indexprs IS NULL
		  AND attr.attname OPERATOR(pg_catalog.=) $3
		  AND opclass.opcname OPERATOR(pg_catalog.=) $4
		  AND idx.indoption[0] OPERATOR(pg_catalog.=) 0
		  AND idx.indcollation[0] OPERATOR(pg_catalog.=) attr.attcollation"#,
	builtin_btree_index_conditions!(),
	r#"
	)
	"#
);

/// Catalog query checking for a unique, immediate, single-column text btree index.
pub const PG_USABLE_SINGLE_COLUMN_UNIQUE_INDEX_EXISTS_SQL: &str = concat!(
	r#"
	SELECT EXISTS (
		SELECT 1
		FROM pg_catalog.pg_index idx
		JOIN pg_catalog.pg_class index_class ON index_class.oid OPERATOR(pg_catalog.=) idx.indexrelid
		JOIN pg_catalog.pg_attribute attr
		  ON attr.attrelid OPERATOR(pg_catalog.=) idx.indrelid
		 AND attr.attname OPERATOR(pg_catalog.=) $2
		 AND NOT attr.attisdropped
		JOIN pg_catalog.pg_opclass opclass
		  ON opclass.oid OPERATOR(pg_catalog.=) idx.indclass[0]
		 AND opclass.opcmethod OPERATOR(pg_catalog.=) index_class.relam
		 AND opclass.opcnamespace OPERATOR(pg_catalog.=) 'pg_catalog'::pg_catalog.regnamespace
		WHERE idx.indrelid OPERATOR(pg_catalog.=) pg_catalog.to_regclass($1)
		  AND idx.indisunique
		  AND idx.indimmediate
		  AND idx.indnkeyatts OPERATOR(pg_catalog.=) 1
		  AND idx.indpred IS NULL
		  AND idx.indexprs IS NULL
		  AND idx.indkey[0] OPERATOR(pg_catalog.=) attr.attnum
		  AND opclass.opcname OPERATOR(pg_catalog.=) ANY (ARRAY['text_ops', 'text_pattern_ops']::pg_catalog.text[])
		  AND idx.indcollation[0] OPERATOR(pg_catalog.=) attr.attcollation"#,
	builtin_btree_index_conditions!(),
	r#"
	)
	"#
);

/// Catalog query selecting validated check constraint expressions that depend only on built-ins.
pub const PG_BUILTIN_CHECK_EXPRESSIONS_SQL: &str = r#"
SELECT pg_catalog.pg_get_expr(con.conbin, con.conrelid)
FROM pg_catalog.pg_constraint con
WHERE con.conrelid OPERATOR(pg_catalog.=) pg_catalog.to_regclass($1)
    AND con.contype OPERATOR(pg_catalog.=) 'c'
    AND con.convalidated
    AND NOT EXISTS (
        SELECT 1 FROM pg_catalog.pg_depend dep
        WHERE dep.classid OPERATOR(pg_catalog.=) 'pg_catalog.pg_constraint'::pg_catalog.regclass
            AND dep.objid OPERATOR(pg_catalog.=) con.oid
            AND NOT (
                dep.refclassid OPERATOR(pg_catalog.=) 'pg_catalog.pg_class'::pg_catalog.regclass
                AND dep.refobjid OPERATOR(pg_catalog.=) con.conrelid
            )
    )
"#;

/// Shared byte-range `WHERE` clause for raw KV selection queries (`$2` lower inclusive, `$3` upper exclusive).
pub const RAW_KEY_BOUNDS_SQL: &str = " WHERE ($2::pg_catalog.bytea IS NULL OR key_bytes OPERATOR(pg_catalog.>=) $2::pg_catalog.bytea) AND ($3::pg_catalog.bytea IS NULL OR key_bytes OPERATOR(pg_catalog.<) $3::pg_catalog.bytea)";

/// Shared text-range pushdown clause for unpaged v10 source raw KV queries (`$4` lower inclusive, `$5` upper exclusive).
pub const RAW_SOURCE_SELECTION_TEXT_BOUNDS_SQL: &str = " AND ($4::pg_catalog.text IS NULL OR key OPERATOR(pg_catalog.~>=~) $4::pg_catalog.text) AND ($5::pg_catalog.text IS NULL OR key OPERATOR(pg_catalog.~<~) $5::pg_catalog.text)";

/// Shared byte-range `WHERE` clause for raw KV page queries (`$2` cursor, `$4` lower inclusive, `$5` upper exclusive).
pub const RAW_PAGE_KEY_BOUNDS_SQL: &str = r#"
WHERE ($2::pg_catalog.bytea IS NULL OR key_bytes OPERATOR(pg_catalog.>) $2::pg_catalog.bytea)
  AND ($4::pg_catalog.bytea IS NULL OR key_bytes OPERATOR(pg_catalog.>=) $4::pg_catalog.bytea)
  AND ($5::pg_catalog.bytea IS NULL OR key_bytes OPERATOR(pg_catalog.<) $5::pg_catalog.bytea)
"#;

/// Shared exclusive lower-bound clause for raw KV paged delete-discovery queries (`$5`).
pub const RAW_DELETE_WINDOW_BOUND_SQL: &str =
	" AND ($5::pg_catalog.bytea IS NULL OR key_bytes OPERATOR(pg_catalog.>) $5::pg_catalog.bytea)";

/// Shared text-range pushdown clause for v10 source raw KV delete-discovery queries (`$6` cursor, `$7` lower inclusive, `$8` upper exclusive).
pub const RAW_SOURCE_DISCOVERY_TEXT_BOUNDS_SQL: &str = " AND ($6::pg_catalog.text IS NULL OR key OPERATOR(pg_catalog.~>~) $6::pg_catalog.text) AND ($7::pg_catalog.text IS NULL OR key OPERATOR(pg_catalog.~>=~) $7::pg_catalog.text) AND ($8::pg_catalog.text IS NULL OR key OPERATOR(pg_catalog.~<~) $8::pg_catalog.text)";

/// JSON wire field name carrying a projection scalar value inside `index_fields`.
pub const PROJECTION_WIRE_VALUE_KEY: &str = "value";
/// PostgreSQL `encode`/`decode` format string used for canonical projection field names and bytes.
pub const PROJECTION_WIRE_HEX_FORMAT: &str = "hex";
/// Canonical PostgreSQL `jsonb` literal representing a `true` boolean projection coverage scalar.
pub const PROJECTION_WIRE_TRUE_COVERAGE_JSONB_SQL: &str =
	"'{\"kind\":\"boolean\",\"value\":true}'::pg_catalog.jsonb";

/// Prefix of the catalog predicate checking a built-in btree index (before index name bytea).
pub const PG_BTREE_INDEX_CHECK_PREFIX_SQL: &str = r#"EXISTS (
            SELECT 1 FROM pg_catalog.pg_index idx
            JOIN pg_catalog.pg_class index_class ON index_class.oid OPERATOR(pg_catalog.=) idx.indexrelid
            JOIN pg_catalog.pg_am am ON am.oid OPERATOR(pg_catalog.=) index_class.relam
            WHERE idx.indexrelid OPERATOR(pg_catalog.=) pg_catalog.to_regclass(pg_catalog.convert_from("#;
/// Middle of the catalog predicate checking a built-in btree index (between index and table names).
pub const PG_BTREE_INDEX_CHECK_MID_SQL: &str = r#", 'UTF8'))
              AND idx.indrelid OPERATOR(pg_catalog.=) pg_catalog.to_regclass(pg_catalog.convert_from("#;
/// Suffix of the catalog predicate checking a table's record-expiry index (reusing built-in btree checks).
pub const PG_RECORD_EXPIRY_INDEX_CHECK_SUFFIX_SQL: &str = concat!(
	r#", 'UTF8'))
              AND am.amname OPERATOR(pg_catalog.=) 'btree'
              AND NOT idx.indisunique"#,
	builtin_btree_index_conditions!(),
	r#"
              AND idx.indnatts OPERATOR(pg_catalog.=) 3 AND idx.indnkeyatts OPERATOR(pg_catalog.=) 3
              AND idx.indoption OPERATOR(pg_catalog.=) '0 0 0'::pg_catalog.int2vector
              AND idx.indcollation OPERATOR(pg_catalog.=) '0 0 0'::pg_catalog.oidvector
              AND pg_catalog.regexp_replace(pg_catalog.pg_get_expr(idx.indpred, idx.indrelid, false), '[()]', '', 'g')
                  OPERATOR(pg_catalog.=) 'body IS NOT NULL AND expires_at IS NOT NULL'
              AND pg_catalog.pg_get_indexdef(idx.indexrelid, 1, false) OPERATOR(pg_catalog.=) 'namespace'
              AND pg_catalog.pg_get_indexdef(idx.indexrelid, 2, false) OPERATOR(pg_catalog.=) 'expires_at'
              AND pg_catalog.pg_get_indexdef(idx.indexrelid, 3, false) OPERATOR(pg_catalog.=) 'key'
              AND NOT EXISTS (
                  SELECT 1 FROM pg_catalog.unnest(idx.indclass::pg_catalog.oid[]) WITH ORDINALITY AS classes(oid, position)
                  JOIN pg_catalog.pg_opclass op ON op.oid OPERATOR(pg_catalog.=) classes.oid
                  WHERE op.opcnamespace OPERATOR(pg_catalog.<>) 'pg_catalog'::pg_catalog.regnamespace
                     OR op.opcname OPERATOR(pg_catalog.<>) CASE WHEN classes.position OPERATOR(pg_catalog.=) 2 THEN 'int8_ops' ELSE 'bytea_ops' END
              )
        )"#
);
/// Suffix of the catalog predicate checking the legacy v1 Queue task due-job index (reusing built-in btree checks).
pub const PG_QUEUE_TASK_DUE_INDEX_CHECK_SUFFIX_SQL: &str = concat!(
	r#", 'UTF8'))
              AND am.amname OPERATOR(pg_catalog.=) 'btree'
              AND NOT idx.indisunique"#,
	builtin_btree_index_conditions!(),
	r#"
              AND idx.indnatts OPERATOR(pg_catalog.=) 4 AND idx.indnkeyatts OPERATOR(pg_catalog.=) 4
              AND idx.indoption OPERATOR(pg_catalog.=) '0 0 0 0'::pg_catalog.int2vector
              AND idx.indcollation[0] OPERATOR(pg_catalog.=) 0::pg_catalog.oid
              AND idx.indcollation[1] OPERATOR(pg_catalog.=) 'pg_catalog."default"'::pg_catalog.regcollation::pg_catalog.oid
              AND idx.indcollation[2] OPERATOR(pg_catalog.=) 0::pg_catalog.oid
              AND idx.indcollation[3] OPERATOR(pg_catalog.=) 0::pg_catalog.oid
              AND pg_catalog.regexp_replace(pg_catalog.pg_get_expr(idx.indpred, idx.indrelid, false), '[()]', '', 'g')
                  OPERATOR(pg_catalog.=) 'body IS NOT NULL AND index_fields -> ''737461747573''::text ->> ''value''::text = ''70656e64696e67''::text'
              AND pg_catalog.pg_get_indexdef(idx.indexrelid, 1, false) OPERATOR(pg_catalog.=) 'namespace'
              AND pg_catalog.pg_get_indexdef(idx.indexrelid, 4, false) OPERATOR(pg_catalog.=) 'key'
              AND pg_catalog.regexp_replace(pg_catalog.pg_get_indexdef(idx.indexrelid, 2, false), '[()]', '', 'g')
                  OPERATOR(pg_catalog.=) 'index_fields -> ''7461736b5f6e616d65''::text ->> ''value''::text'
              AND pg_catalog.regexp_replace(pg_catalog.pg_get_indexdef(idx.indexrelid, 3, false), '[()]', '', 'g')
                  OPERATOR(pg_catalog.=) 'index_fields -> ''72756e5f61745f6f725f6166746572''::text ->> ''value''::text::bigint'
              AND NOT EXISTS (
                  SELECT 1 FROM pg_catalog.unnest(idx.indclass::pg_catalog.oid[]) WITH ORDINALITY AS classes(oid, position)
                  JOIN pg_catalog.pg_opclass op ON op.oid OPERATOR(pg_catalog.=) classes.oid
                  WHERE op.opcnamespace OPERATOR(pg_catalog.<>) 'pg_catalog'::pg_catalog.regnamespace
                     OR op.opcname OPERATOR(pg_catalog.<>) CASE classes.position
                         WHEN 2 THEN 'text_ops'
                         WHEN 3 THEN 'int8_ops'
                         ELSE 'bytea_ops'
                     END
              )
        )"#
);
/// Suffix of the catalog predicate checking the v2 Queue task due-job index (`COLLATE pg_catalog."C"`).
pub const PG_QUEUE_TASK_DUE_INDEX_V2_CHECK_SUFFIX_SQL: &str = concat!(
	r#", 'UTF8'))
              AND am.amname OPERATOR(pg_catalog.=) 'btree'
              AND NOT idx.indisunique"#,
	builtin_btree_index_conditions!(),
	r#"
              AND idx.indnatts OPERATOR(pg_catalog.=) 4 AND idx.indnkeyatts OPERATOR(pg_catalog.=) 4
              AND idx.indoption OPERATOR(pg_catalog.=) '0 0 0 0'::pg_catalog.int2vector
              AND idx.indcollation[0] OPERATOR(pg_catalog.=) 0::pg_catalog.oid
              AND idx.indcollation[1] OPERATOR(pg_catalog.=) 'pg_catalog."C"'::pg_catalog.regcollation::pg_catalog.oid
              AND idx.indcollation[2] OPERATOR(pg_catalog.=) 0::pg_catalog.oid
              AND idx.indcollation[3] OPERATOR(pg_catalog.=) 0::pg_catalog.oid
              AND pg_catalog.regexp_replace(pg_catalog.pg_get_expr(idx.indpred, idx.indrelid, false), '[()]', '', 'g')
                  OPERATOR(pg_catalog.=) 'body IS NOT NULL AND index_fields -> ''737461747573''::text ->> ''value''::text COLLATE "C" = ''70656e64696e67''::text'
              AND pg_catalog.pg_get_indexdef(idx.indexrelid, 1, false) OPERATOR(pg_catalog.=) 'namespace'
              AND pg_catalog.pg_get_indexdef(idx.indexrelid, 4, false) OPERATOR(pg_catalog.=) 'key'
              AND pg_catalog.regexp_replace(pg_catalog.pg_get_indexdef(idx.indexrelid, 2, false), '[()]', '', 'g')
                  OPERATOR(pg_catalog.=) 'index_fields -> ''7461736b5f6e616d65''::text ->> ''value''::text'
              AND pg_catalog.regexp_replace(pg_catalog.pg_get_indexdef(idx.indexrelid, 3, false), '[()]', '', 'g')
                  OPERATOR(pg_catalog.=) 'index_fields -> ''72756e5f61745f6f725f6166746572''::text ->> ''value''::text::bigint'
              AND NOT EXISTS (
                  SELECT 1 FROM pg_catalog.unnest(idx.indclass::pg_catalog.oid[]) WITH ORDINALITY AS classes(oid, position)
                  JOIN pg_catalog.pg_opclass op ON op.oid OPERATOR(pg_catalog.=) classes.oid
                  WHERE op.opcnamespace OPERATOR(pg_catalog.<>) 'pg_catalog'::pg_catalog.regnamespace
                     OR op.opcname OPERATOR(pg_catalog.<>) CASE classes.position
                         WHEN 2 THEN 'text_ops'
                         WHEN 3 THEN 'int8_ops'
                         ELSE 'bytea_ops'
                     END
              )
        )"#
);
macro_rules! queue_status_time_index_check_suffix {
	($time_field_hex:literal, $collation_reg:literal) => {
		concat!(
			r#", 'UTF8'))
              AND am.amname OPERATOR(pg_catalog.=) 'btree'
              AND NOT idx.indisunique"#,
			builtin_btree_index_conditions!(),
			r#"
              AND idx.indnatts OPERATOR(pg_catalog.=) 4 AND idx.indnkeyatts OPERATOR(pg_catalog.=) 4
              AND idx.indoption OPERATOR(pg_catalog.=) '0 0 0 0'::pg_catalog.int2vector
              AND idx.indcollation[0] OPERATOR(pg_catalog.=) 0::pg_catalog.oid
              AND idx.indcollation[1] OPERATOR(pg_catalog.=) '"#,
			$collation_reg,
			r#"'::pg_catalog.regcollation::pg_catalog.oid
              AND idx.indcollation[2] OPERATOR(pg_catalog.=) 0::pg_catalog.oid
              AND idx.indcollation[3] OPERATOR(pg_catalog.=) 0::pg_catalog.oid
              AND idx.indpred IS NULL
              AND pg_catalog.pg_get_indexdef(idx.indexrelid, 1, false) OPERATOR(pg_catalog.=) 'namespace'
              AND pg_catalog.pg_get_indexdef(idx.indexrelid, 4, false) OPERATOR(pg_catalog.=) 'key'
              AND pg_catalog.regexp_replace(pg_catalog.pg_get_indexdef(idx.indexrelid, 2, false), '[()]', '', 'g')
                  OPERATOR(pg_catalog.=) 'index_fields -> ''737461747573''::text ->> ''value''::text'
              AND pg_catalog.regexp_replace(pg_catalog.pg_get_indexdef(idx.indexrelid, 3, false), '[()]', '', 'g')
                  OPERATOR(pg_catalog.=) 'index_fields -> ''"#,
			$time_field_hex,
			r#"''::text ->> ''value''::text::bigint'
              AND NOT EXISTS (
                  SELECT 1 FROM pg_catalog.unnest(idx.indclass::pg_catalog.oid[]) WITH ORDINALITY AS classes(oid, position)
                  JOIN pg_catalog.pg_opclass op ON op.oid OPERATOR(pg_catalog.=) classes.oid
                  WHERE op.opcnamespace OPERATOR(pg_catalog.<>) 'pg_catalog'::pg_catalog.regnamespace
                     OR op.opcname OPERATOR(pg_catalog.<>) CASE classes.position
                         WHEN 2 THEN 'text_ops'
                         WHEN 3 THEN 'int8_ops'
                         ELSE 'bytea_ops'
                     END
              )
        )"#
		)
	};
}
/// Suffix of the catalog predicate checking the Queue due-job selection index (`COLLATE pg_catalog."C"`).
pub const PG_QUEUE_DUE_INDEX_CHECK_SUFFIX_SQL: &str =
	queue_status_time_index_check_suffix!("72756e5f61745f6f725f6166746572", r#"pg_catalog."C""#);
/// Suffix of the catalog predicate checking the legacy Queue due-job selection index (ambient collation).
pub const PG_QUEUE_DUE_INDEX_LEGACY_CHECK_SUFFIX_SQL: &str = queue_status_time_index_check_suffix!(
	"72756e5f61745f6f725f6166746572",
	r#"pg_catalog."default""#
);
/// Suffix of the catalog predicate checking the Queue running-job selection index (`COLLATE pg_catalog."C"`).
pub const PG_QUEUE_RUNNING_INDEX_CHECK_SUFFIX_SQL: &str = queue_status_time_index_check_suffix!(
	"657865637574696f6e5f6865617274626561745f6174",
	r#"pg_catalog."C""#
);
/// Suffix of the catalog predicate checking the legacy Queue running-job selection index (ambient collation).
pub const PG_QUEUE_RUNNING_INDEX_LEGACY_CHECK_SUFFIX_SQL: &str = queue_status_time_index_check_suffix!(
	"657865637574696f6e5f6865617274626561745f6174",
	r#"pg_catalog."default""#
);
/// Suffix of the catalog predicate checking the Queue finished-job selection index (`COLLATE pg_catalog."C"`).
pub const PG_QUEUE_FINISHED_INDEX_CHECK_SUFFIX_SQL: &str =
	queue_status_time_index_check_suffix!("66696e69736865645f6174", r#"pg_catalog."C""#);
/// Suffix of the catalog predicate checking the legacy Queue finished-job selection index (ambient collation).
pub const PG_QUEUE_FINISHED_INDEX_LEGACY_CHECK_SUFFIX_SQL: &str =
	queue_status_time_index_check_suffix!("66696e69736865645f6174", r#"pg_catalog."default""#);
/// Suffix of the catalog predicate checking the Queue dead-letters selection index.
pub const PG_QUEUE_DEAD_LETTERS_INDEX_CHECK_SUFFIX_SQL: &str = concat!(
	r#", 'UTF8'))
              AND am.amname OPERATOR(pg_catalog.=) 'btree'
              AND NOT idx.indisunique"#,
	builtin_btree_index_conditions!(),
	r#"
              AND idx.indnatts OPERATOR(pg_catalog.=) 3 AND idx.indnkeyatts OPERATOR(pg_catalog.=) 3
              AND idx.indoption OPERATOR(pg_catalog.=) '0 0 0'::pg_catalog.int2vector
              AND idx.indcollation OPERATOR(pg_catalog.=) '0 0 0'::pg_catalog.oidvector
              AND idx.indpred IS NULL
              AND pg_catalog.pg_get_indexdef(idx.indexrelid, 1, false) OPERATOR(pg_catalog.=) 'namespace'
              AND pg_catalog.pg_get_indexdef(idx.indexrelid, 3, false) OPERATOR(pg_catalog.=) 'key'
              AND pg_catalog.regexp_replace(pg_catalog.pg_get_indexdef(idx.indexrelid, 2, false), '[()]', '', 'g')
                  OPERATOR(pg_catalog.=) 'index_fields -> ''646561645f6c657474657265645f6174''::text ->> ''value''::text::bigint'
              AND NOT EXISTS (
                  SELECT 1 FROM pg_catalog.unnest(idx.indclass::pg_catalog.oid[]) WITH ORDINALITY AS classes(oid, position)
                  JOIN pg_catalog.pg_opclass op ON op.oid OPERATOR(pg_catalog.=) classes.oid
                  WHERE op.opcnamespace OPERATOR(pg_catalog.<>) 'pg_catalog'::pg_catalog.regnamespace
                     OR op.opcname OPERATOR(pg_catalog.<>) CASE WHEN classes.position OPERATOR(pg_catalog.=) 2 THEN 'int8_ops' ELSE 'bytea_ops' END
              )
        )"#
);
/// Suffix of the catalog predicate checking the Queue task listing index (reusing built-in btree checks).
pub const PG_QUEUE_TASK_LIST_INDEX_CHECK_SUFFIX_SQL: &str = concat!(
	r#", 'UTF8'))
              AND am.amname OPERATOR(pg_catalog.=) 'btree'
              AND NOT idx.indisunique"#,
	builtin_btree_index_conditions!(),
	r#"
              AND idx.indnatts OPERATOR(pg_catalog.=) 3 AND idx.indnkeyatts OPERATOR(pg_catalog.=) 3
              AND idx.indoption OPERATOR(pg_catalog.=) '0 0 0'::pg_catalog.int2vector
              AND idx.indcollation[0] OPERATOR(pg_catalog.=) 0::pg_catalog.oid
              AND idx.indcollation[1] OPERATOR(pg_catalog.=) 'pg_catalog."C"'::pg_catalog.regcollation::pg_catalog.oid
              AND idx.indcollation[2] OPERATOR(pg_catalog.=) 0::pg_catalog.oid
              AND pg_catalog.regexp_replace(pg_catalog.pg_get_expr(idx.indpred, idx.indrelid, false), '[()]', '', 'g')
                  OPERATOR(pg_catalog.=) 'body IS NOT NULL AND index_fields -> ''7461736b5f6e616d65''::text ->> ''value''::text IS NOT NULL'
              AND pg_catalog.pg_get_indexdef(idx.indexrelid, 1, false) OPERATOR(pg_catalog.=) 'namespace'
              AND pg_catalog.pg_get_indexdef(idx.indexrelid, 3, false) OPERATOR(pg_catalog.=) 'key'
              AND pg_catalog.regexp_replace(pg_catalog.pg_get_indexdef(idx.indexrelid, 2, false), '[()]', '', 'g')
                  OPERATOR(pg_catalog.=) 'index_fields -> ''7461736b5f6e616d65''::text ->> ''value''::text'
              AND NOT EXISTS (
                  SELECT 1 FROM pg_catalog.unnest(idx.indclass::pg_catalog.oid[]) WITH ORDINALITY AS classes(oid, position)
                  JOIN pg_catalog.pg_opclass op ON op.oid OPERATOR(pg_catalog.=) classes.oid
                  WHERE op.opcnamespace OPERATOR(pg_catalog.<>) 'pg_catalog'::pg_catalog.regnamespace
                     OR op.opcname OPERATOR(pg_catalog.<>) CASE WHEN classes.position OPERATOR(pg_catalog.=) 2 THEN 'text_ops' ELSE 'bytea_ops' END
              )
        )"#
);

/// SQL statement emitted to create the record-group attempt savepoint.
pub const RECORD_GROUP_ATTEMPT_CREATE_SAVEPOINT_SQL: &str =
	"SAVEPOINT \"paranoid_record_group_attempt\"";
/// SQL statement emitted to roll back to and release the record-group attempt savepoint.
pub const RECORD_GROUP_ATTEMPT_RESTORE_SAVEPOINT_SQL: &str = "ROLLBACK TO SAVEPOINT \"paranoid_record_group_attempt\"; RELEASE SAVEPOINT \"paranoid_record_group_attempt\"";
/// SQL statement emitted to release the record-group attempt savepoint.
pub const RECORD_GROUP_ATTEMPT_RELEASE_SAVEPOINT_SQL: &str =
	"RELEASE SAVEPOINT \"paranoid_record_group_attempt\"";

/// SQL statement emitted to create the schema-ledger creation savepoint.
pub const SCHEMA_LEDGER_CREATE_SAVEPOINT_SQL: &str = "SAVEPOINT __paranoid_schema_ledger_create";
/// SQL statement emitted to roll back to the schema-ledger creation savepoint.
pub const SCHEMA_LEDGER_RESTORE_SAVEPOINT_SQL: &str =
	"ROLLBACK TO SAVEPOINT __paranoid_schema_ledger_create";
/// SQL statement emitted to release the schema-ledger creation savepoint.
pub const SCHEMA_LEDGER_RELEASE_SAVEPOINT_SQL: &str =
	"RELEASE SAVEPOINT __paranoid_schema_ledger_create";

// ---------------------------------------------------------------------------
// Storage tables, indexes, and prefixes
// ---------------------------------------------------------------------------

/// Physical table name for the core native record storage.
pub const TABLE_PARANOID_CORE: &str = "paranoid_core";
/// Physical table name for native installation control storage.
pub const TABLE_PARANOID_CONTROL: &str = "paranoid_control";
/// Physical table name for native queue storage.
pub const TABLE_PARANOID_QUEUE: &str = "paranoid_queue";
/// Physical table name for native fleet storage.
pub const TABLE_PARANOID_FLEET: &str = "paranoid_fleet";
/// Physical table name for application-scoped native record storage.
pub const TABLE_PARANOID_APP: &str = "paranoid_app";

/// Index name for due queue jobs on the queue storage table.
pub const INDEX_PARANOID_QUEUE_DUE: &str = "paranoid_queue_due";
/// Index name for running queue jobs on the queue storage table.
pub const INDEX_PARANOID_QUEUE_RUNNING: &str = "paranoid_queue_running";
/// Index name for finished queue jobs on the queue storage table.
pub const INDEX_PARANOID_QUEUE_FINISHED: &str = "paranoid_queue_finished";
/// Index name for dead-letter queue jobs on the queue storage table.
pub const INDEX_PARANOID_QUEUE_DEAD_LETTERS: &str = "paranoid_queue_dead_letters";
/// Index name for task-filtered queue job listing.
pub const INDEX_PARANOID_QUEUE_TASK_KEY: &str = "paranoid_queue_task_key";
/// Index name for task-filtered due queue job selection.
pub const INDEX_PARANOID_QUEUE_DUE_TASK: &str = "paranoid_queue_due_task";
/// Suffix appended to a selection index name while building its online replacement concurrently.
pub const INDEX_SUFFIX_SELECTION_STAGING: &str = "_c_next";
/// Suffix appended to a superseded legacy selection index name before concurrent removal.
pub const INDEX_SUFFIX_SELECTION_RETIRED: &str = "_c_old";
/// Prefix for generated record-expiry index names.
pub const INDEX_PREFIX_PARANOID_RECORD_EXPIRY: &str = "paranoid_record_expiry_";
/// Prefix for generated document selection index names.
pub const INDEX_PREFIX_PARANOID_DOCUMENT: &str = "paranoid_index_";

// ---------------------------------------------------------------------------
// Protocol, installation, runtime, KV, Fleet, and Queue identifiers
// ---------------------------------------------------------------------------

/// Protocol fingerprint for the pre-9 state protocol definition.
pub const PROTOCOL_PRE9_STATE_V1_FINGERPRINT: &str = "paranoid.protocol.pre9-state.v1";
/// Protocol fingerprint written when v10 source writers are retired.
pub const PROTOCOL_NATIVE_SOURCE_RETIRED_V1_FINGERPRINT: &str =
	"paranoid.protocol.native-source-retired.v1";
/// Component name recorded in the schema ledger for the protocol table.
pub const PROTOCOL_SCHEMA_COMPONENT: &str = "paranoid_protocol";
/// Schema fingerprint for the protocol table.
pub const PROTOCOL_SCHEMA_FINGERPRINT: &str = "paranoid.protocol-table.v1";
/// Component name recorded in the schema ledger for the schema-ledger table itself.
pub const SCHEMA_LEDGER_SCHEMA_COMPONENT: &str = "schema_ledger";
/// Schema fingerprint for the schema-ledger table.
pub const SCHEMA_LEDGER_SCHEMA_FINGERPRINT: &str = "paranoid.schema_ledger.v1";
/// Component identifier for the native component schema ledger.
pub const COMPONENT_SCHEMA_LEDGER_COMPONENT: &str = "paranoid.component-schema-ledger";
/// Schema identifier for the native component schema ledger.
pub const COMPONENT_SCHEMA_LEDGER_SCHEMA: &str = "paranoid.component-schema-ledger";
/// Semantic contract identifier for the native component schema ledger.
pub const COMPONENT_SCHEMA_LEDGER_SEMANTICS: &str = "paranoid.component-schema-ledger.v1";
/// Key-derivation domain for the native component schema ledger.
pub const COMPONENT_SCHEMA_LEDGER_KEY_DOMAIN: &[u8] = b"paranoid.component-schema-ledger.v1";
/// Schema identifier for installation control state.
pub const INSTALLATION_CONTROL_SCHEMA: &str = "paranoid.installation-control";
/// Schema identifier for PostgreSQL backend registration state.
pub const PG_BACKEND_REGISTRATION_SCHEMA: &str = "paranoid.pg-backend-registration";
/// Hash domain for PostgreSQL native storage binding fingerprints.
pub const PG_NATIVE_STORAGE_BINDINGS_FINGERPRINT_DOMAIN: &[u8] =
	b"paranoid.pg-native-storage-bindings";
/// Hash origin tag for fresh native installation fingerprints.
pub const BINDINGS_ORIGIN_NATIVE_FRESH: &[u8] = b"native_fresh";
/// Hash origin tag for imported v10 installation fingerprints.
pub const BINDINGS_ORIGIN_IMPORTED_V10: &[u8] = b"imported_v10";
/// Hash domain for Queue selection index fingerprints.
pub const QUEUE_SELECTION_INDEXES_FINGERPRINT_DOMAIN: &[u8] = b"queue-selection-indexes.v1";
/// Hash domain for Fleet scalar placement fingerprints.
pub const FLEET_SCALAR_PLACEMENT_FINGERPRINT_DOMAIN: &[u8] = b"fleet-scalar-placement.v1";
/// Hash domain for application storage placement fingerprints.
pub const APP_STORAGE_FINGERPRINT_DOMAIN: &[u8] = b"application-storage.v2";
/// Advisory lock class identifier for installation bootstrap serialization.
pub const INSTALLATION_BOOTSTRAP_LOCK_CLASS_ID: i32 = i32::from_be_bytes(*b"para");
/// Advisory lock object identifier for installation bootstrap serialization.
pub const INSTALLATION_BOOTSTRAP_LOCK_OBJECT_ID: i32 = i32::from_be_bytes(*b"boot");
/// Storage identity bytes for application scopes.
pub const APP_STORAGE_IDENTITY: &[u8] = b"paranoid.app";

/// Record namespace for installation control records.
pub const NAMESPACE_INSTALLATION: &[u8] = b"installation";
/// Record key for the singleton installation control record.
pub const CONTROL_RECORD_KEY: &[u8] = b"control";
/// Record namespace for runtime participant records.
pub const NAMESPACE_PARTICIPANTS: &[u8] = b"participants";
/// Record namespace for native counter records.
pub const NAMESPACE_COUNTERS: &[u8] = b"counters";
/// Record namespace for native component schema ledger records.
pub const NAMESPACE_COMPONENT_SCHEMAS: &[u8] = b"component_schemas";
/// Record namespace for native lease records.
pub const NAMESPACE_LEASES: &[u8] = b"leases";
/// Record namespace for core raw KV records.
pub const NAMESPACE_RAW_KV: &[u8] = b"raw";
/// Record namespace for native Queue job records.
pub const NAMESPACE_QUEUE_JOBS: &[u8] = b"jobs";
/// Record namespace for native Queue active deduplication records.
pub const NAMESPACE_QUEUE_ACTIVE_DEDUPE: &[u8] = b"active_dedupe";
/// Record namespace for native Queue dead-letter records.
pub const NAMESPACE_QUEUE_DEAD_LETTERS: &[u8] = b"dead_letters";
/// Record namespace for native Queue dead-letter original job snapshots.
pub const NAMESPACE_QUEUE_DEAD_LETTER_ORIGINALS: &[u8] = b"dead_letter_originals";
/// Record namespace for native Queue pause records.
pub const NAMESPACE_QUEUE_PAUSES: &[u8] = b"pauses";
/// Record namespace for native Fleet Once completion records.
pub const NAMESPACE_FLEET_ONCE_COMPLETION: &[u8] = b"once_completion";
/// Record namespace for native Fleet cache epoch records.
pub const NAMESPACE_FLEET_CACHE_EPOCH: &[u8] = b"cache_epoch";
/// Record namespace for native Fleet topic sequence records.
pub const NAMESPACE_FLEET_TOPIC_SEQUENCE: &[u8] = b"topic_sequence";
/// Record namespace for native Fleet subscription cursor records.
pub const NAMESPACE_FLEET_SUBSCRIPTION_CURSOR: &[u8] = b"subscription_cursor";

/// Durable storage-binding role label for installation control.
pub const BINDING_ROLE_CONTROL: &str = "control";
/// Durable storage-binding role label for runtime participation.
pub const BINDING_ROLE_PARTICIPATION: &str = "participation";
/// Durable storage-binding role label for native counters.
pub const BINDING_ROLE_COUNTER: &str = "Counter";
/// Durable storage-binding role label for the component schema ledger.
pub const BINDING_ROLE_COMPONENT_SCHEMA_LEDGER: &str = "component schema ledger";
/// Durable storage-binding role label for native leases.
pub const BINDING_ROLE_LEASES: &str = "leases";
/// Durable storage-binding role label for core raw KV.
pub const BINDING_ROLE_RAW_KV: &str = "raw KV";
/// Durable storage-binding role label for Queue jobs.
pub const BINDING_ROLE_QUEUE_JOBS: &str = "Queue jobs";
/// Durable storage-binding role label for Queue active dedupe.
pub const BINDING_ROLE_QUEUE_ACTIVE_DEDUPE: &str = "Queue active dedupe";
/// Durable storage-binding role label for Queue dead letters.
pub const BINDING_ROLE_QUEUE_DEAD_LETTERS: &str = "Queue dead letters";
/// Durable storage-binding role label for Queue dead-letter originals.
pub const BINDING_ROLE_QUEUE_DEAD_LETTER_ORIGINALS: &str = "Queue dead-letter originals";
/// Durable storage-binding role label for Queue pauses.
pub const BINDING_ROLE_QUEUE_PAUSES: &str = "Queue pauses";
/// Durable storage-binding role label for Fleet Once completions.
pub const BINDING_ROLE_FLEET_ONCE_COMPLETION: &str = "Fleet Once completion";
/// Durable storage-binding role label for Fleet cache epochs.
pub const BINDING_ROLE_FLEET_CACHE_EPOCH: &str = "Fleet Cache epoch";
/// Durable storage-binding role label for Fleet topic sequences.
pub const BINDING_ROLE_FLEET_TOPIC_SEQUENCE: &str = "Fleet Topic sequence";
/// Durable storage-binding role label for Fleet subscription cursors.
pub const BINDING_ROLE_FLEET_SUBSCRIPTION_CURSOR: &str = "Fleet subscription cursor";

/// Schema-ledger component name for the v10 import inverse association.
pub const V10_IMPORT_BINDING_COMPONENT: &str = "paranoid.native_v10_import_binding";
/// Hash domain for v10 import inverse association fingerprints.
pub const V10_IMPORT_BINDING_DOMAIN: &[u8] = b"paranoid.pg-v10-import-association";
/// Schema-instance-key part label for the v10 source protocol table.
pub const V10_IMPORT_ASSOCIATION_PROTOCOL_TABLE_KEY: &str = "protocol_table";
/// Hash domain for v10 bootstrap source binding fingerprints.
pub const V10_SOURCE_BINDING_DOMAIN: &[u8] = b"paranoid.pg-v10-bootstrap-binding";
/// Schema-local name of the v10 bootstrap protocol table.
pub const V10_BOOTSTRAP_PROTOCOL_TABLE: &str = "protocol";
/// Schema-local name of the v10 bootstrap schema-ledger table.
pub const V10_BOOTSTRAP_SCHEMA_LEDGER_TABLE: &str = "schema_ledger";
/// Schema-local name of the v10 bootstrap KV table.
pub const V10_BOOTSTRAP_KV_TABLE: &str = "kv_store";
/// Schema-local name of the v10 bootstrap Fleet state table.
pub const V10_BOOTSTRAP_FLEET_STATE_TABLE: &str = "fleet_state";
/// Schema-local name of the v10 bootstrap Fleet coordination table.
pub const V10_BOOTSTRAP_FLEET_COORDINATION_TABLE: &str = "fleet_coordination";
/// Schema-local name of the v10 bootstrap Fleet fencing-counter table.
pub const V10_BOOTSTRAP_FLEET_FENCING_COUNTER_TABLE: &str = "fleet_fencing_counters";
/// Schema-local name of the v10 bootstrap Queue jobs table.
pub const V10_BOOTSTRAP_QUEUE_JOBS_TABLE: &str = "queue_jobs";
/// Schema-local name of the v10 bootstrap Queue dead-letter table.
pub const V10_BOOTSTRAP_QUEUE_DEAD_LETTER_TABLE: &str = "queue_dead_letters";
/// Schema-local name of the v10 bootstrap Queue pause table.
pub const V10_BOOTSTRAP_QUEUE_PAUSE_TABLE: &str = "queue_pauses";

/// Schema identifier for runtime participant records.
pub const RUNTIME_PARTICIPANT_SCHEMA: &str = "paranoid.runtime-participant";
/// Persisted projection field name indexing runtime participant expiry.
pub const PARTICIPANT_EXPIRY_INDEX: &str = "participation_expires_at";
/// Component identifier for runtime participation.
pub const RUNTIME_PARTICIPATION_COMPONENT: &str = "paranoid.runtime-participation";
/// Semantic contract identifier for v1 runtime participation.
pub const RUNTIME_PARTICIPATION_SEMANTICS_V1: &str = "paranoid.runtime-participation.v1";
/// Semantic contract identifier for native-origin transition runtime participation.
pub const RUNTIME_PARTICIPATION_NATIVE_ORIGIN_TRANSITION_V1: &str =
	"paranoid.runtime-participation.native-origin-transition.v1";
/// Schema-ledger component name for the queue task list index.
pub const QUEUE_TASK_LIST_INDEX_COMPONENT: &str = "paranoid.queue-task-list-index";
/// Schema-ledger fingerprint for the queue task list index.
pub const QUEUE_TASK_LIST_INDEX_FINGERPRINT: &str = "valued.namespace-task-c-key.btree.v1";
/// Schema-ledger component name for the queue task selection index.
pub const QUEUE_TASK_SELECTION_INDEX_COMPONENT: &str = "paranoid.queue-task-selection-index";
/// Schema-ledger fingerprint for the legacy v1 queue task selection index.
pub const QUEUE_TASK_SELECTION_INDEX_FINGERPRINT: &str = "pending.namespace-task-due-key.btree.v1";
/// Schema-ledger fingerprint for the v2 queue task selection index (`COLLATE pg_catalog."C"`).
pub const QUEUE_TASK_SELECTION_INDEX_V2_FINGERPRINT: &str =
	"pending.namespace-task-c-due-key.btree.v2";
/// Schema-ledger component name for the queue due-job selection index.
pub const QUEUE_DUE_SELECTION_INDEX_COMPONENT: &str = "paranoid.queue-due-selection-index";
/// Schema-ledger fingerprint for the queue due-job selection index (`COLLATE pg_catalog."C"`).
pub const QUEUE_DUE_SELECTION_INDEX_FINGERPRINT: &str = "namespace-status-c-due-key.btree.v1";
/// Schema-ledger component name for the queue running-job selection index.
pub const QUEUE_RUNNING_SELECTION_INDEX_COMPONENT: &str = "paranoid.queue-running-selection-index";
/// Schema-ledger fingerprint for the queue running-job selection index (`COLLATE pg_catalog."C"`).
pub const QUEUE_RUNNING_SELECTION_INDEX_FINGERPRINT: &str =
	"namespace-status-c-heartbeat-key.btree.v1";
/// Schema-ledger component name for the queue finished-job selection index.
pub const QUEUE_FINISHED_SELECTION_INDEX_COMPONENT: &str =
	"paranoid.queue-finished-selection-index";
/// Schema-ledger fingerprint for the queue finished-job selection index (`COLLATE pg_catalog."C"`).
pub const QUEUE_FINISHED_SELECTION_INDEX_FINGERPRINT: &str =
	"namespace-status-c-finished-key.btree.v1";
/// Schema-ledger component name for the queue dead-letters selection index.
pub const QUEUE_DEAD_LETTERS_SELECTION_INDEX_COMPONENT: &str =
	"paranoid.queue-dead-letters-selection-index";
/// Schema-ledger fingerprint for the queue dead-letters selection index.
pub const QUEUE_DEAD_LETTERS_SELECTION_INDEX_FINGERPRINT: &str =
	"namespace-dead-lettered-key.btree.v1";
/// Schema-ledger component name for the record-expiry index.
pub const RECORD_EXPIRY_INDEX_COMPONENT: &str = "paranoid.record-expiry-index";
/// Schema-ledger fingerprint for the record-expiry index.
pub const RECORD_EXPIRY_INDEX_FINGERPRINT: &str = "valued.namespace-expiry-key.btree.v1";
/// Lease key part for native queue cleanup coordination.
pub const NATIVE_QUEUE_CLEANUP_LEASE_KEY: &str = "paranoid.native-queue-cleanup.v1";

/// Component identifier for raw KV storage.
pub const RAW_KV_COMPONENT: &str = "paranoid.raw-kv";
/// Semantic contract identifier for raw KV storage.
pub const RAW_KV_SEMANTICS_V1: &str = "paranoid.raw-kv.v1";
/// Semantic contract identifier for core raw KV storage.
pub const CORE_RAW_SEMANTICS_V1: &str = "paranoid.core-raw.v1";
/// Associated-data header prefix for encrypted raw KV values.
pub const RAW_KV_ITEM_ASSOCIATED_DATA_HEADER: &[u8] = b"paranoid.kv.raw.v1\0";
/// Associated-data scope tag for core raw KV records.
pub const RAW_KV_CORE_SCOPE_TAG: u8 = 0x00;
/// Associated-data scope tag for application-scoped raw KV records.
pub const RAW_KV_APP_SCOPE_TAG: u8 = 0x01;
/// Schema-ledger component name for v10 KV storage.
pub const KV_SCHEMA_COMPONENT: &str = "kv";
/// Schema-ledger fingerprint for v10 KV storage.
pub const KV_SCHEMA_FINGERPRINT: &str = "paranoid.kv.v1";
/// Object-kind prefix used by deterministic v10 migration index identifiers.
pub const MIGRATION_INDEX_KIND: &str = "idx";
/// Deterministic v10 index suffix for `expires_at` indexes.
pub const MIGRATION_EXPIRES_AT_INDEX_SUFFIX: &str = "expires_at";
/// Deterministic v10 index suffix for `key_pattern` indexes.
pub const MIGRATION_KEY_PATTERN_INDEX_SUFFIX: &str = "key_pattern";
/// Deterministic v10 index suffix for `updated_at` indexes.
pub const MIGRATION_UPDATED_AT_INDEX_SUFFIX: &str = "updated_at";
/// Separator used when composing persisted colon-delimited KV and Lease keys.
pub const KEY_SEPARATOR: &str = "::";
/// Separator placed between a Lease holder prefix and its generated sortable identifier.
pub const HOLDER_SEPARATOR: &str = ":";
/// Persisted projection field name indexing native Lease claim expiry.
pub const LEASE_CLAIM_EXPIRY_INDEX: &str = "claim_expires_at";
/// Capability identifier for compound PostgreSQL document selection index expressions.
pub const DOCUMENT_INDEX_COMPOUND_EXPRESSIONS_V1: &str =
	"paranoid.pg.document-index.compound-expressions.v1";
/// Hash domain for generated PostgreSQL document selection index names.
pub const DOCUMENT_INDEX_NAME_DOMAIN: &[u8] = b"paranoid.document-index-name.v1";

/// Schema-ledger component name for v10 Fleet storage.
pub const FLEET_SCHEMA_COMPONENT: &str = "fleet";
/// Schema migration fingerprint for Fleet v1.
pub const FLEET_MIGRATION_FINGERPRINT_V1: &str = "paranoid.fleet.v1";
/// Legacy v8 Fleet schema fingerprint accepted during v10 source inspection.
pub const FLEET_V8_SCHEMA_FINGERPRINT: &str = "paranoid.fleet.v8";
/// Schema-instance-key part label for the v10 Fleet state table.
pub const FLEET_SOURCE_STATE_TABLE_KEY: &str = "state_table";
/// Schema-instance-key part label for the v10 Fleet coordination table.
pub const FLEET_SOURCE_COORDINATION_TABLE_KEY: &str = "coordination_table";
/// Schema-instance-key part label for the v10 Fleet fencing-counter table.
pub const FLEET_SOURCE_FENCING_COUNTER_TABLE_KEY: &str = "fencing_counter_table";
/// Synthetic root key used only to validate Fleet key length bounds.
pub const FLEET_KEY_VALIDATION_ROOT_KEY: &str = "__paranoid_fleet";
/// Synthetic key part used only to validate Fleet key length bounds.
pub const FLEET_KEY_VALIDATION_PART: &str = "validation";
/// Fleet key part for mutex records.
pub const FLEET_MUTEX_KEY_PART: &str = "mutex";
/// Fleet key part for counter records.
pub const FLEET_COUNTER_KEY_PART: &str = "counter";
/// Fleet key part for semaphore records.
pub const FLEET_SEMAPHORE_KEY_PART: &str = "semaphore";
/// Fleet key part for throttler records.
pub const FLEET_THROTTLER_KEY_PART: &str = "throttler";
/// Fleet key part for Once records.
pub const FLEET_ONCE_KEY_PART: &str = "once";
/// Fleet key part for cache records.
pub const FLEET_CACHE_KEY_PART: &str = "cache";
/// Fleet key part for topic records.
pub const FLEET_TOPIC_KEY_PART: &str = "topic";
/// Fleet key part for cron records.
pub const FLEET_CRON_KEY_PART: &str = "cron";
/// Fleet key part for Once completion records.
pub const FLEET_ONCE_COMPLETION_KEY_PART: &str = "completion";
/// Fleet key part for Once mutex records.
pub const FLEET_ONCE_MUTEX_KEY_PART: &str = "mutex";
/// Fleet key part for Once done records.
pub const FLEET_ONCE_DONE_KEY_PART: &str = "done";
/// Fleet key part for counter value records.
pub const FLEET_COUNTER_VALUE_KEY_PART: &str = "value";
/// Fleet key part for semaphore slot records.
pub const FLEET_SEMAPHORE_SLOTS_KEY_PART: &str = "slots";
/// Fleet key part for throttler state records.
pub const FLEET_THROTTLER_STATE_KEY_PART: &str = "state";
/// Fleet key part for coalescing cache value records.
pub const COALESCING_CACHE_VALUE_KEY_PART: &str = "value";
/// Fleet key part for coalescing cache epoch records.
pub const COALESCING_CACHE_EPOCH_KEY_PART: &str = "epoch";
/// Fleet key part for coalescing cache mutex records.
pub const COALESCING_CACHE_MUTEX_KEY_PART: &str = "mutex";
/// Fleet key part for topic sequence records.
pub const TOPIC_SEQUENCE_KEY_PART: &str = "sequence";
/// Fleet key part for topic event records.
pub const TOPIC_EVENTS_KEY_PART: &str = "events";
/// Fleet key part for topic subscription records.
pub const TOPIC_SUBSCRIPTIONS_KEY_PART: &str = "subscriptions";
/// Fleet key part for topic cursor records.
pub const TOPIC_CURSOR_KEY_PART: &str = "cursor";
/// Fleet key part for topic polling mutex records.
pub const TOPIC_POLLING_MUTEX_KEY_PART: &str = "polling_mutex";
/// Resource-key family tag for native semaphores.
pub const FLEET_SEMAPHORE_FAMILY: &[u8] = b"semaphore";
/// Resource-key family tag for native throttlers.
pub const FLEET_THROTTLER_FAMILY: &[u8] = b"throttler";
/// Payload-identity family tag for native cache entries.
pub const FLEET_PAYLOAD_CACHE_ENTRY_FAMILY: &[u8] = b"cache-entry";
/// Payload-identity family tag for native topic events.
pub const FLEET_PAYLOAD_TOPIC_EVENT_FAMILY: &[u8] = b"topic-event";
/// Scalar-key family tag for native Once completions.
pub const FLEET_SCALAR_ONCE_COMPLETION_FAMILY: &[u8] = b"once-completion";
/// Scalar-key family tag for native cache epochs.
pub const FLEET_SCALAR_CACHE_EPOCH_FAMILY: &[u8] = b"cache-epoch";
/// Scalar-key family tag for native topic sequences.
pub const FLEET_SCALAR_TOPIC_SEQUENCE_FAMILY: &[u8] = b"topic-sequence";
/// Scalar-key family tag for native topic subscription cursors.
pub const FLEET_SCALAR_SUBSCRIPTION_CURSOR_FAMILY: &[u8] = b"subscription-cursor";
/// Binary key prefix for keyed rate-limiter records.
pub const RATE_LIMITER_KEY_PREFIX: &[u8] = b"prl\x02";
/// Key-kind byte tagging keyed rate-limiter group configuration records.
pub const RATE_LIMITER_KEY_KIND_CONFIG: u8 = 0x00;
/// Key-kind byte tagging keyed rate-limiter per-key bucket records.
pub const RATE_LIMITER_KEY_KIND_BUCKET: u8 = 0x01;
/// BLAKE3 derive-key context for keyed rate-limiter bucket keys.
pub const RATE_LIMITER_KEY_HASH_CONTEXT: &str = "paranoid/keyed-rate-limit/v1";
/// Binary record format version for keyed rate-limiter records.
pub const RATE_LIMITER_RECORD_FORMAT: u8 = 1;
/// Component identifier for the v10 Lease source coexistence bridge.
pub const LEASE_SOURCE_COMPONENT: &str = "paranoid.lease.source.v10";
/// Semantic contract identifier for the v10 Lease import bridge.
pub const LEASE_SOURCE_SEMANTICS: &str = "paranoid.lease.source.v10.import.v1";
/// Semantic contract identifier for the v10 Lease SQL coexistence bridge.
pub const LEASE_SOURCE_SQL_SEMANTICS: &str = "paranoid.lease.source.v10.sql.v1";
/// Component identifier for the v10 Fleet scalar source coexistence bridge.
pub const FLEET_SCALAR_SOURCE_COMPONENT: &str = "paranoid.fleet.scalar-source.v10";
/// Semantic contract identifier for the v10 Fleet scalar source coexistence bridge.
pub const FLEET_SCALAR_SOURCE_SEMANTICS: &str =
	"paranoid.fleet.scalar-source.v10.coexist-and-import.v1";
/// Hash domain for Fleet resource keys.
pub const FLEET_RESOURCE_DOMAIN: &[u8] = b"paranoid.fleet.resource.v1";
/// Hash domain for Fleet throttler outcome keys.
pub const FLEET_THROTTLER_OUTCOME_DOMAIN: &[u8] = b"paranoid.fleet.throttler.outcome.v1";
/// Hash domain for Fleet scalar resource keys.
pub const FLEET_SCALAR_RESOURCE_DOMAIN: &[u8] = b"paranoid.fleet.scalar-resource.v1";
/// Hash domain for Fleet payload identities.
pub const FLEET_PAYLOAD_IDENTITY_DOMAIN: &[u8] = b"paranoid.fleet.payload.v1";
/// Hash domain for Fleet Once mutex identities.
pub const FLEET_ONCE_MUTEX_DOMAIN: &[u8] = b"paranoid.fleet.once-mutex.v1";
/// Lease key prefix for native mutexes.
pub const NATIVE_MUTEX_LEASE_KEY_PREFIX: &str = "paranoid.native-mutex.v1";
/// Lease key prefix for native crons.
pub const NATIVE_CRON_LEASE_KEY_PREFIX: &str = "paranoid.native-cron.v1";
/// Lease key prefix for native Once coordination.
pub const NATIVE_ONCE_LEASE_KEY_PREFIX: &str = "paranoid.native-once.v1";
/// Digest lease key prefix for native Once coordination.
pub const NATIVE_ONCE_DIGEST_LEASE_KEY_PREFIX: &str = "paranoid.native-once.v1.digest";
/// Lease key prefix for native coalescing caches.
pub const NATIVE_CACHE_LEASE_KEY_PREFIX: &str = "paranoid.native-cache.v1";
/// Digest lease key prefix for native coalescing caches.
pub const NATIVE_CACHE_DIGEST_LEASE_KEY_PREFIX: &str = "paranoid.native-cache.v1.digest";

/// Component identifier for native leases.
pub const LEASE_COMPONENT: &str = "paranoid.lease";
/// Schema identifier for native leases.
pub const LEASE_SCHEMA: &str = "paranoid.lease";
/// Semantic contract identifier for native leases.
pub const LEASE_SEMANTICS_V1: &str = "paranoid.lease.v1";
/// Component identifier for native Once completions.
pub const ONCE_COMPLETION_COMPONENT: &str = "paranoid.once-completion";
/// Schema identifier for native Once completions.
pub const ONCE_COMPLETION_SCHEMA: &str = "paranoid.once-completion";
/// Semantic contract identifier for native Once completions.
pub const ONCE_COMPLETION_SEMANTICS_V1: &str = "paranoid.once-completion.v1";
/// Component identifier for native counters.
pub const COUNTER_COMPONENT: &str = "paranoid.counter";
/// Schema identifier for native counters.
pub const COUNTER_SCHEMA: &str = "paranoid.counter";
/// Semantic contract identifier for native counters.
pub const COUNTER_SEMANTICS_V1: &str = "paranoid.counter.v1";
/// Schema identifier for native cache entries.
pub const CACHE_ENTRY_SCHEMA: &str = "paranoid.cache-entry";
/// Semantic contract identifier for native cache entries.
pub const CACHE_ENTRY_SEMANTICS_V1: &str = "paranoid.cache-entry.v1";
/// Component identifier for native cache epochs.
pub const CACHE_EPOCH_COMPONENT: &str = "paranoid.cache-epoch";
/// Schema identifier for native cache epochs.
pub const CACHE_EPOCH_SCHEMA: &str = "paranoid.cache-epoch";
/// Semantic contract identifier for native cache epochs.
pub const CACHE_EPOCH_SEMANTICS_V1: &str = "paranoid.cache-epoch.v1";
/// Component identifier for native semaphores.
pub const SEMAPHORE_COMPONENT: &str = "paranoid.semaphore";
/// Semantic contract identifier for native semaphores.
pub const SEMAPHORE_SEMANTICS_V1: &str = "paranoid.semaphore.v1";
/// Component identifier for native throttlers.
pub const THROTTLER_COMPONENT: &str = "paranoid.throttler";
/// Schema identifier for native throttler outcomes.
pub const THROTTLER_OUTCOME_SCHEMA: &str = "paranoid.throttler.outcome";
/// Semantic contract identifier for native throttlers.
pub const THROTTLER_SEMANTICS_V1: &str = "paranoid.throttler.v1";
/// Schema identifier for native topic events.
pub const TOPIC_EVENT_SCHEMA: &str = "paranoid.topic-event";
/// Semantic contract identifier for native topic events.
pub const TOPIC_EVENT_SEMANTICS_V1: &str = "paranoid.topic-event.v1";
/// Component identifier for native topic metadata.
pub const TOPIC_METADATA_COMPONENT: &str = "paranoid.topic-metadata";
/// Schema identifier for native topic sequences.
pub const TOPIC_SEQUENCE_SCHEMA: &str = "paranoid.topic-sequence";
/// Schema identifier for native topic subscription cursors.
pub const SUBSCRIPTION_CURSOR_SCHEMA: &str = "paranoid.subscription-cursor";
/// Semantic contract identifier for native topic metadata.
pub const TOPIC_METADATA_SEMANTICS_V1: &str = "paranoid.topic-metadata.v1";

/// Schema-ledger component name for v10 Queue storage.
pub const QUEUE_SCHEMA_COMPONENT: &str = "queue";
/// Schema migration fingerprint for Queue v1.
pub const QUEUE_MIGRATION_FINGERPRINT_V1: &str = "paranoid.queue.v1";
/// Schema migration fingerprint for Queue v2.
pub const QUEUE_MIGRATION_FINGERPRINT_V2: &str = "paranoid.queue.v2";
/// Separator placed between a Queue worker name and its generated sortable identifier.
pub const QUEUE_WORKER_OWNER_ID_SEPARATOR: &str = ".";
/// v10 Queue pause key representing a global pause.
pub const QUEUE_GLOBAL_PAUSE_KEY: &str = "__global__";
/// v10 Queue pause key prefix for per-task pauses.
pub const QUEUE_TASK_PAUSE_KEY_PREFIX: &str = "task:";
/// Default error message recorded when a stale running Queue job is recovered.
pub const QUEUE_STALE_EXECUTION_ERROR_MESSAGE: &str =
	"execution expired (stale threshold exceeded)";
/// Key prefix byte separating Queue job payload records from metadata records.
pub const QUEUE_JOB_PAYLOAD_KEY_PREFIX: &[u8] = &[1];
/// Leading format byte of native Queue pause record keys.
pub const QUEUE_PAUSE_KEY_VERSION: u8 = 1;
/// Discriminant byte tagging the global native Queue pause key.
pub const QUEUE_PAUSE_KEY_GLOBAL_TAG: u8 = 0;
/// Discriminant byte tagging per-task native Queue pause keys.
pub const QUEUE_PAUSE_KEY_TASK_TAG: u8 = 1;
/// Persisted text form of `JobStatus::Pending`.
pub const QUEUE_JOB_STATUS_PENDING: &str = "pending";
/// Persisted text form of `JobStatus::Running`.
pub const QUEUE_JOB_STATUS_RUNNING: &str = "running";
/// Persisted text form of `JobStatus::Completed`.
pub const QUEUE_JOB_STATUS_COMPLETED: &str = "completed";
/// Persisted text form of `JobStatus::Failed`.
pub const QUEUE_JOB_STATUS_FAILED: &str = "failed";
/// Persisted text form of `DeadLetterReason::MaxRetriesExceeded`.
pub const QUEUE_DEAD_LETTER_REASON_MAX_RETRIES_EXCEEDED: &str = "max_retries_exceeded";
/// Persisted text form of `DeadLetterReason::PermanentError`.
pub const QUEUE_DEAD_LETTER_REASON_PERMANENT_ERROR: &str = "permanent_error";
/// Persisted text form of `DeadLetterReason::OperatorAction`.
pub const QUEUE_DEAD_LETTER_REASON_OPERATOR_ACTION: &str = "operator_action";
/// Persisted text form of `DeadLetterReason::ExecutionExpired`.
pub const QUEUE_DEAD_LETTER_REASON_EXECUTION_EXPIRED: &str = "execution_expired";
/// Projection field name storing a Queue job's status.
pub const QUEUE_FIELD_STATUS: &str = "status";
/// Projection field name storing a Queue record's task name.
pub const QUEUE_FIELD_TASK_NAME: &str = "task_name";
/// Projection field name storing a pending Queue job's earliest run timestamp.
pub const QUEUE_FIELD_RUN_AT_OR_AFTER: &str = "run_at_or_after";
/// Projection field name storing a running Queue job's worker owner ID.
pub const QUEUE_FIELD_WORKER_OWNER_ID: &str = "worker_owner_id";
/// Projection field name storing whether a claimed Queue job has started execution.
pub const QUEUE_FIELD_EXECUTION_STARTED: &str = "execution_started";
/// Projection field name storing a running Queue job's heartbeat timestamp.
pub const QUEUE_FIELD_EXECUTION_HEARTBEAT_AT: &str = "execution_heartbeat_at";
/// Projection field name storing a completed or failed Queue job's finish timestamp.
pub const QUEUE_FIELD_FINISHED_AT: &str = "finished_at";
/// Projection field name storing an active Queue job's dedupe key.
pub const QUEUE_FIELD_ACTIVE_DEDUPE_KEY: &str = "active_dedupe_key";
/// Projection field name storing a dead letter's original job ID.
pub const QUEUE_FIELD_ORIGINAL_JOB_ID: &str = "original_job_id";
/// Projection field name storing a dead letter's dead-letter timestamp.
pub const QUEUE_FIELD_DEAD_LETTERED_AT: &str = "dead_lettered_at";
/// Column name of a job's last failure text in Queue v10 schema version 2.
pub const QUEUE_SOURCE_EPOCH_LAST_ERROR_COLUMN: &str = "last_error";
/// Component identifier for the v10 Queue job source coexistence bridge.
pub const QUEUE_SOURCE_COMPONENT: &str = "paranoid.queue.job.source.v10";
/// Semantic contract identifier for v10 Queue job import.
pub const QUEUE_SOURCE_SEMANTICS: &str = "paranoid.queue.job.source.v10.import.v1";
/// Semantic contract identifier for prepared v2 Queue job import.
pub const QUEUE_PREPARED_SOURCE_SEMANTICS: &str = "paranoid.queue.job.source.prepared.v2.import.v1";
/// Component identifier for the v10 Queue auxiliary source coexistence bridge.
pub const QUEUE_AUXILIARY_SOURCE_COMPONENT: &str = "paranoid.queue.auxiliary.source.v10";
/// Semantic contract identifier for v10 Queue auxiliary import.
pub const QUEUE_AUXILIARY_SOURCE_SEMANTICS: &str = "paranoid.queue.auxiliary.source.v10.import.v1";
/// Object-kind prefix used by deterministic v10 unique index identifiers.
pub const MIGRATION_UNIQUE_INDEX_KIND: &str = "uidx";
/// Object-kind prefix used by deterministic v10 check constraint identifiers.
pub const MIGRATION_CHECK_KIND: &str = "chk";
/// Deterministic v10 Queue index suffix for pending `run_at_or_after`.
pub const QUEUE_PENDING_RUN_AT_INDEX_SUFFIX: &str = "pending_run_at";
/// Deterministic v10 Queue index suffix for pending `(task_name, run_at_or_after)`.
pub const QUEUE_PENDING_TASK_RUN_AT_INDEX_SUFFIX: &str = "pending_task_run_at";
/// Deterministic v10 Queue index suffix for `(task_name, status)`.
pub const QUEUE_TASK_STATUS_INDEX_SUFFIX: &str = "task_status";
/// Deterministic v10 Queue index suffix for worker claims.
pub const QUEUE_WORKER_INDEX_SUFFIX: &str = "worker";
/// Deterministic v10 Queue index suffix for execution heartbeats.
pub const QUEUE_EXECUTION_HEARTBEAT_INDEX_SUFFIX: &str = "execution_heartbeat";
/// Deterministic v10 Queue index suffix for finished-job cleanup.
pub const QUEUE_CLEANUP_INDEX_SUFFIX: &str = "cleanup";
/// Deterministic v10 Queue index suffix for active deduplication.
pub const QUEUE_ACTIVE_DEDUPE_INDEX_SUFFIX: &str = "dedupe_active";
/// Deterministic v10 Queue index suffix for `(task_name, dead_lettered_at)`.
pub const QUEUE_TASK_DEAD_LETTERED_AT_INDEX_SUFFIX: &str = "task_dead_lettered_at";
/// Deterministic v10 Queue index suffix for dead-letter original job lookups.
pub const QUEUE_ORIGINAL_JOB_INDEX_SUFFIX: &str = "original_job";
/// Deterministic v10 Queue check suffix for allowed job statuses.
pub const QUEUE_JOB_STATUS_CONSTRAINT_SUFFIX: &str = "status_allowed";
/// Deterministic v10 Queue check suffix for job lifecycle consistency.
pub const QUEUE_JOB_LIFECYCLE_CONSTRAINT_SUFFIX: &str = "status_lifecycle_shape";
/// Deterministic v10 Queue check suffix for job numeric domains.
pub const QUEUE_JOB_NUMERIC_CONSTRAINT_SUFFIX: &str = "numeric_domains";
/// Deterministic v10 Queue check suffix for job text domains.
pub const QUEUE_JOB_TEXT_CONSTRAINT_SUFFIX: &str = "text_domains";
/// Deterministic v10 Queue check suffix for job claim-token shape.
pub const QUEUE_JOB_CLAIM_TOKEN_CONSTRAINT_SUFFIX: &str = "claim_token_shape";
/// Deterministic v10 Queue check suffix for allowed dead-letter reasons.
pub const QUEUE_DEAD_LETTER_REASON_CONSTRAINT_SUFFIX: &str = "reason_allowed";
/// Deterministic v10 Queue check suffix for dead-letter numeric domains.
pub const QUEUE_DEAD_LETTER_NUMERIC_CONSTRAINT_SUFFIX: &str = "numeric_domains";
/// Deterministic v10 Queue check suffix for dead-letter text domains.
pub const QUEUE_DEAD_LETTER_TEXT_CONSTRAINT_SUFFIX: &str = "text_domains";
/// Deterministic v10 Queue check suffix for pause key/task agreement.
pub const QUEUE_PAUSE_KEY_TASK_CONSTRAINT_SUFFIX: &str = "key_task_match";
/// Deterministic v10 Queue check suffix for pause text domains.
pub const QUEUE_PAUSE_TEXT_CONSTRAINT_SUFFIX: &str = "text_domains";
/// Schema identifier for native queue jobs.
pub const QUEUE_JOB_SCHEMA: &str = "paranoid.queue.job";
/// Semantic contract identifier for native queue jobs.
pub const QUEUE_JOB_SEMANTICS_V1: &str = "paranoid.queue.job.v1";
/// Component identifier for native queue auxiliary state.
pub const QUEUE_AUXILIARY_COMPONENT: &str = "paranoid.queue.auxiliary";
/// Semantic contract identifier for native queue auxiliary state.
pub const QUEUE_AUXILIARY_SEMANTICS_V1: &str =
	"paranoid.queue.auxiliary.reconcile-dead-letter-pause.v1";
/// Schema identifier for active queue deduplication entries.
pub const QUEUE_ACTIVE_DEDUPE_SCHEMA: &str = "paranoid.queue.active-dedupe";
/// Schema identifier for queue dead-letter entries.
pub const QUEUE_DEAD_LETTER_SCHEMA: &str = "paranoid.queue.dead-letter";
/// Schema identifier for queue dead-letter original job snapshots.
pub const QUEUE_DEAD_LETTER_ORIGINAL_SCHEMA: &str = "paranoid.queue.dead-letter-original";
/// Schema identifier for queue pause markers.
pub const QUEUE_PAUSE_SCHEMA: &str = "paranoid.queue.pause";
/// Schema identifier for queue recovery settings.
pub const QUEUE_RECOVERY_SETTINGS_SCHEMA: &str = "paranoid.queue.recovery-settings";
/// Cron key used for queue cleanup coordination.
pub const QUEUE_CLEANUP_CRON_KEY: &str = "paranoid.queue.cleanup";

// ---------------------------------------------------------------------------
// Database core and executor operation labels
// ---------------------------------------------------------------------------

/// Operation label emitted when opening a pool connection.
pub const DB_CONNECT_LABEL: &str = "db.connect";
/// Operation label emitted when starting a transaction.
pub const DB_BEGIN_TRANSACTION_LABEL: &str = "db.begin_transaction";
/// Operation label emitted when committing a transaction.
pub const DB_TX_COMMIT_LABEL: &str = "db.tx.commit";
/// Operation label emitted for a pre-commit transaction state probe.
pub const DB_TX_COMMIT_PROBE_LABEL: &str = "db.tx.commit_probe";
/// Operation label emitted when rolling back a transaction.
pub const DB_TX_ROLLBACK_LABEL: &str = "db.tx.rollback";
/// Operation label emitted when discarding an interrupted statement on a transaction connection.
pub const DB_TX_DISCARD_INTERRUPTED_STATEMENT_LABEL: &str = "db.tx.discard_interrupted_statement";
/// Operation label emitted when committing a transaction after an abandoned state mutation.
pub const DB_TX_COMMIT_ABANDONED_STATE_MUTATION_LABEL: &str =
	"db.tx.commit_abandoned_state_mutation";
/// Operation label emitted when rolling back a transaction after an abandoned state mutation.
pub const DB_TX_ROLLBACK_ABANDONED_STATE_MUTATION_LABEL: &str =
	"db.tx.rollback_abandoned_state_mutation";
/// Operation label emitted when aborting a transaction after a fault hook rejects an operation.
pub const DB_TX_FAULT_ABORT_LABEL: &str = "db.tx.fault_abort";
/// Operation label emitted by portable simple-protocol queries.
pub const DB_PORTABLE_QUERY_LABEL: &str = "db.portable_query";

/// Operation label emitted by `Executor::execute` on Paranoid pools and transactions.
pub const DB_EXECUTOR_EXECUTE_LABEL: &str = "db.executor.execute";
/// Operation label emitted by `Executor::execute_many` on Paranoid pools and transactions.
pub const DB_EXECUTOR_EXECUTE_MANY_LABEL: &str = "db.executor.execute_many";
/// Operation label emitted by `Executor::fetch` on Paranoid pools and transactions.
pub const DB_EXECUTOR_FETCH_LABEL: &str = "db.executor.fetch";
/// Operation label emitted by `Executor::fetch_many` on Paranoid pools and transactions.
pub const DB_EXECUTOR_FETCH_MANY_LABEL: &str = "db.executor.fetch_many";
/// Operation label emitted by `Executor::fetch_all` on Paranoid pools and transactions.
pub const DB_EXECUTOR_FETCH_ALL_LABEL: &str = "db.executor.fetch_all";
/// Operation label emitted by `Executor::fetch_one` on Paranoid pools and transactions.
pub const DB_EXECUTOR_FETCH_ONE_LABEL: &str = "db.executor.fetch_one";
/// Operation label emitted by `Executor::fetch_optional` on Paranoid pools and transactions.
pub const DB_EXECUTOR_FETCH_OPTIONAL_LABEL: &str = "db.executor.fetch_optional";
/// Operation label emitted by `Executor::prepare_with` on Paranoid pools and transactions.
pub const DB_EXECUTOR_PREPARE_LABEL: &str = "db.executor.prepare";
/// Operation label emitted by `Executor::describe` on Paranoid pools and transactions.
pub const DB_EXECUTOR_DESCRIBE_LABEL: &str = "db.executor.describe";

// ---------------------------------------------------------------------------
// Installation, protocol, schema ledger, and runtime operation labels
// ---------------------------------------------------------------------------

/// Operation label emitted when acquiring the transaction-scoped installation advisory lock.
pub const DB_INSTALLATION_ACQUIRE_TRANSACTION_LOCK_LABEL: &str =
	"db.installation.acquire_transaction_lock";
/// Operation label emitted when activating a protocol definition.
pub const DB_PROTOCOL_ACTIVATE_LABEL: &str = "db.protocol.activate";
/// Operation label emitted when validating protocol columns and primary key.
pub const DB_PROTOCOL_VALIDATE_COLUMNS_AND_PRIMARY_KEY_LABEL: &str =
	"db.protocol.validate_columns_and_primary_key";
/// Operation label emitted when validating protocol table check constraints.
pub const DB_PROTOCOL_VALIDATE_CHECKS_LABEL: &str = "db.protocol.validate_checks";

/// Operation label emitted when creating the schema-ledger creation savepoint.
pub const SCHEMA_LEDGER_CREATE_SAVEPOINT_LABEL: &str = "db.schema_ledger.create_savepoint";
/// Operation label emitted when creating the schema-ledger table.
pub const SCHEMA_LEDGER_CREATE_TABLE_LABEL: &str = "db.schema_ledger.create_table";
/// Operation label emitted when releasing the schema-ledger creation savepoint.
pub const SCHEMA_LEDGER_RELEASE_SAVEPOINT_LABEL: &str = "db.schema_ledger.release_savepoint";
/// Operation label emitted when rolling back to the schema-ledger creation savepoint.
pub const SCHEMA_LEDGER_ROLLBACK_SAVEPOINT_LABEL: &str = "db.schema_ledger.rollback_savepoint";
/// Operation label emitted when validating schema-ledger columns.
pub const SCHEMA_LEDGER_VALIDATE_COLUMNS_LABEL: &str = "db.schema_ledger.validate_columns";
/// Operation label emitted when validating the schema-ledger primary key.
pub const SCHEMA_LEDGER_VALIDATE_PRIMARY_KEY_LABEL: &str = "db.schema_ledger.validate_primary_key";
/// Operation label emitted when validating schema-ledger check constraints.
pub const SCHEMA_LEDGER_VALIDATE_CHECK_CONSTRAINTS_LABEL: &str =
	"db.schema_ledger.validate_check_constraints";
/// Operation label emitted when claiming a component version in the schema ledger.
pub const SCHEMA_LEDGER_CLAIM_COMPONENT_VERSION_LABEL: &str =
	"db.schema_ledger.claim_component_version";
/// Operation label emitted when locking a component version in the schema ledger.
pub const SCHEMA_LEDGER_LOCK_COMPONENT_VERSION_LABEL: &str =
	"db.schema_ledger.lock_component_version";
/// Operation label emitted when recording a component version in the schema ledger.
pub const SCHEMA_LEDGER_RECORD_COMPONENT_VERSION_LABEL: &str =
	"db.schema_ledger.record_component_version";
/// Operation label emitted when updating a component version in the schema ledger.
pub const SCHEMA_LEDGER_UPDATE_COMPONENT_VERSION_LABEL: &str =
	"db.schema_ledger.update_component_version";
/// Operation label emitted when fetching a component version from the schema ledger.
pub const SCHEMA_LEDGER_FETCH_COMPONENT_VERSION_LABEL: &str =
	"db.schema_ledger.fetch_component_version";
/// Operation label emitted when fetching all rows from the schema ledger.
pub const SCHEMA_LEDGER_FETCH_ALL_ROWS_LABEL: &str = "db.schema_ledger.fetch_all_rows";

/// Transaction label emitted when migrating a component ledger entry.
pub const DB_COMPONENT_LEDGER_MIGRATE_LABEL: &str = "db.component_ledger.migrate";
/// Transaction label emitted when validating a component ledger entry.
pub const DB_COMPONENT_LEDGER_VALIDATE_LABEL: &str = "db.component_ledger.validate";
/// Transaction label emitted when fetching a component ledger entry.
pub const DB_COMPONENT_LEDGER_FETCH_LABEL: &str = "db.component_ledger.fetch";

/// Operation label emitted when executing a fresh component schema install statement.
pub const COMPONENT_SCHEMA_EXECUTE_FRESH_INSTALL_STATEMENT_LABEL: &str =
	"db.component_schema.execute_fresh_install_statement";
/// Operation label emitted when executing a component schema upgrade statement.
pub const COMPONENT_SCHEMA_EXECUTE_UPGRADE_STATEMENT_LABEL: &str =
	"db.component_schema.execute_upgrade_statement";
/// Operation label emitted when executing a component schema validation check.
pub const COMPONENT_SCHEMA_EXECUTE_VALIDATION_CHECK_LABEL: &str =
	"db.component_schema.execute_validation_check";

/// Operation label emitted when creating a native installation schema.
pub const DB_NATIVE_INSTALLATION_CREATE_SCHEMA_LABEL: &str = "db.native_installation.create_schema";
/// Transaction label emitted when creating a fresh native installation.
pub const DB_NATIVE_INSTALLATION_CREATE_FRESH_LABEL: &str = "db.native_installation.create_fresh";
/// Transaction label emitted when opening a recorded native installation.
pub const DB_NATIVE_INSTALLATION_OPEN_RECORDED_LABEL: &str = "db.native_installation.open_recorded";
/// Transaction label emitted when inspecting a native installation.
pub const DB_NATIVE_INSTALLATION_INSPECT_LABEL: &str = "db.native_installation.inspect";
/// Operation label emitted when creating an initial document index during installation.
pub const DB_NATIVE_INSTALLATION_CREATE_DOCUMENT_INDEX_LABEL: &str =
	"db.native_installation.create_document_index";
/// Operation label emitted when reading the PostgreSQL database encoding during v10 import.
pub const DB_NATIVE_INSTALLATION_READ_DATABASE_ENCODING_LABEL: &str =
	"db.native_installation.read_database_encoding";
/// Transaction label emitted when preparing an imported v10 installation.
pub const DB_NATIVE_INSTALLATION_PREPARE_IMPORTED_LABEL: &str =
	"db.native_installation.prepare_imported";
/// Transaction label emitted when discovering a recorded v10 source descriptor.
pub const DB_NATIVE_INSTALLATION_DISCOVER_RECORDED_SOURCE_DESCRIPTOR_LABEL: &str =
	"db.native_installation.discover_recorded_source_descriptor";
/// Transaction label emitted when opening a recorded imported installation.
pub const DB_NATIVE_INSTALLATION_OPEN_RECORDED_IMPORTED_LABEL: &str =
	"db.native_installation.open_recorded_imported";
/// Operation label emitted when reading a candidate page for v10 source binding.
pub const DB_V10_SOURCE_BINDING_READ_CANDIDATE_PAGE_LABEL: &str =
	"db.v10_source_binding.read_candidate_page";
/// Operation label emitted when checking emptiness of all v10 source data tables.
pub const DB_V10_SOURCE_BINDING_READ_DATA_EMPTINESS_LABEL: &str =
	"db.v10_source_binding.read_data_emptiness";
/// Operation label emitted when dropping a retired v10 source table.
pub const DB_V10_SOURCE_DROP_TABLE_LABEL: &str = "db.v10_source.drop_table";
/// Operation label emitted when pinning shared source-gate metadata.
pub const DB_NATIVE_SOURCE_GATE_PIN_SHARED_LABEL: &str = "db.native_source_gate.pin_shared";
/// Operation label emitted when creating the v10 source-pin savepoint.
pub const DB_NATIVE_SOURCE_GATE_PIN_SAVEPOINT_CREATE_LABEL: &str =
	"db.native_source_gate.pin_savepoint_create";
/// Operation label emitted when rolling back the v10 source-pin savepoint.
pub const DB_NATIVE_SOURCE_GATE_PIN_SAVEPOINT_ROLLBACK_LABEL: &str =
	"db.native_source_gate.pin_savepoint_rollback";
/// Operation label emitted when releasing the v10 source-pin savepoint.
pub const DB_NATIVE_SOURCE_GATE_PIN_SAVEPOINT_RELEASE_LABEL: &str =
	"db.native_source_gate.pin_savepoint_release";
/// Operation label emitted when taking an exclusive v10 source-gate lock for retirement.
pub const DB_NATIVE_SOURCE_GATE_LOCK_RETIREMENT_LABEL: &str =
	"db.native_source_gate.lock_retirement";
/// Transaction label emitted when retiring v10 source writers.
pub const DB_NATIVE_SOURCE_GATE_RETIRE_SOURCE_WRITERS_LABEL: &str =
	"db.native_source_gate.retire_source_writers";
/// Transaction label emitted when retiring v10 source data.
pub const DB_NATIVE_SOURCE_GATE_RETIRE_SOURCE_DATA_LABEL: &str =
	"db.native_source_gate.retire_source_data";
/// Transaction label emitted when preparing native runtime v10 source adapters.
pub const DB_NATIVE_RUNTIME_PREPARE_STORAGE_LABEL: &str = "db.native_runtime.prepare_storage";
/// Transaction label emitted when observing a live lease holder.
pub const DB_OBSERVER_FETCH_LIVE_LEASE_HOLDER_LABEL: &str = "db.observer.fetch_live_lease_holder";

/// Transaction label emitted when admitting an application into a native runtime.
pub const DB_NATIVE_RUNTIME_ADMIT_APP_LABEL: &str = "db.native_runtime.admit_app";
/// Transaction label emitted when registering runtime participation.
pub const DB_NATIVE_PARTICIPATION_REGISTER_LABEL: &str = "db.native_participation.register";
/// Transaction label emitted when renewing runtime participation.
pub const DB_NATIVE_PARTICIPATION_RENEW_LABEL: &str = "db.native_participation.renew";
/// Transaction label emitted when unregistering runtime participation.
pub const DB_NATIVE_PARTICIPATION_UNREGISTER_LABEL: &str = "db.native_participation.unregister";
/// Operation label emitted when finishing runtime participation.
pub const DB_NATIVE_PARTICIPATION_FINISH_LABEL: &str = "db.native_participation.finish";
/// Transaction label emitted when installing a selection index.
pub const DB_INSTALL_SELECTION_INDEX_LABEL: &str = "db.install_selection_index";
/// Transaction label emitted when checking whether a selection index is installed.
pub const DB_CHECK_SELECTION_INDEX_LABEL: &str = "db.check_selection_index";
/// Operation label emitted when inspecting a selection index in PostgreSQL catalogs.
pub const DB_INSPECT_SELECTION_INDEX_LABEL: &str = "db.inspect_selection_index";
/// Operation label emitted when dropping an abandoned invalid selection index concurrently.
pub const DB_DROP_INVALID_SELECTION_INDEX_LABEL: &str = "db.drop_invalid_selection_index";
/// Operation label emitted when dropping a retired or unused companion selection index concurrently.
pub const DB_DROP_RETIRED_SELECTION_INDEX_LABEL: &str = "db.drop_retired_selection_index";
/// Operation label emitted when checking a selection index catalog predicate.
pub const DB_CHECK_SELECTION_INDEX_PREDICATE_LABEL: &str = "db.check_selection_index_predicate";
/// Operation label emitted when creating a selection index concurrently.
pub const DB_CREATE_SELECTION_INDEX_CONCURRENTLY_LABEL: &str =
	"db.create_selection_index_concurrently";
/// Operation label emitted when configuring a selection index migration.
pub const DB_CONFIGURE_INDEX_MIGRATION_LABEL: &str = "db.configure_index_migration";

// ---------------------------------------------------------------------------
// State storage operation labels
// ---------------------------------------------------------------------------

/// Operation label emitted when creating a fresh native record storage table.
pub const DB_STATE_STORAGE_CREATE_FRESH_LABEL: &str = "db.state_storage.create_fresh";
/// Operation label emitted when validating a native record storage table.
pub const DB_STATE_STORAGE_VALIDATE_TABLE_LABEL: &str = "db.state_storage.validate_table";
/// Operation label emitted when validating native record storage columns.
pub const DB_STATE_STORAGE_VALIDATE_COLUMNS_LABEL: &str = "db.state_storage.validate_columns";
/// Operation label emitted when validating native record storage primary identity.
pub const DB_STATE_STORAGE_VALIDATE_IDENTITY_LABEL: &str = "db.state_storage.validate_identity";
/// Operation label emitted when validating native record storage check constraints.
pub const DB_STATE_STORAGE_VALIDATE_CHECKS_LABEL: &str = "db.state_storage.validate_checks";
/// Operation label emitted when reading pinned shared control state.
pub const DB_STATE_STORAGE_CONTROL_READ_PINNED_SHARED_LABEL: &str =
	"db.state_storage.control.read_pinned_shared";
/// Operation label emitted when reading pinned exclusive control state.
pub const DB_STATE_STORAGE_CONTROL_READ_PINNED_EXCLUSIVE_LABEL: &str =
	"db.state_storage.control.read_pinned_exclusive";
/// Operation label emitted when locking exclusive control state.
pub const DB_STATE_STORAGE_CONTROL_LOCK_EXCLUSIVE_LABEL: &str =
	"db.state_storage.control.lock_exclusive";
/// Operation label emitted when locking progress control state.
pub const DB_STATE_STORAGE_CONTROL_LOCK_PROGRESS_LABEL: &str =
	"db.state_storage.control.lock_progress";
/// Operation label emitted when reading pinned shared control state alongside a point record.
pub const DB_STATE_STORAGE_CONTROL_READ_PINNED_SHARED_WITH_POINT_LABEL: &str =
	"db.state_storage.control.read_pinned_shared_with_point";
/// Operation label emitted when reading a native point record.
pub const DB_STATE_STORAGE_READ_POINT_LABEL: &str = "db.state_storage.read_point";
/// Operation label emitted when reading a locked native point record.
pub const DB_STATE_STORAGE_READ_LOCKED_POINT_LABEL: &str = "db.state_storage.read_locked_point";
/// Operation label emitted when locking a native point record.
pub const DB_STATE_STORAGE_LOCK_POINT_LABEL: &str = "db.state_storage.lock_point";
/// Operation label emitted when observing database time from state storage.
pub const DB_STATE_STORAGE_OBSERVE_TIME_LABEL: &str = "db.state_storage.observe_time";
/// Operation label emitted when reserving a native point record.
pub const DB_STATE_STORAGE_RESERVE_POINT_LABEL: &str = "db.state_storage.reserve_point";
/// Operation label emitted when writing a native point record.
pub const DB_STATE_STORAGE_WRITE_POINT_LABEL: &str = "db.state_storage.write_point";
/// Operation label emitted when updating point metadata.
pub const DB_STATE_STORAGE_UPDATE_METADATA_LABEL: &str = "db.state_storage.update_metadata";
/// Operation label emitted when deleting a native point record.
pub const DB_STATE_STORAGE_DELETE_POINT_LABEL: &str = "db.state_storage.delete_point";
/// Operation label emitted when cleaning up an unused point reservation.
pub const DB_STATE_STORAGE_CLEANUP_RESERVATION_LABEL: &str = "db.state_storage.cleanup_reservation";
/// Operation label emitted when reading a native point header.
pub const DB_STATE_STORAGE_READ_POINT_HEADER_LABEL: &str = "db.state_storage.read_point_header";
/// Operation label emitted when locking a native point header.
pub const DB_STATE_STORAGE_LOCK_POINT_HEADER_LABEL: &str = "db.state_storage.lock_point_header";
/// Operation label emitted when reading a source point header.
pub const DB_STATE_STORAGE_SOURCE_POINT_READ_HEADER_LABEL: &str =
	"db.state_storage.source_point.read_header";
/// Operation label emitted when reading a relocating point header.
pub const DB_STATE_STORAGE_RELOCATING_POINT_READ_HEADER_LABEL: &str =
	"db.state_storage.relocating_point.read_header";
/// Operation label emitted when reading a page of records.
pub const DB_STATE_STORAGE_READ_PAGE_LABEL: &str = "db.state_storage.read_page";
/// Operation label emitted when reading a verification page of records.
pub const DB_STATE_STORAGE_READ_VERIFICATION_PAGE_LABEL: &str =
	"db.state_storage.read_verification_page";
/// Operation label emitted when reading the maximum valued key.
pub const DB_STATE_STORAGE_READ_MAXIMUM_VALUED_KEY_LABEL: &str =
	"db.state_storage.read_maximum_valued_key";
/// Operation label emitted when scanning conversion keys.
pub const DB_STATE_STORAGE_READ_CONVERSION_KEYS_LABEL: &str =
	"db.state_storage.read_conversion_keys";
/// Operation label emitted when reading multiple records.
pub const DB_STATE_STORAGE_READ_RECORD_MANY_LABEL: &str = "db.state_storage.read_record_many";
/// Operation label emitted when writing a batch of converted records.
pub const DB_STATE_STORAGE_WRITE_RECORD_BATCH_LABEL: &str = "db.state_storage.write_record_batch";
/// Operation label emitted when acquiring native records for a batch write.
pub const DB_STATE_STORAGE_RECORD_MANY_ACQUIRE_NATIVE_LABEL: &str =
	"db.state_storage.record_many.acquire_native";
/// Operation label emitted when acquiring source records for a batch write.
pub const DB_STATE_STORAGE_RECORD_MANY_ACQUIRE_SOURCE_LABEL: &str =
	"db.state_storage.record_many.acquire_source";
/// Operation label emitted when applying a batch write.
pub const DB_STATE_STORAGE_RECORD_MANY_APPLY_LABEL: &str = "db.state_storage.record_many.apply";
/// Operation label emitted when cleaning up batch-write reservations.
pub const DB_STATE_STORAGE_RECORD_MANY_CLEANUP_LABEL: &str = "db.state_storage.record_many.cleanup";
/// Operation label emitted when creating a grouped attempt boundary.
pub const DB_STATE_STORAGE_GROUP_ATTEMPT_CREATE_LABEL: &str =
	"db.state_storage.group_attempt.create";
/// Operation label emitted when restoring and releasing a grouped attempt boundary.
pub const DB_STATE_STORAGE_GROUP_ATTEMPT_RESTORE_AND_RELEASE_LABEL: &str =
	"db.state_storage.group_attempt.restore_and_release";
/// Operation label emitted when releasing a grouped attempt boundary.
pub const DB_STATE_STORAGE_GROUP_ATTEMPT_RELEASE_LABEL: &str =
	"db.state_storage.group_attempt.release";
/// Operation label emitted when creating a record-expiry index.
pub const DB_STATE_STORAGE_CREATE_RECORD_EXPIRY_INDEX_LABEL: &str =
	"db.state_storage.create_record_expiry_index";
/// Operation label emitted when reading raw KV key headers.
pub const DB_STATE_STORAGE_READ_KEY_HEADERS_LABEL: &str = "db.state_storage.read_key_headers";
/// Operation label emitted when reading a raw KV value page.
pub const DB_STATE_STORAGE_READ_RAW_VALUE_PAGE_LABEL: &str = "db.state_storage.read_raw_value_page";
/// Operation label emitted when reading multiple raw KV rows.
pub const DB_STATE_STORAGE_READ_RAW_MANY_LABEL: &str = "db.state_storage.read_raw_many";
/// Operation label emitted when counting live raw KV rows.
pub const DB_STATE_STORAGE_COUNT_RAW_LIVE_LABEL: &str = "db.state_storage.count_raw_live";
/// Operation label emitted when reading a raw KV key page.
pub const DB_STATE_STORAGE_RAW_PAGE_READ_RAW_KEY_PAGE_LABEL: &str =
	"db.state_storage.raw_page.read_raw_key_page";
/// Operation label emitted when discovering candidates for raw KV deletion.
pub const DB_STATE_STORAGE_RAW_DELETE_DISCOVER_LABEL: &str = "db.state_storage.raw_delete.discover";
/// Operation label emitted when acquiring native rows for raw KV deletion.
pub const DB_STATE_STORAGE_RAW_DELETE_ACQUIRE_NATIVE_LABEL: &str =
	"db.state_storage.raw_delete.acquire_native";
/// Operation label emitted when acquiring source rows for raw KV deletion.
pub const DB_STATE_STORAGE_RAW_DELETE_ACQUIRE_SOURCE_LABEL: &str =
	"db.state_storage.raw_delete.acquire_source";
/// Operation label emitted when applying raw KV deletions.
pub const DB_STATE_STORAGE_RAW_DELETE_APPLY_LABEL: &str = "db.state_storage.raw_delete.apply";
/// Operation label emitted when acquiring native rows for raw namespace deletion.
pub const DB_STATE_STORAGE_RAW_NAMESPACE_ACQUIRE_NATIVE_LABEL: &str =
	"db.state_storage.raw_namespace.acquire_native";
/// Operation label emitted when acquiring source rows for raw namespace deletion.
pub const DB_STATE_STORAGE_RAW_NAMESPACE_ACQUIRE_SOURCE_LABEL: &str =
	"db.state_storage.raw_namespace.acquire_source";
/// Operation label emitted when collecting raw namespace deletion candidates.
pub const DB_STATE_STORAGE_RAW_NAMESPACE_COLLECT_LABEL: &str =
	"db.state_storage.raw_namespace.collect";
/// Operation label emitted when applying a raw KV slot acquisition.
pub const DB_STATE_STORAGE_RAW_SLOT_APPLY_LABEL: &str = "db.state_storage.raw_slot.apply";
/// Operation label emitted when reading raw KV slot advisory state.
pub const DB_STATE_STORAGE_RAW_SLOT_ADVISORY_LABEL: &str = "db.state_storage.raw_slot.advisory";
/// Operation label emitted when probing a v10 source row during raw KV slot acquisition.
pub const DB_STATE_STORAGE_RAW_SLOT_PROBE_SOURCE_LABEL: &str =
	"db.state_storage.raw_slot.probe_source";
/// Operation label emitted when acquiring native rows for raw KV slot relocation.
pub const DB_STATE_STORAGE_RAW_SLOT_ACQUIRE_NATIVE_SET_LABEL: &str =
	"db.state_storage.raw_slot.acquire_native_set";
/// Operation label emitted when acquiring a source candidate for raw KV slot relocation.
pub const DB_STATE_STORAGE_RAW_SLOT_ACQUIRE_SOURCE_CANDIDATE_LABEL: &str =
	"db.state_storage.raw_slot.acquire_source_candidate";
/// Operation label emitted when locking a native raw KV slot candidate.
pub const DB_STATE_STORAGE_RAW_SLOT_LOCK_NATIVE_CANDIDATE_LABEL: &str =
	"db.state_storage.raw_slot.lock_native_candidate";
/// Operation label emitted when locking a source raw KV slot candidate.
pub const DB_STATE_STORAGE_RAW_SLOT_LOCK_SOURCE_CANDIDATE_LABEL: &str =
	"db.state_storage.raw_slot.lock_source_candidate";
/// Operation label emitted when seeding native raw KV slots.
pub const DB_STATE_STORAGE_RAW_SLOT_SEED_NATIVE_LABEL: &str =
	"db.state_storage.raw_slot.seed_native";
/// Operation label emitted when observing a raw KV slot seed subset.
pub const DB_STATE_STORAGE_RAW_SLOT_OBSERVE_SEED_SUBSET_LABEL: &str =
	"db.state_storage.raw_slot.observe_seed_subset";
/// Operation label emitted when seeding source raw KV slots.
pub const DB_STATE_STORAGE_RAW_SLOT_SEED_SOURCE_LABEL: &str =
	"db.state_storage.raw_slot.seed_source";
/// Operation label emitted when acquiring a document record slot.
pub const DB_STATE_STORAGE_RECORD_SLOT_ACQUIRE_LABEL: &str = "db.state_storage.record_slot.acquire";
/// Operation label emitted when selecting a document record slot.
pub const DB_STATE_STORAGE_RECORD_SLOT_SELECT_LABEL: &str = "db.state_storage.record_slot.select";
/// Operation label emitted when cleaning up a document record slot.
pub const DB_STATE_STORAGE_RECORD_SLOT_CLEANUP_LABEL: &str = "db.state_storage.record_slot.cleanup";
/// Operation label emitted when inspecting a document selection index.
pub const DB_STATE_STORAGE_DOCUMENT_INDEX_INSPECT_LABEL: &str =
	"db.state_storage.document_index.inspect";
/// Operation label emitted when creating a document selection index.
pub const DB_STATE_STORAGE_DOCUMENT_INDEX_CREATE_LABEL: &str =
	"db.state_storage.document_index.create";
/// Operation label emitted when selecting documents by index.
pub const DB_STATE_STORAGE_DOCUMENT_SELECTION_SELECT_LABEL: &str =
	"db.state_storage.document_selection.select";
/// Operation label emitted when locking a v10 source row during relocation.
pub const DB_STATE_STORAGE_RELOCATING_POINT_LOCK_SOURCE_LABEL: &str =
	"db.state_storage.relocating_point.lock_source";
/// Operation label emitted when deleting a v10 source row during relocation.
pub const DB_STATE_STORAGE_RELOCATING_POINT_DELETE_SOURCE_LABEL: &str =
	"db.state_storage.relocating_point.delete_source";
/// Operation label emitted when relocating v10 source metadata.
pub const DB_STATE_STORAGE_RELOCATING_POINT_RELOCATE_METADATA_LABEL: &str =
	"db.state_storage.relocating_point.relocate_metadata";
/// Operation label emitted when selecting due queue jobs.
pub const DB_STATE_STORAGE_SELECT_DUE_QUEUE_JOBS_LABEL: &str =
	"db.state_storage.select_due_queue_jobs";
/// Operation label emitted when selecting running queue jobs.
pub const DB_STATE_STORAGE_SELECT_RUNNING_QUEUE_JOBS_LABEL: &str =
	"db.state_storage.select_running_queue_jobs";
/// Operation label emitted when selecting running queue jobs by worker owner.
pub const DB_STATE_STORAGE_SELECT_RUNNING_QUEUE_JOBS_BY_OWNER_LABEL: &str =
	"db.state_storage.select_running_queue_jobs_by_owner";
/// Operation label emitted when selecting finished queue jobs.
pub const DB_STATE_STORAGE_SELECT_FINISHED_QUEUE_JOBS_LABEL: &str =
	"db.state_storage.select_finished_queue_jobs";
/// Operation label emitted when selecting expired queue dead letters.
pub const DB_STATE_STORAGE_SELECT_EXPIRED_QUEUE_DEAD_LETTERS_LABEL: &str =
	"db.state_storage.select_expired_queue_dead_letters";
/// Operation label emitted when listing queue jobs.
pub const DB_STATE_STORAGE_LIST_QUEUE_JOBS_LABEL: &str = "db.state_storage.list_queue_jobs";
/// Operation label emitted when creating the queue selection index.
pub const DB_STATE_STORAGE_CREATE_QUEUE_SELECTION_INDEX_LABEL: &str =
	"db.state_storage.create_queue_selection_index";
/// Operation label emitted when validating the queue selection index.
pub const DB_STATE_STORAGE_VALIDATE_QUEUE_SELECTION_INDEX_LABEL: &str =
	"db.state_storage.validate_queue_selection_index";

// ---------------------------------------------------------------------------
// Upgrade operation and transaction labels
// ---------------------------------------------------------------------------

/// Transaction label emitted when requesting upgrade work.
pub const DB_NATIVE_UPGRADE_REQUESTS_REQUEST_WORK_LABEL: &str =
	"db.native_upgrade_requests.request_work";
/// Transaction label emitted when reading pending upgrade work.
pub const DB_NATIVE_UPGRADE_REQUESTS_READ_PENDING_WORK_LABEL: &str =
	"db.native_upgrade_requests.read_pending_work";
/// Transaction label emitted when reading pending upgrade recovery observations.
pub const DB_NATIVE_UPGRADE_REQUESTS_READ_PENDING_WORK_RECOVERY_OBSERVATION_LABEL: &str =
	"db.native_upgrade_requests.read_pending_work_recovery_observation";
/// Transaction label emitted when reading an upgrade slot.
pub const DB_NATIVE_UPGRADE_REQUESTS_READ_UPGRADE_SLOT_LABEL: &str =
	"db.native_upgrade_requests.read_upgrade_slot";
/// Transaction label emitted when recovering upgrade creation state.
pub const DB_NATIVE_UPGRADE_REQUESTS_RECOVER_CREATION_LABEL: &str =
	"db.native_upgrade_requests.recover_creation";
/// Transaction label emitted when canceling pending upgrade work.
pub const DB_NATIVE_UPGRADE_REQUESTS_CANCEL_PENDING_WORK_LABEL: &str =
	"db.native_upgrade_requests.cancel_pending_work";
/// Transaction label emitted when converting a batch of documents during an upgrade.
pub const DB_NATIVE_UPGRADE_REQUESTS_CONVERT_DOCUMENT_BATCH_LABEL: &str =
	"db.native_upgrade_requests.convert_document_batch";
/// Transaction label emitted when verifying a batch of documents during an upgrade.
pub const DB_NATIVE_UPGRADE_REQUESTS_VERIFY_DOCUMENT_BATCH_LABEL: &str =
	"db.native_upgrade_requests.verify_document_batch";
/// Transaction label emitted when converting a batch of payloads during an upgrade.
pub const DB_NATIVE_UPGRADE_REQUESTS_CONVERT_PAYLOAD_BATCH_LABEL: &str =
	"db.native_upgrade_requests.convert_payload_batch";
/// Transaction label emitted when converting a batch of v10 raw KV rows during an upgrade.
pub const DB_NATIVE_UPGRADE_REQUESTS_CONVERT_SOURCE_RAW_BATCH_LABEL: &str =
	"db.native_upgrade_requests.convert_source_raw_batch";
/// Transaction label emitted when converting a batch of v10 fleet rows during an upgrade.
pub const DB_NATIVE_UPGRADE_REQUESTS_CONVERT_SOURCE_FLEET_BATCH_LABEL: &str =
	"db.native_upgrade_requests.convert_source_fleet_batch";
/// Transaction label emitted when converting a batch of v10 lease rows during an upgrade.
pub const DB_NATIVE_UPGRADE_REQUESTS_CONVERT_SOURCE_LEASE_BATCH_LABEL: &str =
	"db.native_upgrade_requests.convert_source_lease_batch";
/// Transaction label emitted when converting a batch of queue jobs during an upgrade.
pub const DB_NATIVE_UPGRADE_REQUESTS_CONVERT_QUEUE_JOB_BATCH_LABEL: &str =
	"db.native_upgrade_requests.convert_queue_job_batch";
/// Transaction label emitted when converting a batch of v10 source queue jobs during an upgrade.
pub const DB_NATIVE_UPGRADE_REQUESTS_CONVERT_SOURCE_QUEUE_BATCH_LABEL: &str =
	"db.native_upgrade_requests.convert_source_queue_batch";
/// Transaction label emitted when inspecting and fencing upgrade participants.
pub const DB_NATIVE_UPGRADE_PARTICIPANTS_INSPECT_AND_FENCE_LABEL: &str =
	"db.native_upgrade_participants.inspect_and_fence";
/// Operation label emitted when finishing an upgrade participant check.
pub const DB_NATIVE_UPGRADE_PARTICIPANTS_FINISH_LABEL: &str =
	"db.native_upgrade_participants.finish";
/// Transaction label emitted when completing an upgrade target.
pub const DB_NATIVE_UPGRADE_PARTICIPANTS_COMPLETE_TARGET_LABEL: &str =
	"db.native_upgrade_participants.complete_target";
/// Transaction label emitted when promoting a document scope writer.
pub const DB_NATIVE_UPGRADE_PARTICIPANTS_PROMOTE_DOCUMENT_WRITER_LABEL: &str =
	"db.native_upgrade_participants.promote_document_writer";
/// Transaction label emitted when promoting a payload scope writer.
pub const DB_NATIVE_UPGRADE_PARTICIPANTS_PROMOTE_PAYLOAD_WRITER_LABEL: &str =
	"db.native_upgrade_participants.promote_payload_writer";
/// Transaction label emitted when registering a document selection index.
pub const DB_NATIVE_UPGRADE_PARTICIPANTS_REGISTER_DOCUMENT_INDEX_LABEL: &str =
	"db.native_upgrade_participants.register_document_index";
/// Transaction label emitted when publishing document selection index readiness.
pub const DB_NATIVE_UPGRADE_PARTICIPANTS_PUBLISH_DOCUMENT_READY_LABEL: &str =
	"db.native_upgrade_participants.publish_document_ready";
/// Transaction label emitted when promoting the queue job writer.
pub const DB_NATIVE_UPGRADE_PARTICIPANTS_PROMOTE_QUEUE_JOB_WRITER_LABEL: &str =
	"db.native_upgrade_participants.promote_queue_job_writer";
/// Transaction label emitted when finalizing queue job readers.
pub const DB_NATIVE_UPGRADE_PARTICIPANTS_FINALIZE_QUEUE_JOB_READERS_LABEL: &str =
	"db.native_upgrade_participants.finalize_queue_job_readers";
/// Transaction label emitted when installing an additive scope.
pub const DB_NATIVE_UPGRADE_PARTICIPANTS_INSTALL_ADDITIVE_SCOPE_LABEL: &str =
	"db.native_upgrade_participants.install_additive_scope";
/// Transaction label emitted when installing declared scopes.
pub const DB_NATIVE_UPGRADE_PARTICIPANTS_INSTALL_DECLARED_SCOPES_LABEL: &str =
	"db.native_upgrade_participants.install_declared_scopes";
/// Transaction label emitted when finding absent declared scopes.
pub const DB_NATIVE_UPGRADE_PARTICIPANTS_FIND_ABSENT_DECLARED_SCOPES_LABEL: &str =
	"db.native_upgrade_participants.find_absent_declared_scopes";
/// Transaction label emitted when finalizing a scope reader upgrade.
pub const DB_NATIVE_UPGRADE_PARTICIPANTS_FINALIZE_SCOPE_LABEL: &str =
	"db.native_upgrade_participants.finalize_scope";

// ---------------------------------------------------------------------------
// KV and Document operation and transaction labels
// ---------------------------------------------------------------------------

/// Transaction label emitted when reading raw KV bytes from the core store.
pub const KV_NATIVE_STORE_GET_BYTES_LABEL: &str = "kv.native_store.get_bytes";
/// Transaction label emitted when reading raw KV lifetime from the core store.
pub const KV_NATIVE_STORE_LIFETIME_LABEL: &str = "kv.native_store.lifetime";
/// Transaction label emitted when reading a raw KV observation from the core store.
pub const KV_NATIVE_STORE_GET_BYTES_OBSERVATION_LABEL: &str =
	"kv.native_store.get_bytes_observation";
/// Transaction label emitted when reading a locked raw KV observation from the core store.
pub const KV_NATIVE_STORE_GET_BYTES_OBSERVATION_WITH_LOCK_LABEL: &str =
	"kv.native_store.get_bytes_observation_with_lock";
/// Transaction label emitted when checking raw KV existence in the core store.
pub const KV_NATIVE_STORE_EXISTS_LABEL: &str = "kv.native_store.exists";
/// Operation label emitted when writing raw KV bytes.
pub const KV_NATIVE_STORE_SET_BYTES_LABEL: &str = "kv.native_store.set_bytes";
/// Transaction label emitted when conditionally inserting raw KV bytes in the core store.
pub const KV_NATIVE_STORE_SET_BYTES_IF_ABSENT_LABEL: &str = "kv.native_store.set_bytes_if_absent";
/// Transaction label emitted when deleting a raw KV entry from the core store.
pub const KV_NATIVE_STORE_DELETE_LABEL: &str = "kv.native_store.delete";
/// Transaction label emitted when deleting a live raw KV entry from the core store.
pub const KV_NATIVE_STORE_DELETE_LIVE_LABEL: &str = "kv.native_store.delete_live";
/// Transaction label emitted when mutating a raw KV entry in the core store.
pub const KV_NATIVE_STORE_MUTATE_LABEL: &str = "kv.native_store.mutate";
/// Transaction label emitted when mutating a live raw KV entry in the core store.
pub const KV_NATIVE_STORE_MUTATE_LIVE_LABEL: &str = "kv.native_store.mutate_live";
/// Transaction label emitted when mutating or initializing a raw KV entry in the core store.
pub const KV_NATIVE_STORE_MUTATE_LIVE_OR_INIT_LABEL: &str = "kv.native_store.mutate_live_or_init";
/// Transaction label emitted when touching a raw KV entry in the core store.
pub const KV_NATIVE_STORE_TOUCH_LABEL: &str = "kv.native_store.touch";
/// Transaction label emitted when updating a raw KV TTL in the core store.
pub const KV_NATIVE_STORE_SET_TTL_LABEL: &str = "kv.native_store.set_ttl";
/// Transaction label emitted when expiring a raw KV entry in the core store.
pub const KV_NATIVE_STORE_EXPIRE_LABEL: &str = "kv.native_store.expire";
/// Transaction label emitted when reading multiple raw KV entries from the core store.
pub const KV_NATIVE_STORE_GET_MANY_LABEL: &str = "kv.native_store.get_many";
/// Transaction label emitted when writing multiple raw KV entries in the core store.
pub const KV_NATIVE_STORE_SET_MANY_LABEL: &str = "kv.native_store.set_many";
/// Transaction label emitted when reading a page of raw KV entries from the core store.
pub const KV_NATIVE_STORE_READ_PAGE_LABEL: &str = "kv.native_store.read_page";
/// Transaction label emitted when reading raw KV keys from the core store.
pub const KV_NATIVE_STORE_READ_KEYS_LABEL: &str = "kv.native_store.read_keys";
/// Transaction label emitted when counting live raw KV entries in the core store.
pub const KV_NATIVE_STORE_COUNT_LIVE_LABEL: &str = "kv.native_store.count_live";
/// Transaction label emitted when deleting a batch of raw KV entries from the core store.
pub const KV_NATIVE_STORE_DELETE_BATCH_LABEL: &str = "kv.native_store.delete_batch";
/// Transaction label emitted when atomically deleting a raw KV selection from the core store.
pub const KV_NATIVE_STORE_DELETE_SELECTION_ATOMICALLY_LABEL: &str =
	"kv.native_store.delete_selection_atomically";
/// Transaction label emitted when acquiring a raw KV slot in the core store.
pub const KV_NATIVE_STORE_ACQUIRE_SLOT_LABEL: &str = "kv.native_store.acquire_slot";

/// Transaction label emitted when reading raw KV bytes from a scope.
pub const KV_NATIVE_SCOPE_GET_BYTES_LABEL: &str = "kv.native_scope.get_bytes";
/// Transaction label emitted when reading raw KV lifetime from a scope.
pub const KV_NATIVE_SCOPE_LIFETIME_LABEL: &str = "kv.native_scope.lifetime";
/// Transaction label emitted when reading a raw KV observation from a scope.
pub const KV_NATIVE_SCOPE_GET_BYTES_OBSERVATION_LABEL: &str =
	"kv.native_scope.get_bytes_observation";
/// Transaction label emitted when reading a locked raw KV observation from a scope.
pub const KV_NATIVE_SCOPE_GET_BYTES_OBSERVATION_WITH_LOCK_LABEL: &str =
	"kv.native_scope.get_bytes_observation_with_lock";
/// Transaction label emitted when checking raw KV existence in a scope.
pub const KV_NATIVE_SCOPE_EXISTS_LABEL: &str = "kv.native_scope.exists";
/// Transaction label emitted when writing raw KV bytes in a scope.
pub const KV_NATIVE_SCOPE_SET_BYTES_LABEL: &str = "kv.native_scope.set_bytes";
/// Transaction label emitted when conditionally inserting raw KV bytes in a scope.
pub const KV_NATIVE_SCOPE_SET_BYTES_IF_ABSENT_LABEL: &str = "kv.native_scope.set_bytes_if_absent";
/// Transaction label emitted when deleting a raw KV entry in a scope.
pub const KV_NATIVE_SCOPE_DELETE_LABEL: &str = "kv.native_scope.delete";
/// Transaction label emitted when deleting a live raw KV entry in a scope.
pub const KV_NATIVE_SCOPE_DELETE_LIVE_LABEL: &str = "kv.native_scope.delete_live";
/// Transaction label emitted when mutating a raw KV entry in a scope.
pub const KV_NATIVE_SCOPE_MUTATE_LABEL: &str = "kv.native_scope.mutate";
/// Transaction label emitted when mutating a raw KV entry after reading in a scope.
pub const KV_NATIVE_SCOPE_MUTATE_AFTER_READ_LABEL: &str = "kv.native_scope.mutate_after_read";
/// Transaction label emitted when mutating a live raw KV entry in a scope.
pub const KV_NATIVE_SCOPE_MUTATE_LIVE_LABEL: &str = "kv.native_scope.mutate_live";
/// Transaction label emitted when mutating or initializing a raw KV entry in a scope.
pub const KV_NATIVE_SCOPE_MUTATE_LIVE_OR_INIT_LABEL: &str = "kv.native_scope.mutate_live_or_init";
/// Transaction label emitted when reading multiple raw KV entries from a scope.
pub const KV_NATIVE_SCOPE_GET_MANY_LABEL: &str = "kv.native_scope.get_many";
/// Transaction label emitted when writing multiple raw KV entries in a scope.
pub const KV_NATIVE_SCOPE_SET_MANY_LABEL: &str = "kv.native_scope.set_many";
/// Transaction label emitted when reading a page of raw KV entries from a scope.
pub const KV_NATIVE_SCOPE_READ_PAGE_LABEL: &str = "kv.native_scope.read_page";
/// Transaction label emitted when reading raw KV keys from a scope.
pub const KV_NATIVE_SCOPE_READ_KEYS_LABEL: &str = "kv.native_scope.read_keys";
/// Transaction label emitted when counting live raw KV entries in a scope.
pub const KV_NATIVE_SCOPE_COUNT_LIVE_LABEL: &str = "kv.native_scope.count_live";
/// Transaction label emitted when deleting a batch of raw KV entries from a scope.
pub const KV_NATIVE_SCOPE_DELETE_BATCH_LABEL: &str = "kv.native_scope.delete_batch";
/// Transaction label emitted when atomically deleting a raw KV selection from a scope.
pub const KV_NATIVE_SCOPE_DELETE_SELECTION_ATOMICALLY_LABEL: &str =
	"kv.native_scope.delete_selection_atomically";
/// Transaction label emitted when acquiring a raw KV slot in a scope.
pub const KV_NATIVE_SCOPE_ACQUIRE_SLOT_LABEL: &str = "kv.native_scope.acquire_slot";

/// Transaction label emitted when reading a document.
pub const DB_NATIVE_DOCUMENT_GET_LABEL: &str = "db.native_document.get";
/// Transaction label emitted when reading a document header observation.
pub const DB_NATIVE_DOCUMENT_GET_HEADER_OBSERVATION_LABEL: &str =
	"db.native_document.get_header_observation";
/// Transaction label emitted when writing a document.
pub const DB_NATIVE_DOCUMENT_SET_LABEL: &str = "db.native_document.set";
/// Transaction label emitted when conditionally inserting a document.
pub const DB_NATIVE_DOCUMENT_SET_IF_ABSENT_LABEL: &str = "db.native_document.set_if_absent";
/// Transaction label emitted when deleting a document.
pub const DB_NATIVE_DOCUMENT_DELETE_LABEL: &str = "db.native_document.delete";
/// Transaction label emitted when mutating a document.
pub const DB_NATIVE_DOCUMENT_MUTATE_LABEL: &str = "db.native_document.mutate";
/// Transaction label emitted when mutating or initializing a document.
pub const DB_NATIVE_DOCUMENT_MUTATE_LIVE_OR_INIT_LABEL: &str =
	"db.native_document.mutate_live_or_init";
/// Transaction label emitted when touching a document.
pub const DB_NATIVE_DOCUMENT_TOUCH_LABEL: &str = "db.native_document.touch";
/// Transaction label emitted when updating a document TTL.
pub const DB_NATIVE_DOCUMENT_SET_TTL_LABEL: &str = "db.native_document.set_ttl";
/// Transaction label emitted when expiring a document.
pub const DB_NATIVE_DOCUMENT_EXPIRE_LABEL: &str = "db.native_document.expire";
/// Transaction label emitted when reading multiple documents.
pub const DB_NATIVE_DOCUMENT_GET_MANY_LABEL: &str = "db.native_document.get_many";
/// Transaction label emitted when writing multiple documents.
pub const DB_NATIVE_DOCUMENT_SET_MANY_LABEL: &str = "db.native_document.set_many";
/// Transaction label emitted when reading document keys.
pub const DB_NATIVE_DOCUMENT_READ_KEYS_LABEL: &str = "db.native_document.read_keys";
/// Transaction label emitted when counting live documents.
pub const DB_NATIVE_DOCUMENT_COUNT_LIVE_LABEL: &str = "db.native_document.count_live";
/// Transaction label emitted when deleting a batch of documents.
pub const DB_NATIVE_DOCUMENT_DELETE_BATCH_LABEL: &str = "db.native_document.delete_batch";
/// Transaction label emitted when atomically deleting a document selection.
pub const DB_NATIVE_DOCUMENT_DELETE_SELECTION_ATOMICALLY_LABEL: &str =
	"db.native_document.delete_selection_atomically";
/// Transaction label emitted when selecting documents.
pub const DB_NATIVE_DOCUMENT_SELECT_LABEL: &str = "db.native_document.select";
/// Transaction label emitted when acquiring a document slot.
pub const DB_NATIVE_DOCUMENT_ACQUIRE_SLOT_LABEL: &str = "db.native_document.acquire_slot";

// ---------------------------------------------------------------------------
// Fleet operation and transaction labels
// ---------------------------------------------------------------------------

/// Operation label emitted when acquiring a v10 lease.
pub const LEASE_ACQUIRE_LABEL: &str = "lease.acquire";
/// Operation label emitted when releasing a v10 lease.
pub const LEASE_RELEASE_LABEL: &str = "lease.release";
/// Operation label emitted when releasing an undelivered v10 lease.
pub const LEASE_RELEASE_UNDELIVERED_LABEL: &str = "lease.release_undelivered";
/// Operation label emitted when renewing a v10 lease.
pub const LEASE_RENEW_LABEL: &str = "lease.renew";
/// Operation label emitted when validating v10 lease schema columns.
pub const LEASE_SCHEMA_VALIDATE_COLUMNS_LABEL: &str = "lease.schema.validate_columns";
/// Operation label emitted when validating the v10 lease key conflict arbiter.
pub const LEASE_SCHEMA_VALIDATE_KEY_CONFLICT_ARBITER_LABEL: &str =
	"lease.schema.validate_key_conflict_arbiter";
/// Operation label emitted when validating v10 lease check constraints.
pub const LEASE_SCHEMA_VALIDATE_CHECK_CONSTRAINTS_LABEL: &str =
	"lease.schema.validate_check_constraints";
/// Operation label emitted when validating the v10 lease expiration index.
pub const LEASE_SCHEMA_VALIDATE_EXPIRES_AT_INDEX_LABEL: &str =
	"lease.schema.validate_expires_at_index";

/// Operation label emitted when validating a v10 source point storage table.
pub const DB_STATE_STORAGE_SOURCE_POINT_VALIDATE_LABEL: &str =
	"db.state_storage.source_point.validate";
/// Operation label emitted when reading a v10 source point record.
pub const DB_STATE_STORAGE_SOURCE_POINT_READ_LABEL: &str = "db.state_storage.source_point.read";
/// Operation label emitted when locking a v10 source point record.
pub const DB_STATE_STORAGE_SOURCE_POINT_LOCK_LABEL: &str = "db.state_storage.source_point.lock";
/// Operation label emitted when writing a v10 source point record.
pub const DB_STATE_STORAGE_SOURCE_POINT_WRITE_LABEL: &str = "db.state_storage.source_point.write";
/// Operation label emitted when updating metadata on a v10 source point record.
pub const DB_STATE_STORAGE_SOURCE_POINT_UPDATE_METADATA_LABEL: &str =
	"db.state_storage.source_point.update_metadata";
/// Operation label emitted when deleting a v10 source point record.
pub const DB_STATE_STORAGE_SOURCE_POINT_DELETE_LABEL: &str = "db.state_storage.source_point.delete";
/// Operation label emitted when validating a relocating point storage container.
pub const DB_STATE_STORAGE_RELOCATING_POINT_VALIDATE_LABEL: &str =
	"db.state_storage.relocating_point.validate";
/// Operation label emitted when reading a relocating point record.
pub const DB_STATE_STORAGE_RELOCATING_POINT_READ_LABEL: &str =
	"db.state_storage.relocating_point.read";

/// Operation label emitted when validating v10 KV table columns.
pub const KV_SCHEMA_VALIDATE_COLUMNS_LABEL: &str = "kv.schema.validate_columns";
/// Operation label emitted when validating the v10 KV key conflict arbiter.
pub const KV_SCHEMA_VALIDATE_KEY_CONFLICT_ARBITER_LABEL: &str =
	"kv.schema.validate_key_conflict_arbiter";
/// Operation label emitted when validating v10 KV check constraints.
pub const KV_SCHEMA_VALIDATE_CHECK_CONSTRAINTS_LABEL: &str = "kv.schema.validate_check_constraints";
/// Operation label emitted when validating the v10 KV expiration index.
pub const KV_SCHEMA_VALIDATE_EXPIRES_AT_INDEX_LABEL: &str = "kv.schema.validate_expires_at_index";
/// Operation label emitted when validating the v10 KV key-pattern index.
pub const KV_SCHEMA_VALIDATE_KEY_PATTERN_INDEX_LABEL: &str = "kv.schema.validate_key_pattern_index";
/// Operation label emitted when validating the v10 KV updated-at index.
pub const KV_SCHEMA_VALIDATE_UPDATED_AT_INDEX_LABEL: &str = "kv.schema.validate_updated_at_index";

/// Operation label emitted when validating a v10 Lease source store.
pub const LEASE_SOURCE_VALIDATE_LABEL: &str = "lease.source.validate";
/// Operation label emitted when reading a v10 Lease source record.
pub const LEASE_SOURCE_READ_LABEL: &str = "lease.source.read";
/// Operation label emitted when locking a v10 Lease source record.
pub const LEASE_SOURCE_LOCK_LABEL: &str = "lease.source.lock";
/// Operation label emitted when deleting a v10 Lease source record.
pub const LEASE_SOURCE_DELETE_LABEL: &str = "lease.source.delete";
/// Operation label emitted when locking a v10 Lease coexistence claim row.
pub const LEASE_SOURCE_COEXISTENCE_LOCK_CLAIM_LABEL: &str = "lease.source.coexistence.lock_claim";
/// Operation label emitted when locking a v10 Lease coexistence counter row.
pub const LEASE_SOURCE_COEXISTENCE_LOCK_COUNTER_LABEL: &str =
	"lease.source.coexistence.lock_counter";
/// Operation label emitted when seeding the first fence in v10 Lease coexistence.
pub const LEASE_SOURCE_COEXISTENCE_SEED_FIRST_FENCE_LABEL: &str =
	"lease.source.coexistence.seed_first_fence";
/// Operation label emitted when observing integrity in v10 Lease coexistence.
pub const LEASE_SOURCE_COEXISTENCE_OBSERVE_INTEGRITY_LABEL: &str =
	"lease.source.coexistence.observe_integrity";

/// Transaction label emitted when acquiring a rate-limiter permit.
pub const DB_RATE_LIMIT_ACQUIRE_LABEL: &str = "db.rate_limit.acquire";
/// Transaction label emitted when fetching the current holder of a native lease.
pub const FLEET_NATIVE_LEASE_FETCH_HOLDER_LABEL: &str = "fleet.native_lease.fetch_holder";
/// Transaction label emitted when attempting to acquire a native lease.
pub const FLEET_NATIVE_LEASE_TRY_ACQUIRE_LABEL: &str = "fleet.native_lease.try_acquire";
/// Transaction label emitted when attempting to renew a native lease.
pub const FLEET_NATIVE_LEASE_TRY_RENEW_LABEL: &str = "fleet.native_lease.try_renew";
/// Transaction label emitted when releasing a native lease.
pub const FLEET_NATIVE_LEASE_RELEASE_LABEL: &str = "fleet.native_lease.release";
/// Transaction label emitted when acquiring an owned native lease.
pub const FLEET_NATIVE_LEASE_OWNED_ACQUIRE_LABEL: &str = "fleet.native_lease.owned.acquire";
/// Transaction label emitted when renewing an owned native lease.
pub const FLEET_NATIVE_LEASE_OWNED_RENEW_LABEL: &str = "fleet.native_lease.owned.renew";
/// Transaction label emitted when cleaning up an owned native lease.
pub const FLEET_NATIVE_LEASE_OWNED_CLEANUP_LABEL: &str = "fleet.native_lease.owned.cleanup";
/// Transaction label emitted when fetching a fresh native cache entry.
pub const FLEET_NATIVE_CACHE_FETCH_FRESH_LABEL: &str = "fleet.native_cache.fetch_fresh";
/// Transaction label emitted when observing native cache computation start.
pub const FLEET_NATIVE_CACHE_OBSERVE_COMPUTATION_START_LABEL: &str =
	"fleet.native_cache.observe_computation_start";
/// Transaction label emitted when publishing a native cache entry.
pub const FLEET_NATIVE_CACHE_PUBLICATION_LABEL: &str = "fleet.native_cache.publication";
/// Transaction label emitted when invalidating a native cache epoch.
pub const FLEET_NATIVE_CACHE_EPOCH_INVALIDATE_LABEL: &str = "fleet.native_cache_epoch.invalidate";
/// Transaction label emitted when fetching a native Once completion.
pub const FLEET_NATIVE_ONCE_FETCH_COMPLETION_LABEL: &str = "fleet.native_once.fetch_completion";
/// Transaction label emitted when completing and releasing a native Once execution.
pub const FLEET_NATIVE_ONCE_COMPLETE_AND_RELEASE_LABEL: &str =
	"fleet.native_once.complete_and_release";
/// Transaction label emitted when reading a native counter value.
pub const FLEET_NATIVE_COUNTER_FETCH_VALUE_LABEL: &str = "fleet.native_counter.fetch_value";
/// Transaction label emitted when adding to a native counter.
pub const FLEET_NATIVE_COUNTER_ADD_LABEL: &str = "fleet.native_counter.add";
/// Transaction label emitted when setting a native counter value.
pub const FLEET_NATIVE_COUNTER_SET_VALUE_LABEL: &str = "fleet.native_counter.set_value";
/// Transaction label emitted when acquiring a native semaphore slot.
pub const FLEET_NATIVE_SEMAPHORE_ACQUIRE_LABEL: &str = "fleet.native_semaphore.acquire";
/// Transaction label emitted when releasing a native semaphore slot.
pub const FLEET_NATIVE_SEMAPHORE_RELEASE_LABEL: &str = "fleet.native_semaphore.release";
/// Transaction label emitted when proving a pending native semaphore operation.
pub const FLEET_NATIVE_SEMAPHORE_PROVE_LABEL: &str = "fleet.native_semaphore.prove";
/// Transaction label emitted when fetching native semaphore status.
pub const FLEET_NATIVE_SEMAPHORE_FETCH_STATUS_LABEL: &str = "fleet.native_semaphore.fetch_status";
/// Transaction label emitted when resetting a native semaphore.
pub const FLEET_NATIVE_SEMAPHORE_RESET_LABEL: &str = "fleet.native_semaphore.reset";
/// Transaction label emitted when acquiring a native throttler permit.
pub const FLEET_NATIVE_THROTTLER_ACQUIRE_LABEL: &str = "fleet.native_throttler.acquire";
/// Transaction label emitted when dispatching a native throttler outcome.
pub const FLEET_NATIVE_THROTTLER_DISPATCH_OUTCOME_LABEL: &str =
	"fleet.native_throttler.dispatch_outcome";
/// Transaction label emitted when dispatching a native throttler outcome after a probe.
pub const FLEET_NATIVE_THROTTLER_DISPATCH_OUTCOME_AFTER_PROBE_LABEL: &str =
	"fleet.native_throttler.dispatch_outcome_after_probe";
/// Transaction label emitted when reconciling a native throttler outcome.
pub const FLEET_NATIVE_THROTTLER_RECONCILE_OUTCOME_LABEL: &str =
	"fleet.native_throttler.reconcile_outcome";
/// Transaction label emitted when extending a native throttler probe.
pub const FLEET_NATIVE_THROTTLER_EXTEND_PROBE_LABEL: &str = "fleet.native_throttler.extend_probe";
/// Transaction label emitted when opening a native throttler circuit.
pub const FLEET_NATIVE_THROTTLER_OPEN_CIRCUIT_LABEL: &str = "fleet.native_throttler.open_circuit";
/// Transaction label emitted when closing a native throttler circuit.
pub const FLEET_NATIVE_THROTTLER_CLOSE_CIRCUIT_LABEL: &str = "fleet.native_throttler.close_circuit";
/// Transaction label emitted when fetching native throttler status.
pub const FLEET_NATIVE_THROTTLER_FETCH_STATUS_LABEL: &str = "fleet.native_throttler.fetch_status";
/// Transaction label emitted when resetting native throttler activity.
pub const FLEET_NATIVE_THROTTLER_RESET_LABEL: &str = "fleet.native_throttler.reset";
/// Transaction label emitted when cleaning up native throttler pending state.
pub const FLEET_NATIVE_THROTTLER_CLEANUP_LABEL: &str = "fleet.native_throttler.cleanup";
/// Transaction label emitted when proving pending native throttler origins.
pub const FLEET_NATIVE_THROTTLER_PROVE_PENDING_ORIGINS_LABEL: &str =
	"fleet.native_throttler.prove_pending_origins";
/// Transaction label emitted when publishing a value to a native topic.
pub const FLEET_NATIVE_TOPIC_PUBLISH_VALUE_LABEL: &str = "fleet.native_topic.publish_value";
/// Transaction label emitted when reading native topic events and advancing a cursor.
pub const FLEET_NATIVE_TOPIC_READ_EVENTS_AND_ADVANCE_CURSOR_LABEL: &str =
	"fleet.native_topic.read_events_and_advance_cursor";
/// Transaction label emitted when fetching a native topic subscription cursor.
pub const FLEET_NATIVE_TOPIC_FETCH_CURSOR_LABEL: &str = "fleet.native_topic.fetch_cursor";
/// Transaction label emitted when setting a native topic subscription cursor.
pub const FLEET_NATIVE_TOPIC_SET_CURSOR_LABEL: &str = "fleet.native_topic.set_cursor";

// ---------------------------------------------------------------------------
// Queue operation and transaction labels
// ---------------------------------------------------------------------------

/// Operation label emitted when setting a local statement timeout in the queue.
pub const QUEUE_SET_LOCAL_STATEMENT_TIMEOUT_LABEL: &str = "queue.set_local_statement_timeout";
/// Operation label emitted when validating queue schema table columns.
pub const QUEUE_SCHEMA_VALIDATE_TABLE_COLUMNS_LABEL: &str = "queue.schema.validate_table_columns";
/// Operation label emitted when validating queue schema table check constraints.
pub const QUEUE_SCHEMA_VALIDATE_TABLE_CHECKS_LABEL: &str = "queue.schema.validate_table_checks";
/// Operation label emitted when validating the queue schema primary key.
pub const QUEUE_SCHEMA_VALIDATE_PRIMARY_KEY_LABEL: &str = "queue.schema.validate_primary_key";
/// Operation label emitted when validating a named queue schema index.
pub const QUEUE_SCHEMA_VALIDATE_NAMED_INDEX_LABEL: &str = "queue.schema.validate_named_index";
/// Transaction label emitted when selecting due queue jobs.
pub const DB_QUEUE_SELECT_DUE_LABEL: &str = "db.queue.select_due";
/// Transaction label emitted when claiming due queue jobs.
pub const DB_QUEUE_CLAIM_DUE_LABEL: &str = "db.queue.claim_due";
/// Transaction label emitted when failing a queue job.
pub const DB_QUEUE_FAIL_LABEL: &str = "db.queue.fail";
/// Transaction label emitted when relocating a v10 source queue record.
pub const QUEUE_NATIVE_GROUP_RELOCATE_SOURCE_RECORD_LABEL: &str =
	"queue.native_group.relocate_source_record";
/// Transaction label emitted when reconciling an owned queue job transition.
pub const QUEUE_NATIVE_GROUP_RECONCILE_OWNED_LABEL: &str = "queue.native_group.reconcile_owned";
/// Transaction label emitted when recovering a stale queue claim.
pub const QUEUE_NATIVE_GROUP_RECOVER_STALE_CLAIM_LABEL: &str =
	"queue.native_group.recover_stale_claim";
/// Transaction label emitted when moving a queue job to dead-letter storage.
pub const QUEUE_NATIVE_GROUP_MOVE_TO_DEAD_LETTER_LABEL: &str =
	"queue.native_group.move_to_dead_letter";
/// Transaction label emitted when deleting a queue dead-letter entry.
pub const QUEUE_NATIVE_GROUP_DELETE_DEAD_LETTER_LABEL: &str =
	"queue.native_group.delete_dead_letter";
/// Transaction label emitted when deleting a finished queue job.
pub const QUEUE_NATIVE_GROUP_DELETE_FINISHED_JOB_LABEL: &str =
	"queue.native_group.delete_finished_job";
/// Transaction label emitted when deleting an expired queue dead-letter entry.
pub const QUEUE_NATIVE_GROUP_DELETE_EXPIRED_DEAD_LETTER_LABEL: &str =
	"queue.native_group.delete_expired_dead_letter";
/// Transaction label emitted when requeueing a queue dead-letter entry.
pub const QUEUE_NATIVE_GROUP_REQUEUE_DEAD_LETTER_LABEL: &str =
	"queue.native_group.requeue_dead_letter";
/// Transaction label emitted when changing queue pause state.
pub const QUEUE_NATIVE_GROUP_CHANGE_PAUSE_LABEL: &str = "queue.native_group.change_pause";
/// Transaction label emitted when enqueueing a queue job.
pub const QUEUE_NATIVE_GROUP_ENQUEUE_LABEL: &str = "queue.native_group.enqueue";
/// Transaction label emitted when claiming a queue job.
pub const QUEUE_NATIVE_GROUP_CLAIM_LABEL: &str = "queue.native_group.claim";
/// Transaction label emitted when checking a queue job claim.
pub const QUEUE_NATIVE_GROUP_CHECK_CLAIM_LABEL: &str = "queue.native_group.check_claim";
/// Transaction label emitted when canceling a pending queue job.
pub const QUEUE_NATIVE_GROUP_CANCEL_PENDING_LABEL: &str = "queue.native_group.cancel_pending";
/// Transaction label emitted when retrying a failed queue job.
pub const QUEUE_NATIVE_GROUP_RETRY_FAILED_LABEL: &str = "queue.native_group.retry_failed";
/// Transaction label emitted when deleting a batch of finished queue jobs.
pub const QUEUE_NATIVE_GROUP_DELETE_FINISHED_JOBS_BATCH_LABEL: &str =
	"queue.native_group.delete_finished_jobs_batch";
/// Transaction label emitted when deleting a batch of expired queue dead letters.
pub const QUEUE_NATIVE_GROUP_DELETE_EXPIRED_DEAD_LETTERS_BATCH_LABEL: &str =
	"queue.native_group.delete_expired_dead_letters_batch";
/// Transaction label emitted when reading the installed queue recovery policy.
pub const QUEUE_NATIVE_GROUP_INSTALLED_RECOVERY_POLICY_LABEL: &str =
	"queue.native_group.installed_recovery_policy";
/// Transaction label emitted when fetching a queue job.
pub const QUEUE_NATIVE_GROUP_FETCH_JOB_LABEL: &str = "queue.native_group.fetch_job";
/// Transaction label emitted when listing queue dead letters.
pub const QUEUE_NATIVE_GROUP_LIST_DEAD_LETTERS_LABEL: &str = "queue.native_group.list_dead_letters";
/// Transaction label emitted when listing queue jobs.
pub const QUEUE_NATIVE_GROUP_LIST_JOBS_LABEL: &str = "queue.native_group.list_jobs";

/// Worker step label emitted when selecting due jobs.
pub const QUEUE_WORKER_SELECT_DUE_JOBS_LABEL: &str = "select due jobs";
/// Worker step label emitted when claiming available jobs.
pub const QUEUE_WORKER_CLAIM_AVAILABLE_JOBS_LABEL: &str = "claim available jobs";
/// Worker step label emitted when returning jobs claimed with a token.
pub const QUEUE_WORKER_RETURN_JOBS_CLAIMED_WITH_TOKEN_LABEL: &str =
	"return jobs claimed with token";
/// Worker step label emitted when marking an owned running job started.
pub const QUEUE_WORKER_MARK_OWNED_RUNNING_JOB_STARTED_LABEL: &str =
	"mark owned running job started";
/// Worker step label emitted when marking an owned running job completed.
pub const QUEUE_WORKER_MARK_OWNED_RUNNING_JOB_COMPLETED_LABEL: &str =
	"mark owned running job completed";
/// Worker step label emitted when touching an owned running job's execution heartbeat.
pub const QUEUE_WORKER_TOUCH_OWNED_RUNNING_JOB_HEARTBEAT_LABEL: &str =
	"touch owned running job execution heartbeat";
/// Worker step label emitted when scheduling a retry for an owned running job.
pub const QUEUE_WORKER_SCHEDULE_OWNED_RUNNING_JOB_RETRY_LABEL: &str =
	"schedule owned running job retry";
/// Worker step label emitted when moving an owned running job to dead-letter storage.
pub const QUEUE_WORKER_MOVE_OWNED_RUNNING_JOB_TO_DEAD_LETTER_LABEL: &str =
	"move owned running job to dead letter";
/// Worker step label emitted when marking an owned running job failed.
pub const QUEUE_WORKER_MARK_OWNED_RUNNING_JOB_FAILED_LABEL: &str = "mark owned running job failed";
/// Worker step label emitted when returning an owned started running job to pending.
pub const QUEUE_WORKER_RETURN_OWNED_STARTED_RUNNING_JOB_TO_PENDING_LABEL: &str =
	"return owned started running job to pending";
/// Worker step label emitted when returning available owned unstarted running jobs to pending.
pub const QUEUE_WORKER_RETURN_AVAILABLE_OWNED_UNSTARTED_JOBS_LABEL: &str =
	"return available owned unstarted running jobs to pending";
/// Worker step label emitted when returning available owned started running jobs to pending.
pub const QUEUE_WORKER_RETURN_AVAILABLE_OWNED_STARTED_JOBS_LABEL: &str =
	"return available owned started running jobs to pending";
/// Worker step label emitted when selecting running jobs by oldest heartbeat.
pub const QUEUE_WORKER_SELECT_RUNNING_JOBS_BY_OLDEST_HEARTBEAT_LABEL: &str =
	"select running jobs by oldest heartbeat";
/// Worker step label emitted when selecting finished jobs for retention cleanup.
pub const QUEUE_WORKER_SELECT_FINISHED_JOBS_LABEL: &str = "select finished jobs";
/// Worker step label emitted when selecting expired dead letters for retention cleanup.
pub const QUEUE_WORKER_SELECT_EXPIRED_DEAD_LETTERS_LABEL: &str = "select expired dead letters";

/// Operation label emitted when enqueueing into v10 coexistence Queue tables.
pub const QUEUE_COEXISTENCE_ENQUEUE_LABEL: &str = "queue.coexistence.enqueue";
/// Operation label emitted when claiming from v10 coexistence Queue tables.
pub const QUEUE_COEXISTENCE_CLAIM_LABEL: &str = "queue.coexistence.claim";
/// Operation label emitted when applying an owned mutation on v10 coexistence Queue tables.
pub const QUEUE_COEXISTENCE_OWNED_MUTATION_LABEL: &str = "queue.coexistence.owned_mutation";
/// Operation label emitted when recovering a stale claim on v10 coexistence Queue tables.
pub const QUEUE_COEXISTENCE_RECOVER_STALE_CLAIM_LABEL: &str =
	"queue.coexistence.recover_stale_claim";
/// Operation label emitted when moving a job to dead letters on v10 coexistence Queue tables.
pub const QUEUE_COEXISTENCE_MOVE_TO_DEAD_LETTER_LABEL: &str =
	"queue.coexistence.move_to_dead_letter";
/// Operation label emitted when deleting a finished job on v10 coexistence Queue tables.
pub const QUEUE_COEXISTENCE_DELETE_FINISHED_JOB_LABEL: &str =
	"queue.coexistence.delete_finished_job";
/// Operation label emitted when deleting an expired dead letter on v10 coexistence Queue tables.
pub const QUEUE_COEXISTENCE_DELETE_EXPIRED_DEAD_LETTER_LABEL: &str =
	"queue.coexistence.delete_expired_dead_letter";
/// Operation label emitted when selecting jobs on v10 coexistence Queue tables.
pub const QUEUE_COEXISTENCE_SELECT_JOBS_LABEL: &str = "queue.coexistence.select_jobs";
/// Operation label emitted when listing jobs on v10 coexistence Queue tables.
pub const QUEUE_COEXISTENCE_LIST_JOBS_LABEL: &str = "queue.coexistence.list_jobs";
/// Operation label emitted when fetching a job from v10 coexistence Queue tables.
pub const QUEUE_COEXISTENCE_FETCH_JOB_LABEL: &str = "queue.coexistence.fetch_job";
/// Operation label emitted when listing dead letters from v10 coexistence Queue tables.
pub const QUEUE_COEXISTENCE_LIST_DEAD_LETTERS_LABEL: &str = "queue.coexistence.list_dead_letters";

/// Operation label emitted when observing clock and isolation for v10 Queue source groups.
pub const QUEUE_SOURCE_GROUP_OBSERVE_CLOCK_LABEL: &str = "queue.source_group.observe_clock";
/// Operation label emitted when probing a v10 Queue source key set.
pub const QUEUE_SOURCE_GROUP_PROBE_SET_LABEL: &str = "queue.source_group.probe_set";
/// Operation label emitted when locking rows in a v10 Queue source table.
pub const QUEUE_SOURCE_GROUP_LOCK_ROLE_LABEL: &str = "queue.source_group.lock_role";
/// Operation label emitted when decoding a v10 Queue source group row.
pub const QUEUE_SOURCE_GROUP_DECODE_LABEL: &str = "queue.source_group.decode";
/// Operation label emitted when deleting rows from a v10 Queue source table.
pub const QUEUE_SOURCE_GROUP_DELETE_ROLE_LABEL: &str = "queue.source_group.delete_role";
