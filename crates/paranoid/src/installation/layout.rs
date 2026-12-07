//! The physical placement of one PostgreSQL installation, derived from its schema name.
//!
//! The application names only the PostgreSQL schema. Paranoid chooses every table, record
//! namespace, and index inside it:
//!
//! - `paranoid_control`: the installation's administrative record, alone in its table;
//! - `paranoid_core`: participants, counters, the component schema ledger, leases, and raw
//!   bytes, each in its own namespace;
//! - `paranoid_queue`: Queue jobs, active deduplication, dead letters, dead-letter originals,
//!   and pauses, with the indexes `paranoid_queue_due`, `paranoid_queue_due_task`,
//!   `paranoid_queue_task_key`, `paranoid_queue_running`, `paranoid_queue_finished`, and
//!   `paranoid_queue_dead_letters`;
//! - `paranoid_fleet`: Once completions, cache epochs, Topic sequences, and subscription
//!   cursors;
//! - `paranoid_app`: every application scope, each in its own namespace.
//!
//! Fresh installations create every index. Existing installations obtain the additive
//! `paranoid_queue_due_task` index when `PgRuntime::start_upgrade` or
//! `PgRuntime::retire_v10` runs; opening and starting an existing installation do not create it.

use std::fmt;

use crate::records::{RecordIdentity, RecordKey, RecordNamespace};

use super::creation::{
	PgNativeFleetScalarStorageFields, PgNativeNamespaceBinding, PgNativeQueueStorageFields,
	PgNativeStorageBindings, PgNativeStorageBindingsFields,
};
use crate::db::{PgIdentifier, PgQualifiedTableName, PgSchemaName};
use crate::installation::control_storage::PgControlStorage;
use crate::records::postgres::PgPointStorage;

/// The derived placement of one installation.
#[derive(Clone)]
pub(crate) struct PgStorageLayout {
	bindings: PgNativeStorageBindings,
}

impl PgStorageLayout {
	/// Derives every table, namespace, and index in `schema`. This performs no database work.
	pub(crate) fn new(schema: &PgSchemaName) -> Self {
		use crate::contract::constants as c;
		let table = |name: &str| {
			PgPointStorage::new(PgQualifiedTableName::new(schema.clone(), identifier(name)))
		};
		let core = table(c::TABLE_PARANOID_CORE);
		let in_core = |name: &[u8]| PgNativeNamespaceBinding::new(core.clone(), namespace(name));
		let bindings = PgNativeStorageBindings::new(PgNativeStorageBindingsFields {
			control: PgControlStorage::new(
				table(c::TABLE_PARANOID_CONTROL),
				RecordIdentity::new(
					namespace(c::NAMESPACE_INSTALLATION),
					RecordKey::new(c::CONTROL_RECORD_KEY.to_vec()),
				),
			),
			participants: in_core(c::NAMESPACE_PARTICIPANTS),
			counters: in_core(c::NAMESPACE_COUNTERS),
			component_schemas: in_core(c::NAMESPACE_COMPONENT_SCHEMAS),
			leases: in_core(c::NAMESPACE_LEASES),
			raw_kv: in_core(c::NAMESPACE_RAW_KV),
			queue: PgNativeQueueStorageFields {
				storage: table(c::TABLE_PARANOID_QUEUE),
				jobs: namespace(c::NAMESPACE_QUEUE_JOBS),
				active_dedupe: namespace(c::NAMESPACE_QUEUE_ACTIVE_DEDUPE),
				dead_letters: namespace(c::NAMESPACE_QUEUE_DEAD_LETTERS),
				dead_letter_originals: namespace(c::NAMESPACE_QUEUE_DEAD_LETTER_ORIGINALS),
				pauses: namespace(c::NAMESPACE_QUEUE_PAUSES),
				due_jobs_index: identifier(c::INDEX_PARANOID_QUEUE_DUE),
				running_jobs_index: identifier(c::INDEX_PARANOID_QUEUE_RUNNING),
				finished_jobs_index: identifier(c::INDEX_PARANOID_QUEUE_FINISHED),
				dead_letters_index: identifier(c::INDEX_PARANOID_QUEUE_DEAD_LETTERS),
			},
			fleet_scalar: PgNativeFleetScalarStorageFields {
				storage: table(c::TABLE_PARANOID_FLEET),
				once_completion: namespace(c::NAMESPACE_FLEET_ONCE_COMPLETION),
				cache_epoch: namespace(c::NAMESPACE_FLEET_CACHE_EPOCH),
				topic_sequence: namespace(c::NAMESPACE_FLEET_TOPIC_SEQUENCE),
				subscription_cursor: namespace(c::NAMESPACE_FLEET_SUBSCRIPTION_CURSOR),
			},
			app: table(c::TABLE_PARANOID_APP),
		})
		.expect("the derived layout has distinct tables, namespaces, and index names");
		Self { bindings }
	}

	pub(crate) fn into_bindings(self) -> PgNativeStorageBindings {
		self.bindings
	}
}

fn identifier(name: &str) -> PgIdentifier {
	PgIdentifier::new(name).expect("a derived layout name is a valid identifier")
}

fn namespace(name: &[u8]) -> RecordNamespace {
	RecordNamespace::new(name.to_vec()).expect("a derived layout namespace is valid")
}

impl fmt::Debug for PgStorageLayout {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str("PgStorageLayout { .. }")
	}
}
