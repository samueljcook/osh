//! Online installation and zero-downtime replacement of record-selection indexes.

use super::PgRuntime;
use crate::contract::constants::{
	DB_CHECK_SELECTION_INDEX_LABEL, DB_CHECK_SELECTION_INDEX_PREDICATE_LABEL,
	DB_CONFIGURE_INDEX_MIGRATION_LABEL, DB_CREATE_SELECTION_INDEX_CONCURRENTLY_LABEL,
	DB_DROP_INVALID_SELECTION_INDEX_LABEL, DB_DROP_RETIRED_SELECTION_INDEX_LABEL,
	DB_INSPECT_SELECTION_INDEX_LABEL, DB_INSTALL_SELECTION_INDEX_LABEL,
	INDEX_SUFFIX_SELECTION_RETIRED, INDEX_SUFFIX_SELECTION_STAGING,
	PG_INDEX_MIGRATION_SETTINGS_SQL, PG_INSPECT_SELECTION_INDEX_SQL,
	PG_SET_LOCAL_PG_CATALOG_SEARCH_PATH_SQL, QUEUE_DEAD_LETTERS_SELECTION_INDEX_COMPONENT,
	QUEUE_DEAD_LETTERS_SELECTION_INDEX_FINGERPRINT, QUEUE_DUE_SELECTION_INDEX_COMPONENT,
	QUEUE_DUE_SELECTION_INDEX_FINGERPRINT, QUEUE_FINISHED_SELECTION_INDEX_COMPONENT,
	QUEUE_FINISHED_SELECTION_INDEX_FINGERPRINT, QUEUE_RUNNING_SELECTION_INDEX_COMPONENT,
	QUEUE_RUNNING_SELECTION_INDEX_FINGERPRINT, QUEUE_TASK_LIST_INDEX_COMPONENT,
	QUEUE_TASK_LIST_INDEX_FINGERPRINT, QUEUE_TASK_SELECTION_INDEX_COMPONENT,
	QUEUE_TASK_SELECTION_INDEX_FINGERPRINT, QUEUE_TASK_SELECTION_INDEX_V2_FINGERPRINT,
	RECORD_EXPIRY_INDEX_COMPONENT, RECORD_EXPIRY_INDEX_FINGERPRINT, SQLSTATE_DUPLICATE_TABLE,
};
use crate::db::{
	AuditedSql, DatabaseError, DatabaseOperationKind, IndexCreationMode, PgIdentifier,
	PgQualifiedTableName, SchemaError, SimpleQuery, TransactionFailure, Tx, owned_portable_query,
	owned_portable_query_as, run_transaction_read, run_transaction_write,
};
use crate::installation::component_ledger::NativeComponentLedgerError;
use crate::installation::{
	ComponentSchema, ComponentSchemaMigration, ComponentSchemaMigrationPlan,
	ComponentSchemaMigrationResult, ComponentSchemaMigrationStep, ComponentSchemaMigrationVersion,
	ComponentSchemaRegistration, ComponentSchemaStatement, ComponentSchemaValidationCheck,
	ComponentSchemaVersion, RecordedComponentSchemaVersion,
};
use crate::queue::postgres::due::{
	dead_letters_index_statement, dead_letters_index_validation_check,
	due_index_legacy_validation_check, due_index_statement, due_index_validation_check,
	finished_index_legacy_validation_check, finished_index_statement,
	finished_index_validation_check, running_index_legacy_validation_check,
	running_index_statement, running_index_validation_check,
	task_due_index_legacy_validation_check, task_due_index_name, task_due_index_statement,
	task_due_index_validation_check,
};

struct LegacyReplacementSpec<'a> {
	staging_name: PgIdentifier,
	retired_name: PgIdentifier,
	create_staging_statement: AuditedSql,
	legacy_target_check: AuditedSql,
	legacy_retired_check: AuditedSql,
	staging_target_check: AuditedSql,
	prior_ledger_version: Option<ComponentSchemaMigrationVersion<'a>>,
}

