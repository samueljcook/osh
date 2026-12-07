use super::authorization::TableAccessGuard;
use super::{RecordError, RecordStoreOpenMode};
use crate::contract::{
	SQLITE_RECORD_STORE_TABLE, SQLITE_RECORDS_FORMAT_MAGIC, SQLITE_RECORDS_TABLE,
};
use crate::db::sqlite::{QueryOptions, Transaction};
use crate::random::secure_bytes::generate_random_byte_array;
use rusqlite::params;
use std::sync::LazyLock;

// These definitions identify physical format 1. Preserve their SQL text when
// reformatting Rust source; changing the owned schema requires a format upgrade.
const STORE_DEFINITION: &str = "(singleton INTEGER NOT NULL PRIMARY KEY CHECK (singleton = 1), format_magic BLOB NOT NULL, format_version INTEGER NOT NULL CHECK (format_version > 0), instance_id BLOB NOT NULL CHECK (length(instance_id) = 32)) STRICT, WITHOUT ROWID";
const RECORD_DEFINITION: &str = "(namespace BLOB NOT NULL CHECK (length(namespace) > 0), key BLOB NOT NULL, value BLOB NOT NULL, PRIMARY KEY (namespace, key)) STRICT, WITHOUT ROWID";
const FORMAT_VERSION: i64 = 1;

static INSERT_METADATA_SQL: LazyLock<String> = LazyLock::new(|| {
	format!(
		"INSERT INTO main.{SQLITE_RECORD_STORE_TABLE} (singleton, format_magic, format_version, instance_id) VALUES (1, ?1, ?2, ?3)"
	)
});
static SELECT_METADATA_SQL: LazyLock<String> = LazyLock::new(|| {
	format!(
		"SELECT typeof(singleton) = 'integer' AND singleton = 1
		 AND typeof(format_magic) = 'blob' AND format_magic = ?1
		 AND typeof(format_version) = 'integer'
		 AND typeof(instance_id) = 'blob',
		 format_version,
		 CASE WHEN typeof(instance_id) = 'blob' AND length(instance_id) = 32 THEN instance_id ELSE NULL END
		 FROM main.{SQLITE_RECORD_STORE_TABLE} LIMIT 2"
	)
});

pub(super) fn open(
	tx: &mut Transaction<'_>,
	mode: RecordStoreOpenMode,
) -> Result<[u8; 32], RecordError> {
	let store_schema = format!("CREATE TABLE {SQLITE_RECORD_STORE_TABLE} {STORE_DEFINITION}");
	let record_schema = format!("CREATE TABLE {SQLITE_RECORDS_TABLE} {RECORD_DEFINITION}");
	let objects = tx.query(
		"WITH expected(name, ddl) AS (VALUES (?1, ?2), (?3, ?4))
		 SELECT count(objects.name),
		 coalesce(sum(objects.type = 'table' AND objects.name = expected.name COLLATE BINARY AND objects.sql = expected.ddl), 0),
		 EXISTS(SELECT 1 FROM temp.sqlite_schema WHERE type = 'trigger' AND tbl_name COLLATE NOCASE IN (?1, ?3))
		 FROM expected LEFT JOIN main.sqlite_schema AS objects
		 ON objects.name = expected.name COLLATE NOCASE OR objects.tbl_name = expected.name COLLATE NOCASE",
		params![
			SQLITE_RECORD_STORE_TABLE,
			store_schema,
			SQLITE_RECORDS_TABLE,
			record_schema
		],
		QueryOptions { max_rows: 1 },
		|row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, row.get::<_, bool>(2)?)),
	)?;
	let (object_count, matching_tables, has_temp_triggers) = objects[0];
	if object_count != 0 && mode == RecordStoreOpenMode::CreateNew {
		return Err(RecordError::StoreAlreadyExists);
	}
	if has_temp_triggers {
		return Err(RecordError::IncompatibleSchema);
	}
	if object_count == 0 {
		if mode == RecordStoreOpenMode::Existing {
			return Err(RecordError::StoreMissing);
		}
		if tx.is_read_only() {
			return Err(RecordError::WriteTransactionRequired);
		}
		let instance_id: [u8; 32] = generate_random_byte_array()?;
		let _permission = TableAccessGuard::new(tx.owner.record_authorization());
		tx.execute(
			&format!("CREATE TABLE main.{SQLITE_RECORD_STORE_TABLE} {STORE_DEFINITION}"),
			[],
		)?;
		tx.execute(
			&format!("CREATE TABLE main.{SQLITE_RECORDS_TABLE} {RECORD_DEFINITION}"),
			[],
		)?;
		tx.execute(
			&INSERT_METADATA_SQL,
			params![
				SQLITE_RECORDS_FORMAT_MAGIC,
				FORMAT_VERSION,
				instance_id.as_slice()
			],
		)?;
		return Ok(instance_id);
	}
	if object_count != 2 || matching_tables != 2 {
		return Err(RecordError::IncompatibleSchema);
	}
	let metadata = tx.query(
		&SELECT_METADATA_SQL,
		[SQLITE_RECORDS_FORMAT_MAGIC],
		QueryOptions { max_rows: 2 },
		|row| {
			let instance_id = match row.get_ref(2)? {
				rusqlite::types::ValueRef::Blob(bytes) => bytes.try_into().ok(),
				_ => None,
			};
			Ok((row.get::<_, bool>(0)?, row.get::<_, i64>(1)?, instance_id))
		},
	)?;
	if metadata.len() != 1 {
		return Err(RecordError::InvalidMetadata);
	}
	let (valid_marker, version, instance_id) = metadata.into_iter().next().unwrap();
	if !valid_marker || version <= 0 {
		return Err(RecordError::InvalidMetadata);
	}
	if version != FORMAT_VERSION {
		return Err(RecordError::UnsupportedFormat { version });
	}
	instance_id.ok_or(RecordError::InvalidMetadata)
}
