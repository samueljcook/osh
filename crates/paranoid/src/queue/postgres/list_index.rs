//! A task and key index bounds administrative pages without depending on execution status.

use crate::db::{
	AuditedSql, AuditedSqlBuilder, IndexCreationMode, PgIdentifier, PgQualifiedTableName,
};

pub(crate) fn index_name() -> PgIdentifier {
	PgIdentifier::new(crate::contract::constants::INDEX_PARANOID_QUEUE_TASK_KEY)
		.expect("the Queue task listing index name is valid")
}

pub(crate) fn create_index_statement(
	table: &PgQualifiedTableName,
	mode: IndexCreationMode,
) -> AuditedSql {
	let mut sql = AuditedSqlBuilder::new();
	match mode {
		IndexCreationMode::TransactionalNew => sql.push_text("CREATE INDEX "),
		IndexCreationMode::OnlineConcurrently => {
			sql.push_text("CREATE INDEX CONCURRENTLY IF NOT EXISTS ");
		}
	}
	sql.push_argument(&index_name());
	sql.push_text(" ON ONLY ");
	sql.push_argument(table);
	sql.push_text(
		r#" USING btree (namespace pg_catalog.bytea_ops,
    ((index_fields OPERATOR(pg_catalog.->) '7461736b5f6e616d65'::pg_catalog.text
        OPERATOR(pg_catalog.->>) 'value'::pg_catalog.text) COLLATE pg_catalog."C") pg_catalog.text_ops,
    key pg_catalog.bytea_ops)
WHERE body IS NOT NULL
  AND (index_fields OPERATOR(pg_catalog.->) '7461736b5f6e616d65'::pg_catalog.text
      OPERATOR(pg_catalog.->>) 'value'::pg_catalog.text) IS NOT NULL"#,
	);
	sql.finish()
}

pub(crate) fn index_validation_check(table: &PgQualifiedTableName) -> AuditedSql {
	let index = PgQualifiedTableName::new(table.schema().clone(), index_name())
		.quoted()
		.to_string();
	let table = table.quoted().to_string();
	let mut sql = AuditedSqlBuilder::new();
	sql.push_text(crate::contract::constants::PG_BTREE_INDEX_CHECK_PREFIX_SQL);
	sql.push_argument(index.as_bytes());
	sql.push_text(crate::contract::constants::PG_BTREE_INDEX_CHECK_MID_SQL);
	sql.push_argument(table.as_bytes());
	sql.push_text(crate::contract::constants::PG_QUEUE_TASK_LIST_INDEX_CHECK_SUFFIX_SQL);
	sql.finish()
}