struct SelectionIndexSpec<'a> {
	table: &'a PgQualifiedTableName,
	index_name: &'a PgIdentifier,
	component: &'static str,
	version: i32,
	fingerprint: &'static str,
	create_statement: AuditedSql,
	target_check: AuditedSql,
	replacement: Option<LegacyReplacementSpec<'a>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum IndexRelationState {
	Missing,
	AbandonedInvalid,
	ValidOnExpectedTable,
	UnexpectedOrBusy,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StagingIndexState {
	Missing,
	AbandonedInvalid,
	ReadyToSwap,
	UnexpectedOrBusy,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RetiredIndexState {
	Absent,
	OwnedDroppable,
	UnexpectedOrBusy,
}

enum SelectionIndexState {
	/// Both the schema ledger entry and the physical index validation checks pass.
	AlreadyValidated {
		cleanup_staging: bool,
		cleanup_retired: bool,
	},
	/// The ledger records an incompatible version or fingerprint; do not touch any index.
	LedgerIncompatible,
	/// No index with the expected name exists on any relation.
	Missing {
		cleanup_staging: bool,
		cleanup_retired: bool,
	},
	/// An invalid index with the expected name exists on the target table and no concurrent
	/// `ShareUpdateExclusiveLock` build holds the table.
	AbandonedInvalid {
		cleanup_staging: bool,
		cleanup_retired: bool,
	},
	/// A valid legacy index exists on the target table and can be replaced concurrently and
	/// swapped atomically under the component schema ledger lock.
	NeedsLegacyReplacement {
		staging: StagingIndexState,
		retired: RetiredIndexState,
	},
	/// Either a valid index exists (which catalog validation will adopt or reject) or an invalid
	/// index exists while a concurrent operation holds `ShareUpdateExclusiveLock` on the table.
	PresentValidOrBusy,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LegacySwapOutcome {
	Swapped,
	PeerAlreadyUpgraded { cleanup_staging: bool },
}

fn companion_index_name(base: &PgIdentifier, suffix: &'static str) -> PgIdentifier {
	PgIdentifier::new(format!("{}{suffix}", base.as_str()))
		.expect("companion selection index identifier is valid")
}

fn rename_index_statement(
	qualified_index: &PgQualifiedTableName,
	new_name: &PgIdentifier,
) -> ComponentSchemaStatement<'static> {
	let sql = crate::audited_sql!(
		"ALTER INDEX {index} RENAME TO {new_name}",
		index = qualified_index,
		new_name = new_name
	);
	ComponentSchemaStatement::from_audited_sql(sql)
		.expect("selection index rename statement is valid")
}

async fn evaluate_catalog_predicate(
	tx: &mut Tx<'_>,
	predicate: &AuditedSql,
) -> Result<bool, NativeComponentLedgerError> {
	let query = SimpleQuery::new()
		.push_sql(crate::audited_sql!("SELECT ("))
		.push_sql(predicate.clone())
		.push_sql(crate::audited_sql!(")"));
	let sql_text = query.as_sql().to_owned();
	tx.record_database_operation(
		DatabaseOperationKind::FetchOne,
		DB_CHECK_SELECTION_INDEX_PREDICATE_LABEL,
		Some(&sql_text),
	);
	let row = query
		.into_raw_sql()
		.fetch_one(tx.inner.as_mut())
		.await
		.map_err(|error| {
			NativeComponentLedgerError::Database(DatabaseError::for_statement(
				DB_CHECK_SELECTION_INDEX_PREDICATE_LABEL,
				&sql_text,
				error,
			))
		})?;
	let matched = sqlx::Row::try_get::<Option<bool>, _>(&row, 0).map_err(|error| {
		NativeComponentLedgerError::Database(DatabaseError::for_statement(
			DB_CHECK_SELECTION_INDEX_PREDICATE_LABEL,
			&sql_text,
			error,
		))
	})?;
	Ok(matched.unwrap_or(false))
}

async fn inspect_index_relation(
	tx: &mut Tx<'_>,
	table: &PgQualifiedTableName,
	qualified_index: &PgQualifiedTableName,
) -> Result<IndexRelationState, NativeComponentLedgerError> {
	tx.record_database_operation(
		DatabaseOperationKind::FetchOptional,
		DB_INSPECT_SELECTION_INDEX_LABEL,
		Some(PG_INSPECT_SELECTION_INDEX_SQL),
	);
	let row = owned_portable_query_as::<(bool, bool, bool)>(PG_INSPECT_SELECTION_INDEX_SQL)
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
		None => IndexRelationState::Missing,
		Some((is_valid, on_expected_table, concurrent_build_in_progress)) => {
			if !is_valid && on_expected_table && !concurrent_build_in_progress {
				IndexRelationState::AbandonedInvalid
			} else if is_valid && on_expected_table {
				IndexRelationState::ValidOnExpectedTable
			} else {
				IndexRelationState::UnexpectedOrBusy
			}
		}
	})
}

