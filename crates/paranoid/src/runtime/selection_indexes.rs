//! Online maintenance of additive record-selection indexes.

use super::PgRuntime;
use crate::contract::constants::{
	DB_CHECK_SELECTION_INDEX_LABEL, DB_CONFIGURE_INDEX_MIGRATION_LABEL,
	DB_CREATE_SELECTION_INDEX_CONCURRENTLY_LABEL, DB_DROP_INVALID_SELECTION_INDEX_LABEL,
	DB_INSPECT_SELECTION_INDEX_LABEL, DB_INSTALL_SELECTION_INDEX_LABEL,
	PG_INDEX_MIGRATION_SETTINGS_SQL, PG_INSPECT_SELECTION_INDEX_SQL,
	PG_SET_LOCAL_PG_CATALOG_SEARCH_PATH_SQL, QUEUE_TASK_LIST_INDEX_COMPONENT,
	QUEUE_TASK_LIST_INDEX_FINGERPRINT, QUEUE_TASK_SELECTION_INDEX_COMPONENT,
	QUEUE_TASK_SELECTION_INDEX_FINGERPRINT, RECORD_EXPIRY_INDEX_COMPONENT,
	RECORD_EXPIRY_INDEX_FINGERPRINT, SQLSTATE_DUPLICATE_TABLE,
};
use crate::db::{
	AuditedSql, DatabaseOperationKind, IndexCreationMode, PgIdentifier, PgQualifiedTableName,
	TransactionFailure, owned_portable_query, owned_portable_query_as, run_transaction_read,
	run_transaction_write,
};
use crate::installation::component_ledger::NativeComponentLedgerError;
use crate::installation::{
	ComponentSchema, ComponentSchemaRegistration, ComponentSchemaValidationCheck,
	ComponentSchemaVersion,
};
use crate::queue::postgres::due::{
	task_due_index_name, task_due_index_statement, task_due_index_validation_check,
};

enum SelectionIndexState {
	/// Both the schema ledger entry and the physical index validation checks pass.
	AlreadyValidated,
	/// The ledger records an incompatible version or fingerprint; do not touch any index.
	LedgerIncompatible,
	/// No index with the expected name exists on any relation.
	Missing,
	/// An invalid index with the expected name exists on the target table and no concurrent
	/// `ShareUpdateExclusiveLock` build holds the table.
	AbandonedInvalid,
	/// Either a valid index exists (which catalog validation will adopt or reject) or an invalid
	/// index exists while a concurrent operation holds `ShareUpdateExclusiveLock` on the table.
	PresentValidOrBusy,
}

impl PgRuntime {
	pub(super) async fn install_queue_list_index(&self) -> Result<(), NativeComponentLedgerError> {
		use crate::queue::postgres::list_index;
		let table = self
			.administration
			.native_bindings()
			.queue()
			.storage()
			.table();
		let index = list_index::index_name();
		self.install_single_selection_index(
			table,
			&index,
			QUEUE_TASK_LIST_INDEX_COMPONENT,
			QUEUE_TASK_LIST_INDEX_FINGERPRINT,
			list_index::create_index_statement(table, IndexCreationMode::OnlineConcurrently),
			list_index::index_validation_check(table),
		)
		.await
	}

	/// Creates the additive Queue task-selection index online (`CREATE INDEX CONCURRENTLY`) when
	/// missing, then validates the physical index definition and records the schema ledger entry.
	pub(super) async fn install_queue_task_index(&self) -> Result<(), NativeComponentLedgerError> {
		let table = self
			.administration
			.native_bindings()
			.queue()
			.storage()
			.table();
		let index = task_due_index_name();
		self.install_single_selection_index(
			table,
			&index,
			QUEUE_TASK_SELECTION_INDEX_COMPONENT,
			QUEUE_TASK_SELECTION_INDEX_FINGERPRINT,
			task_due_index_statement(table, &index, IndexCreationMode::OnlineConcurrently),
			task_due_index_validation_check(table, &index),
		)
		.await
	}

	pub(super) async fn install_record_expiry_indexes(
		&self,
	) -> Result<(), NativeComponentLedgerError> {
		use crate::records::postgres::record_expiry::{
			record_expiry_index_check, record_expiry_index_name, record_expiry_index_statement,
		};
		let bindings = self.administration.native_bindings();
		for storage in bindings.raw_record_containers() {
			let table = storage.table();
			let index = record_expiry_index_name(table);
			self.install_single_selection_index(
				table,
				&index,
				RECORD_EXPIRY_INDEX_COMPONENT,
				RECORD_EXPIRY_INDEX_FINGERPRINT,
				record_expiry_index_statement(table, &index, IndexCreationMode::OnlineConcurrently),
				record_expiry_index_check(table, &index),
			)
			.await?;
		}
		Ok(())
	}

