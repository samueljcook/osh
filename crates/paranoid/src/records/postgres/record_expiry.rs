//! Index definitions for selecting expired Raw records within a namespace.

use super::{DatabaseOperationKind, PgPointStorage, SchemaError, WriteTx, owned_portable_query};
use crate::db::{
	AuditedSql, AuditedSqlBuilder, IndexCreationMode, PgIdentifier, PgQualifiedTableName,
};
use primitives_rs::crypto::algorithms::blake3;

pub fn record_expiry_index_name(table: &PgQualifiedTableName) -> PgIdentifier {
	let digest = blake3::hash(table.quoted().to_string().as_bytes()).to_hex();
	PgIdentifier::new(format!(
		"{}{}",
		crate::contract::constants::INDEX_PREFIX_PARANOID_RECORD_EXPIRY,
		&digest[..24]
	))
	.expect("the generated expiry index name is a valid identifier")
}

pub(crate) fn record_expiry_index_statement(
	table: &PgQualifiedTableName,
	index: &PgIdentifier,
	mode: IndexCreationMode,
) -> AuditedSql {
	let mut sql = AuditedSqlBuilder::new();
	match mode {
		IndexCreationMode::TransactionalNew => sql.push_text("CREATE INDEX "),
		IndexCreationMode::OnlineConcurrently => {
			sql.push_text("CREATE INDEX CONCURRENTLY IF NOT EXISTS ");
		}
	}
	sql.push_argument(index);
	sql.push_text(" ON ONLY ");
	sql.push_argument(table);
	sql.push_text(
		" USING btree (namespace pg_catalog.bytea_ops, expires_at pg_catalog.int8_ops, key pg_catalog.bytea_ops) WHERE body IS NOT NULL AND expires_at IS NOT NULL",
	);
	sql.finish()
}

pub fn record_expiry_index_check(table: &PgQualifiedTableName, index: &PgIdentifier) -> AuditedSql {
	let qualified_index = PgQualifiedTableName::new(table.schema().clone(), index.clone());
	let index_name = qualified_index.quoted().to_string();
	let table_name = table.quoted().to_string();
	let mut sql = AuditedSqlBuilder::new();
	sql.push_text(crate::contract::constants::PG_BTREE_INDEX_CHECK_PREFIX_SQL);
	sql.push_argument(index_name.as_bytes());
	sql.push_text(crate::contract::constants::PG_BTREE_INDEX_CHECK_MID_SQL);
	sql.push_argument(table_name.as_bytes());
	sql.push_text(crate::contract::constants::PG_RECORD_EXPIRY_INDEX_CHECK_SUFFIX_SQL);
	sql.finish()
}

impl PgPointStorage {
	pub async fn create_record_expiry_index(
		&self,
		tx: &mut WriteTx<'_>,
	) -> Result<(), SchemaError> {
		let sql = record_expiry_index_statement(
			self.table(),
			&record_expiry_index_name(self.table()),
			IndexCreationMode::TransactionalNew,
		);
		const LABEL: &str =
			crate::contract::constants::DB_STATE_STORAGE_CREATE_RECORD_EXPIRY_INDEX_LABEL;
		tx.record_database_operation(DatabaseOperationKind::Execute, LABEL, Some(sql.as_str()));
		owned_portable_query(sql)
			.execute(tx.inner.as_mut())
			.await
			.map_err(|error| error.with_operation_label(LABEL))?;
		Ok(())
	}
}