async fn inspect_companion_cleanup(
	tx: &mut Tx<'_>,
	spec: &SelectionIndexSpec<'_>,
) -> Result<(bool, bool), NativeComponentLedgerError> {
	let Some(replacement) = &spec.replacement else {
		return Ok((false, false));
	};
	let qualified_staging = PgQualifiedTableName::new(
		spec.table.schema().clone(),
		replacement.staging_name.clone(),
	);
	let qualified_retired = PgQualifiedTableName::new(
		spec.table.schema().clone(),
		replacement.retired_name.clone(),
	);
	let staging = check_owned_droppable_companion(
		tx,
		spec.table,
		&qualified_staging,
		&replacement.staging_target_check,
	)
	.await?;
	let retired = check_owned_droppable_companion(
		tx,
		spec.table,
		&qualified_retired,
		&replacement.legacy_retired_check,
	)
	.await?;
	Ok((staging, retired))
}

async fn check_owned_droppable_companion(
	tx: &mut Tx<'_>,
	table: &PgQualifiedTableName,
	qualified_index: &PgQualifiedTableName,
	owned_check: &AuditedSql,
) -> Result<bool, NativeComponentLedgerError> {
	match inspect_index_relation(tx, table, qualified_index).await? {
		IndexRelationState::Missing | IndexRelationState::UnexpectedOrBusy => Ok(false),
		IndexRelationState::AbandonedInvalid => Ok(true),
		IndexRelationState::ValidOnExpectedTable => {
			evaluate_catalog_predicate(tx, owned_check).await
		}
	}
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
		self.install_single_selection_index(SelectionIndexSpec {
			table,
			index_name: &index,
			component: QUEUE_TASK_LIST_INDEX_COMPONENT,
			version: 1,
			fingerprint: QUEUE_TASK_LIST_INDEX_FINGERPRINT,
			create_statement: list_index::create_index_statement(
				table,
				IndexCreationMode::OnlineConcurrently,
			),
			target_check: list_index::index_validation_check(table),
			replacement: None,
		})
		.await
	}

	/// Creates or replaces the additive Queue task-selection index online
	/// (`CREATE INDEX CONCURRENTLY`), then validates the physical index definition and records
	/// or advances its schema ledger entry.
	pub(super) async fn install_queue_task_index(&self) -> Result<(), NativeComponentLedgerError> {
		let table = self
			.administration
			.native_bindings()
			.queue()
			.storage()
			.table();
		let index = task_due_index_name();
		let staging_name = companion_index_name(&index, INDEX_SUFFIX_SELECTION_STAGING);
		let retired_name = companion_index_name(&index, INDEX_SUFFIX_SELECTION_RETIRED);
		self.install_single_selection_index(SelectionIndexSpec {
			table,
			index_name: &index,
			component: QUEUE_TASK_SELECTION_INDEX_COMPONENT,
			version: 2,
			fingerprint: QUEUE_TASK_SELECTION_INDEX_V2_FINGERPRINT,
			create_statement: task_due_index_statement(
				table,
				&index,
				IndexCreationMode::OnlineConcurrently,
			),
			target_check: task_due_index_validation_check(table, &index),
			replacement: Some(LegacyReplacementSpec {
				create_staging_statement: task_due_index_statement(
					table,
					&staging_name,
					IndexCreationMode::OnlineConcurrently,
				),
				legacy_target_check: task_due_index_legacy_validation_check(table, &index),
				legacy_retired_check: task_due_index_legacy_validation_check(table, &retired_name),
				staging_target_check: task_due_index_validation_check(table, &staging_name),
				staging_name,
				retired_name,
				prior_ledger_version: Some(ComponentSchemaMigrationVersion::new(
					1,
					QUEUE_TASK_SELECTION_INDEX_FINGERPRINT,
				)),
			}),
		})
		.await
	}

	/// Upgrades legacy ambient-collation Queue selection indexes (`due`, `running`, `finished`)
	/// online to `COLLATE pg_catalog."C"` with explicit `pg_catalog.*_ops` operator classes, and
	/// validates the dead-letters selection index definition.
	pub(super) async fn install_queue_selection_indexes(
		&self,
	) -> Result<(), NativeComponentLedgerError> {
		let queue = self.administration.native_bindings().queue();
		let table = queue.storage().table();
		let indexes = queue.selection_indexes();

		let due_staging = companion_index_name(indexes.due, INDEX_SUFFIX_SELECTION_STAGING);
		let due_retired = companion_index_name(indexes.due, INDEX_SUFFIX_SELECTION_RETIRED);
		self.install_single_selection_index(SelectionIndexSpec {
			table,
			index_name: indexes.due,
			component: QUEUE_DUE_SELECTION_INDEX_COMPONENT,
			version: 1,
			fingerprint: QUEUE_DUE_SELECTION_INDEX_FINGERPRINT,
			create_statement: due_index_statement(
				table,
				indexes.due,
				IndexCreationMode::OnlineConcurrently,
			),
			target_check: due_index_validation_check(table, indexes.due),
			replacement: Some(LegacyReplacementSpec {
				create_staging_statement: due_index_statement(
					table,
					&due_staging,
					IndexCreationMode::OnlineConcurrently,
				),
				legacy_target_check: due_index_legacy_validation_check(table, indexes.due),
				legacy_retired_check: due_index_legacy_validation_check(table, &due_retired),
				staging_target_check: due_index_validation_check(table, &due_staging),
				staging_name: due_staging,
				retired_name: due_retired,
				prior_ledger_version: None,
			}),
		})
		.await?;

		let running_staging = companion_index_name(indexes.running, INDEX_SUFFIX_SELECTION_STAGING);
		let running_retired = companion_index_name(indexes.running, INDEX_SUFFIX_SELECTION_RETIRED);
		self.install_single_selection_index(SelectionIndexSpec {
			table,
			index_name: indexes.running,
			component: QUEUE_RUNNING_SELECTION_INDEX_COMPONENT,
			version: 1,
			fingerprint: QUEUE_RUNNING_SELECTION_INDEX_FINGERPRINT,
			create_statement: running_index_statement(
				table,
				indexes.running,
				IndexCreationMode::OnlineConcurrently,
			),
			target_check: running_index_validation_check(table, indexes.running),
			replacement: Some(LegacyReplacementSpec {
				create_staging_statement: running_index_statement(
					table,
					&running_staging,
					IndexCreationMode::OnlineConcurrently,
				),
				legacy_target_check: running_index_legacy_validation_check(table, indexes.running),
				legacy_retired_check: running_index_legacy_validation_check(
					table,
					&running_retired,
				),
				staging_target_check: running_index_validation_check(table, &running_staging),
				staging_name: running_staging,
				retired_name: running_retired,
				prior_ledger_version: None,
			}),
		})
		.await?;

		let finished_staging =
			companion_index_name(indexes.finished, INDEX_SUFFIX_SELECTION_STAGING);
		let finished_retired =
			companion_index_name(indexes.finished, INDEX_SUFFIX_SELECTION_RETIRED);
		self.install_single_selection_index(SelectionIndexSpec {
			table,
			index_name: indexes.finished,
			component: QUEUE_FINISHED_SELECTION_INDEX_COMPONENT,
			version: 1,
			fingerprint: QUEUE_FINISHED_SELECTION_INDEX_FINGERPRINT,
			create_statement: finished_index_statement(
				table,
				indexes.finished,
				IndexCreationMode::OnlineConcurrently,
			),
			target_check: finished_index_validation_check(table, indexes.finished),
			replacement: Some(LegacyReplacementSpec {
				create_staging_statement: finished_index_statement(
					table,
					&finished_staging,
					IndexCreationMode::OnlineConcurrently,
				),
				legacy_target_check: finished_index_legacy_validation_check(
					table,
					indexes.finished,
				),
				legacy_retired_check: finished_index_legacy_validation_check(
					table,
					&finished_retired,
				),
				staging_target_check: finished_index_validation_check(table, &finished_staging),
				staging_name: finished_staging,
				retired_name: finished_retired,
				prior_ledger_version: None,
			}),
		})
		.await?;

		self.install_single_selection_index(SelectionIndexSpec {
			table,
			index_name: indexes.dead_letters,
			component: QUEUE_DEAD_LETTERS_SELECTION_INDEX_COMPONENT,
			version: 1,
			fingerprint: QUEUE_DEAD_LETTERS_SELECTION_INDEX_FINGERPRINT,
			create_statement: dead_letters_index_statement(
				table,
				indexes.dead_letters,
				IndexCreationMode::OnlineConcurrently,
			),
			target_check: dead_letters_index_validation_check(table, indexes.dead_letters),
			replacement: None,
		})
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
			self.install_single_selection_index(SelectionIndexSpec {
				table,
				index_name: &index,
				component: RECORD_EXPIRY_INDEX_COMPONENT,
				version: 1,
				fingerprint: RECORD_EXPIRY_INDEX_FINGERPRINT,
				create_statement: record_expiry_index_statement(
					table,
					&index,
					IndexCreationMode::OnlineConcurrently,
				),
				target_check: record_expiry_index_check(table, &index),
				replacement: None,
			})
			.await?;
		}
		Ok(())
	}

	async fn install_single_selection_index(
		&self,
		spec: SelectionIndexSpec<'_>,
	) -> Result<(), NativeComponentLedgerError> {
		let checks = [
			ComponentSchemaValidationCheck::from_audited_boolean_expression(
				spec.target_check.clone(),
			)
			.expect("selection index catalog check is one fixed expression"),
		];
		let instance_key = spec.table.quoted().to_string();
		let current_version = ComponentSchemaVersion {
			component: spec.component,
			instance_key: &instance_key,
			version: spec.version,
			fingerprint: spec.fingerprint,
		};
		let migrations_no_swap: Vec<ComponentSchemaMigration<'_>> = spec
			.replacement
			.as_ref()
			.and_then(|replacement| replacement.prior_ledger_version)
			.map(|from| {
				ComponentSchemaMigration::new(
					ComponentSchemaMigrationStep {
						from,
						to: ComponentSchemaMigrationVersion::from(current_version),
					},
					&[],
				)
			})
			.into_iter()
			.collect();
		let schema_no_swap =
			ComponentSchema::new(current_version, &[], &migrations_no_swap, &checks)
				.expect("selection index schema is complete");

		let qualified_target =
			PgQualifiedTableName::new(spec.table.schema().clone(), spec.index_name.clone());
		match self
			.inspect_selection_index_state(&spec, &qualified_target, &schema_no_swap)
			.await?
		{
			SelectionIndexState::AlreadyValidated {
				cleanup_staging,
				cleanup_retired,
			} => {
				self.cleanup_companion_indexes(&spec, cleanup_staging, cleanup_retired)
					.await?;
				return Ok(());
			}
			SelectionIndexState::LedgerIncompatible | SelectionIndexState::PresentValidOrBusy => {}
			SelectionIndexState::AbandonedInvalid {
				cleanup_staging,
				cleanup_retired,
			} => {
				self.drop_selection_index_concurrently(
					DB_DROP_INVALID_SELECTION_INDEX_LABEL,
					&qualified_target,
				)
				.await?;
				self.cleanup_companion_indexes(&spec, cleanup_staging, cleanup_retired)
					.await?;
				self.create_selection_index_concurrently(&spec.create_statement)
					.await?;
			}
			SelectionIndexState::Missing {
				cleanup_staging,
				cleanup_retired,
			} => {
				self.cleanup_companion_indexes(&spec, cleanup_staging, cleanup_retired)
					.await?;
				self.create_selection_index_concurrently(&spec.create_statement)
					.await?;
			}
			SelectionIndexState::NeedsLegacyReplacement { staging, retired } => {
				let replacement = spec
					.replacement
					.as_ref()
					.expect("legacy replacement state requires replacement specification");
				let qualified_staging = PgQualifiedTableName::new(
					spec.table.schema().clone(),
					replacement.staging_name.clone(),
				);
				let qualified_retired = PgQualifiedTableName::new(
					spec.table.schema().clone(),
					replacement.retired_name.clone(),
				);
				match retired {
					RetiredIndexState::Absent => {}
					RetiredIndexState::OwnedDroppable => {
						self.drop_selection_index_concurrently(
							DB_DROP_RETIRED_SELECTION_INDEX_LABEL,
							&qualified_retired,
						)
						.await?;
					}
					RetiredIndexState::UnexpectedOrBusy => {
						return Err(NativeComponentLedgerError::Schema(SchemaError::mismatch(
							"an unexpected or busy relation occupies the retired Queue selection index name",
						)));
					}
				}
				match staging {
					StagingIndexState::Missing => {
						self.create_selection_index_concurrently(
							&replacement.create_staging_statement,
						)
						.await?;
					}
					StagingIndexState::AbandonedInvalid => {
						self.drop_selection_index_concurrently(
							DB_DROP_INVALID_SELECTION_INDEX_LABEL,
							&qualified_staging,
						)
						.await?;
						self.create_selection_index_concurrently(
							&replacement.create_staging_statement,
						)
						.await?;
					}
					StagingIndexState::ReadyToSwap => {}
					StagingIndexState::UnexpectedOrBusy => {
						return Err(NativeComponentLedgerError::Schema(SchemaError::mismatch(
							"an unexpected or busy relation occupies the staging Queue selection index name",
						)));
					}
				}
				let swap_statements = [
					rename_index_statement(&qualified_target, &replacement.retired_name),
					rename_index_statement(&qualified_staging, spec.index_name),
				];
				let migrations_with_swap: Vec<ComponentSchemaMigration<'_>> = replacement
					.prior_ledger_version
					.map(|from| {
						ComponentSchemaMigration::new(
							ComponentSchemaMigrationStep {
								from,
								to: ComponentSchemaMigrationVersion::from(current_version),
							},
							&swap_statements,
						)
					})
					.into_iter()
					.collect();
				let schema_with_swap = ComponentSchema::new(
					current_version,
					&swap_statements,
					&migrations_with_swap,
					&checks,
				)
				.expect("selection index swap schema is complete");

				let outcome = self
					.swap_legacy_selection_index_and_record_schema(
						&spec,
						replacement,
						&schema_no_swap,
						&schema_with_swap,
					)
					.await?;
				match outcome {
					LegacySwapOutcome::Swapped => {
						self.drop_selection_index_concurrently(
							DB_DROP_RETIRED_SELECTION_INDEX_LABEL,
							&qualified_retired,
						)
						.await?;
					}
					LegacySwapOutcome::PeerAlreadyUpgraded { cleanup_staging } => {
						self.cleanup_companion_indexes(&spec, cleanup_staging, false)
							.await?;
					}
				}
				return Ok(());
			}
		}

		self.install_selection_index_schema(&schema_no_swap).await
	}

	async fn cleanup_companion_indexes(
		&self,
		spec: &SelectionIndexSpec<'_>,
		cleanup_staging: bool,
		cleanup_retired: bool,
	) -> Result<(), NativeComponentLedgerError> {
		let Some(replacement) = &spec.replacement else {
			return Ok(());
		};
		if cleanup_retired {
			let qualified_retired = PgQualifiedTableName::new(
				spec.table.schema().clone(),
				replacement.retired_name.clone(),
			);
			self.drop_selection_index_concurrently(
				DB_DROP_RETIRED_SELECTION_INDEX_LABEL,
				&qualified_retired,
			)
			.await?;
		}
		if cleanup_staging {
			let qualified_staging = PgQualifiedTableName::new(
				spec.table.schema().clone(),
				replacement.staging_name.clone(),
			);
			self.drop_selection_index_concurrently(
				DB_DROP_RETIRED_SELECTION_INDEX_LABEL,
				&qualified_staging,
			)
			.await?;
		}
		Ok(())
	}

	async fn inspect_selection_index_state(
		&self,
		spec: &SelectionIndexSpec<'_>,
		qualified_target: &PgQualifiedTableName,
		schema: &ComponentSchema<'_>,
	) -> Result<SelectionIndexState, NativeComponentLedgerError> {
		let steps = schema.migration_steps();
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
					Ok(()) => {
						let (cleanup_staging, cleanup_retired) =
							inspect_companion_cleanup(tx, spec).await?;
						return Ok(SelectionIndexState::AlreadyValidated {
							cleanup_staging,
							cleanup_retired,
						});
					}
					Err(error)
						if matches!(error, NativeComponentLedgerError::Schema(_))
							&& !error.involves_database_failure() => {}
					Err(error) => return Err(error),
				}
				let recorded = match self.component_ledger.fetch(&mut *tx, schema).await? {
					ComponentSchemaRegistration::Absent => None,
					ComponentSchemaRegistration::Recorded {
						version,
						fingerprint,
					} => Some(RecordedComponentSchemaVersion {
						version,
						fingerprint,
					}),
				};
				let Ok(plan) = schema.plan(recorded, &steps) else {
					return Ok(SelectionIndexState::LedgerIncompatible);
				};
				let can_swap_legacy = matches!(
					plan,
					ComponentSchemaMigrationPlan::FreshInstall
						| ComponentSchemaMigrationPlan::Upgrade { .. }
				);
				let target_relation =
					inspect_index_relation(tx, spec.table, qualified_target).await?;
				match target_relation {
					IndexRelationState::Missing => {
						let (cleanup_staging, cleanup_retired) =
							inspect_companion_cleanup(tx, spec).await?;
						Ok(SelectionIndexState::Missing {
							cleanup_staging,
							cleanup_retired,
						})
					}
					IndexRelationState::AbandonedInvalid => {
						let (cleanup_staging, cleanup_retired) =
							inspect_companion_cleanup(tx, spec).await?;
						Ok(SelectionIndexState::AbandonedInvalid {
							cleanup_staging,
							cleanup_retired,
						})
					}
					IndexRelationState::ValidOnExpectedTable => {
						let Some(replacement) = &spec.replacement else {
							return Ok(SelectionIndexState::PresentValidOrBusy);
						};
						if !can_swap_legacy {
							return Ok(SelectionIndexState::PresentValidOrBusy);
						}
						if !evaluate_catalog_predicate(tx, &replacement.legacy_target_check).await?
						{
							return Ok(SelectionIndexState::PresentValidOrBusy);
						}
						let qualified_staging = PgQualifiedTableName::new(
							spec.table.schema().clone(),
							replacement.staging_name.clone(),
						);
						let staging =
							match inspect_index_relation(tx, spec.table, &qualified_staging).await?
							{
								IndexRelationState::Missing => StagingIndexState::Missing,
								IndexRelationState::AbandonedInvalid => {
									StagingIndexState::AbandonedInvalid
								}
								IndexRelationState::ValidOnExpectedTable => {
									if evaluate_catalog_predicate(
										tx,
										&replacement.staging_target_check,
									)
									.await?
									{
										StagingIndexState::ReadyToSwap
									} else {
										StagingIndexState::UnexpectedOrBusy
									}
								}
								IndexRelationState::UnexpectedOrBusy => {
									StagingIndexState::UnexpectedOrBusy
								}
							};
						let qualified_retired = PgQualifiedTableName::new(
							spec.table.schema().clone(),
							replacement.retired_name.clone(),
						);
						let retired =
							match inspect_index_relation(tx, spec.table, &qualified_retired).await?
							{
								IndexRelationState::Missing => RetiredIndexState::Absent,
								IndexRelationState::AbandonedInvalid => {
									RetiredIndexState::OwnedDroppable
								}
								IndexRelationState::ValidOnExpectedTable => {
									if evaluate_catalog_predicate(
										tx,
										&replacement.legacy_retired_check,
									)
									.await?
									{
										RetiredIndexState::OwnedDroppable
									} else {
										RetiredIndexState::UnexpectedOrBusy
									}
								}
								IndexRelationState::UnexpectedOrBusy => {
									RetiredIndexState::UnexpectedOrBusy
								}
							};
						Ok(SelectionIndexState::NeedsLegacyReplacement { staging, retired })
					}
					IndexRelationState::UnexpectedOrBusy => {
						Ok(SelectionIndexState::PresentValidOrBusy)
					}
				}
			},
		)
		.await
	}

	async fn drop_selection_index_concurrently(
		&self,
		label: &'static str,
		qualified_index: &PgQualifiedTableName,
	) -> Result<(), NativeComponentLedgerError> {
		let drop_sql = crate::audited_sql!(
			"DROP INDEX CONCURRENTLY IF EXISTS {index}",
			index = qualified_index
		);
		self.leases
			.control_pool
			.execute_autocommit_statement(label, &drop_sql)
			.await
			.map_err(NativeComponentLedgerError::Database)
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

	async fn swap_legacy_selection_index_and_record_schema(
		&self,
		spec: &SelectionIndexSpec<'_>,
		replacement: &LegacyReplacementSpec<'_>,
		schema_no_swap: &ComponentSchema<'_>,
		schema_with_swap: &ComponentSchema<'_>,
	) -> Result<LegacySwapOutcome, NativeComponentLedgerError> {
		run_transaction_write(
			&self.leases.control_pool,
			DB_INSTALL_SELECTION_INDEX_LABEL,
			async |tx| {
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
				let qualified_staging = PgQualifiedTableName::new(
					spec.table.schema().clone(),
					replacement.staging_name.clone(),
				);
				if evaluate_catalog_predicate(tx, &spec.target_check).await? {
					self.component_ledger
						.migrate(&mut *tx, schema_no_swap)
						.await?;
					let cleanup_staging = check_owned_droppable_companion(
						tx,
						spec.table,
						&qualified_staging,
						&replacement.staging_target_check,
					)
					.await?;
					return Ok(LegacySwapOutcome::PeerAlreadyUpgraded { cleanup_staging });
				}
				if !evaluate_catalog_predicate(tx, &replacement.legacy_target_check).await? {
					return Err(NativeComponentLedgerError::Schema(SchemaError::mismatch(
						"Queue selection index no longer matches the expected legacy definition",
					)));
				}
				if !evaluate_catalog_predicate(tx, &replacement.staging_target_check).await? {
					return Err(NativeComponentLedgerError::Schema(SchemaError::mismatch(
						"staging Queue selection index does not match the target definition",
					)));
				}
				let result = self
					.component_ledger
					.migrate(&mut *tx, schema_with_swap)
					.await?;
				Ok(match result {
					ComponentSchemaMigrationResult::FreshInstall { .. }
					| ComponentSchemaMigrationResult::Upgraded { .. } => LegacySwapOutcome::Swapped,
					ComponentSchemaMigrationResult::AlreadyCurrent { .. }
					| ComponentSchemaMigrationResult::AlreadyCompatible { .. } => {
						let cleanup_staging = check_owned_droppable_companion(
							tx,
							spec.table,
							&qualified_staging,
							&replacement.staging_target_check,
						)
						.await?;
						LegacySwapOutcome::PeerAlreadyUpgraded { cleanup_staging }
					}
				})
			},
		)
		.await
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