	async fn install_single_selection_index(
		&self,
		table: &PgQualifiedTableName,
		index_name: &PgIdentifier,
		component: &'static str,
		fingerprint: &'static str,
		create_statement: AuditedSql,
		check: AuditedSql,
	) -> Result<(), NativeComponentLedgerError> {
		let checks = [
			ComponentSchemaValidationCheck::from_audited_boolean_expression(check)
				.expect("selection index catalog check is one fixed expression"),
		];
		let instance_key = table.quoted().to_string();
		let schema = ComponentSchema::new(
			ComponentSchemaVersion {
				component,
				instance_key: &instance_key,
				version: 1,
				fingerprint,
			},
			&[],
			&[],
			&checks,
		)
		.expect("selection index schema is complete");

		let qualified_index = PgQualifiedTableName::new(table.schema().clone(), index_name.clone());
		match self
			.inspect_selection_index_state(table, &qualified_index, &schema)
			.await?
		{
			SelectionIndexState::AlreadyValidated => return Ok(()),
			SelectionIndexState::LedgerIncompatible | SelectionIndexState::PresentValidOrBusy => {}
			SelectionIndexState::AbandonedInvalid => {
				let drop_sql = crate::audited_sql!(
					"DROP INDEX CONCURRENTLY IF EXISTS {index}",
					index = &qualified_index
				);
				self.leases
					.control_pool
					.execute_autocommit_statement(DB_DROP_INVALID_SELECTION_INDEX_LABEL, &drop_sql)
					.await
					.map_err(NativeComponentLedgerError::Database)?;
				self.create_selection_index_concurrently(&create_statement)
					.await?;
			}
			SelectionIndexState::Missing => {
				self.create_selection_index_concurrently(&create_statement)
					.await?;
			}
		}

		self.install_selection_index_schema(&schema).await
	}

	async fn inspect_selection_index_state(
		&self,
		table: &PgQualifiedTableName,
		qualified_index: &PgQualifiedTableName,
		schema: &ComponentSchema<'_>,
	) -> Result<SelectionIndexState, NativeComponentLedgerError> {
		run_transaction_read(
			&self.leases.control_pool,
			DB_CHECK_SELECTION_INDEX_LABEL,
			async |tx| {
				tx.record_database_operation(
					DatabaseOperationKind::Execute,
					DB_CONFIGURE_INDEX_MIGRATION_LABEL,
					Some(PG_SET_LOCAL_PG_CATALOG_SEARCH_PATH_SQL),
				);
				owned_portable_query(PG_SET_LOCAL_PG_CATALOG_SEARCH_PATH_SQL)
					.execute(tx.inner.as_mut())
					.await
					.map_err(|error| {
						NativeComponentLedgerError::Database(
							error.with_operation_label(DB_CONFIGURE_INDEX_MIGRATION_LABEL),
						)
					})?;
				match self.component_ledger.validate(&mut *tx, schema).await {
					Ok(()) => return Ok(SelectionIndexState::AlreadyValidated),
					Err(error)
						if matches!(error, NativeComponentLedgerError::Schema(_))
							&& !error.involves_database_failure() => {}
					Err(error) => return Err(error),
				}
				if let ComponentSchemaRegistration::Recorded {
					version,
					fingerprint,
				} = self.component_ledger.fetch(&mut *tx, schema).await?
					&& schema.checks_for(version, &fingerprint).is_none()
				{
					return Ok(SelectionIndexState::LedgerIncompatible);
				}
				tx.record_database_operation(
					DatabaseOperationKind::FetchOptional,
					DB_INSPECT_SELECTION_INDEX_LABEL,
					Some(PG_INSPECT_SELECTION_INDEX_SQL),
				);
				let row =
					owned_portable_query_as::<(bool, bool, bool)>(PG_INSPECT_SELECTION_INDEX_SQL)
						.bind_validated(qualified_index.quoted().to_string())
						.bind_validated(table.quoted().to_string())
						.fetch_optional(tx.inner.as_mut())
						.await
						.map_err(|error| {
							NativeComponentLedgerError::Database(
								error.with_operation_label(DB_INSPECT_SELECTION_INDEX_LABEL),
							)
						})?;
				Ok(match row {
					None => SelectionIndexState::Missing,
					Some((is_valid, on_expected_table, concurrent_build_in_progress)) => {
						if !is_valid && on_expected_table && !concurrent_build_in_progress {
							SelectionIndexState::AbandonedInvalid
						} else {
							SelectionIndexState::PresentValidOrBusy
						}
					}
				})
			},
		)
		.await
	}

	async fn create_selection_index_concurrently(
		&self,
		create_statement: &AuditedSql,
	) -> Result<(), NativeComponentLedgerError> {
		match self
			.leases
			.control_pool
			.execute_autocommit_statement(
				DB_CREATE_SELECTION_INDEX_CONCURRENTLY_LABEL,
				create_statement,
			)
			.await
		{
			Ok(()) => Ok(()),
			Err(error)
				if error
					.sql_state()
					.is_some_and(|code| code.as_str() == SQLSTATE_DUPLICATE_TABLE) =>
			{
				// Another caller may have created or started creating the same index
				// concurrently; catalog validation decides whether the resulting index matches.
				Ok(())
			}
			Err(error) => Err(NativeComponentLedgerError::Database(error)),
		}
	}

	async fn install_selection_index_schema(
		&self,
		schema: &ComponentSchema<'_>,
	) -> Result<(), NativeComponentLedgerError> {
		run_transaction_write(
			&self.leases.control_pool,
			DB_INSTALL_SELECTION_INDEX_LABEL,
			async |tx| {
				// This owned transaction contains no application callback. A fixed path makes
				// PostgreSQL's catalog expression output independent of the role's search path.
				tx.record_database_operation(
					DatabaseOperationKind::Execute,
					DB_CONFIGURE_INDEX_MIGRATION_LABEL,
					Some(PG_INDEX_MIGRATION_SETTINGS_SQL),
				);
				owned_portable_query(PG_INDEX_MIGRATION_SETTINGS_SQL)
					.bind_validated(format!(
						"{}ms",
						super::parameters::UPGRADE_CONTROL_PIN_WAIT.as_millis()
					))
					.execute(tx.inner.as_mut())
					.await
					.map_err(|error| {
						NativeComponentLedgerError::Database(
							error.with_operation_label(DB_CONFIGURE_INDEX_MIGRATION_LABEL),
						)
					})?;
				self.component_ledger.migrate(&mut *tx, schema).await?;
				Ok(())
			},
		)
		.await
	}
}
