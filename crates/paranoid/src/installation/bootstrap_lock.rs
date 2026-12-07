use crate::db::{DatabaseError, DatabaseOperationKind, WriteTx, owned_portable_query};

/// Taking the installation lock failed.
#[derive(Debug, thiserror::Error)]
pub(crate) enum BootstrapError {
	/// A database operation failed.
	#[error("database work failed")]
	Database(#[from] DatabaseError),
}

use crate::contract::constants::{
	DB_INSTALLATION_ACQUIRE_TRANSACTION_LOCK_LABEL as ACQUIRE_TRANSACTION_LOCK_LABEL,
	INSTALLATION_BOOTSTRAP_LOCK_CLASS_ID as ADVISORY_LOCK_CLASS_ID,
	INSTALLATION_BOOTSTRAP_LOCK_OBJECT_ID as ADVISORY_LOCK_OBJECT_ID,
};

pub(crate) async fn acquire_transaction_lock(tx: &mut WriteTx<'_>) -> Result<(), BootstrapError> {
	let statement = "SELECT pg_catalog.pg_advisory_xact_lock($1, $2)";
	tx.record_database_operation(
		DatabaseOperationKind::Execute,
		ACQUIRE_TRANSACTION_LOCK_LABEL,
		Some(statement),
	);
	owned_portable_query(statement)
		.bind_validated(ADVISORY_LOCK_CLASS_ID)
		.bind_validated(ADVISORY_LOCK_OBJECT_ID)
		.execute(tx.inner.as_mut())
		.await
		.map_err(|error| error.with_operation_label(ACQUIRE_TRANSACTION_LOCK_LABEL))?;
	Ok(())
}
