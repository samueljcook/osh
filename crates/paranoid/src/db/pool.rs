use super::transaction_ending::{PendingTransactionEnding, TransactionEndingReceipt};
use super::{
	DatabaseError, DatabaseOperationKind, DatabaseOperationObserver, TransactionError,
	TransactionPhase,
};
use crate::contract::constants::{
	DB_BEGIN_READ_ONLY_SQL as BEGIN_READ_ONLY_SQL,
	DB_BEGIN_TRANSACTION_LABEL as BEGIN_TRANSACTION_LABEL,
	DB_BEGIN_WRITE_POOL_SQL as BEGIN_WRITE_POOL_SQL, DB_CONNECT_LABEL as CONNECT_LABEL,
	DB_TX_COMMIT_ABANDONED_STATE_MUTATION_LABEL as COMMIT_ABANDONED_STATE_MUTATION_LABEL,
	DB_TX_COMMIT_LABEL as COMMIT_LABEL,
	DB_TX_DISCARD_INTERRUPTED_STATEMENT_LABEL as DISCARD_INTERRUPTED_STATEMENT_LABEL,
	DB_TX_ROLLBACK_ABANDONED_STATE_MUTATION_LABEL as ROLLBACK_ABANDONED_STATE_MUTATION_LABEL,
	DB_TX_ROLLBACK_LABEL as ROLLBACK_LABEL,
};
use crate::runtime::local_admission::RuntimeTransactionPermit;
use primitives_rs::id::time_sortable::SortableId;
use sqlx::PgPool;
use sqlx::postgres::PgConnectOptions;
use std::collections::HashMap;
use std::fmt;
use std::marker::PhantomData;
use std::num::NonZeroU64;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

mod application_executor;
mod config;
mod connection;
mod control_tracker;
mod owned_transaction;
mod registration;
mod statement_state;

pub use config::{ConnectError, DatabaseTls, PoolConfig, PoolConfigError};
use config::{
	client_connection_check_interval_millis, pg_pool_options_from_validated,
	validate_and_build_connect_options,
};
use connection::{
	AutocommitCancelContext, AutocommitConnection, ConnectionReserve, acquire_pool_connection,
	format_autocommit_cancel_marker,
};
pub(crate) use control_tracker::RunningTransactionControl;
use control_tracker::TransactionControlTracker;
pub(crate) use owned_transaction::OwnedTransaction;
use owned_transaction::{BeginOwnedTransactionInput, record_transaction_control};
pub(crate) use registration::{LeaseCallerRetentionError, OwnedTransactionRegistration};
use statement_state::{
	AbandonedStateMutationError, InterruptedStatementDiscardError, StateMutationTracker,
	StatementInterruption,
};
pub(crate) use statement_state::{
	StateMutationCompletion, StatementInterruptionGuard, StatementInterruptionMarker,
};

/// Paranoid-owned, SQLx-backed Postgres pool.
///
/// Paranoid constructs this pool through [`Pool::connect`] so Paranoid-owned DB
/// primitives share one conservative connection configuration. A `&Pool` is a
/// [`sqlx::Executor`], so applications run app-owned SQL on the same pool, one
/// statement per pooled connection, and may use Paranoid's portable query
/// constructors or [`unparameterized_simple_query`](super::unparameterized_simple_query).
/// Extended-protocol queries and metadata operations require an owned transaction; a pool
/// rejects them before acquiring a connection.
///
/// If an application drops a query future after it sends a statement on a bare pool,
/// PostgreSQL can finish the statement and commit its writes. The statement can occupy a
/// pool connection until it finishes. Use an owned transaction when abandoning the work
/// before commit must roll back its writes.
///
/// Application SQL on a pool must not start or end a transaction, and it must not run a
/// prepared statement with `EXECUTE`, as in a [`Tx`]: a transaction that the SQL left open
/// would stay on the pooled connection for the next user of that connection. Such a request
/// is rejected before any of its statements execute.
/// The check reads an ordinary string constant that contains a backslash both with and without
/// backslash escapes because the `standard_conforming_strings` setting decides where such a
/// constant ends, and it rejects the request when either reading starts or ends a transaction.
/// Write such text as an `E'…'` constant, or bind it as a value.
///
/// Paranoid's operations run in transactions, so they need a direct connection to PostgreSQL
/// or a pooler in transaction pooling mode. A pooler in statement pooling mode does not
/// support them; see the [`db`](crate::db) module documentation.
///
/// `Pool` does not imply any particular database privileges. It is the neutral
/// Paranoid DB handle type.
#[derive(Clone)]
pub struct Pool {
	inner: PgPool,
	connect_options: Arc<PgConnectOptions>,
	runtime: tokio::runtime::Handle,
	client_connection_check_interval_millis: u32,
	transaction_control: Arc<TransactionControlTracker>,
	operation_observer: Option<DatabaseOperationObserver>,
	/// Shared connection reserve for views created through [`WritePool::clone_leaving_one_connection_free`].
	connection_reserve: ConnectionReserve,
}

/// Paranoid-owned Postgres pool for APIs that require write authority.
///
/// `WritePool` is a Rust API marker over the credentials used to connect. It
/// does not inspect, reduce, or enforce Postgres privileges. Construct it with a
/// connection URL for a database role with the privileges required by the write
/// APIs that you intend to call.
///
/// A `WritePool` can be passed to APIs that take [`Pool`] because a
/// write-marked handle is also a valid neutral DB handle. A plain [`Pool`]
/// cannot be passed to APIs that require `WritePool`. A `&WritePool` is a
/// [`sqlx::Executor`] that behaves like a `&Pool`.
#[derive(Clone)]
pub struct WritePool {
	pub(super) pool: Pool,
}

/// Paranoid-owned, SQLx-backed Postgres transaction.
///
/// A `&mut Tx` is a [`sqlx::Executor`], so applications run app-owned SQL in the
/// transaction, where it commits or rolls back with Paranoid-owned operations.
/// Paranoid's portable query constructors are optional helpers for
/// app-owned SQL that should stay portable to transaction-mode connection
/// poolers.
///
/// A transaction that drops before [`commit`](Tx::commit) or [`rollback`](Tx::rollback)
/// closes its connection instead of returning it to the pool because a statement of the
/// transaction can still be running on that connection. The pool opens a replacement
/// connection for later operations. Closing the connection does not cancel a statement that
/// the database is running; the statement ends when PostgreSQL next checks the connection,
/// which it does between statements and, when the `client_connection_check_interval` setting
/// is positive, while a statement runs or waits for a lock. Every transaction that Paranoid
/// begins sets that setting to [`PoolConfig::client_connection_check_interval`] with
/// `SET LOCAL`, so a statement of an abandoned transaction ends within that interval, not at
/// once. Application SQL that runs on a bare `&Pool` outside a transaction is not covered.
///
/// The `COMMIT` or `ROLLBACK` that [`commit`](Tx::commit) or [`rollback`](Tx::rollback) sends
/// is the exception: once Paranoid has sent it, it runs to its end even when the caller drops
/// the future, and only then does the connection return to the pool. A pooler between
/// Paranoid and PostgreSQL therefore never sees the client disconnect while the statement is
/// in flight. The caller of a dropped future learns nothing about the outcome.
///
/// Use this handle's consuming `commit` and `rollback` methods for whole-transaction
/// completion. Application SQL may use savepoints but must not start, end, chain, or prepare
/// the owned transaction for two-phase completion, and it must not run a prepared statement,
/// with `EXECUTE` or with a prepared statement handle because such a statement's text is
/// not visible to Paranoid. Such requests are rejected before any of their statements
/// execute. Starting another transaction requires another Rust handle.
/// The check reads an ordinary string constant that contains a backslash both with and without
/// backslash escapes because the `standard_conforming_strings` setting decides where such a
/// constant ends, and it rejects the request when either reading starts or ends a transaction.
/// Write such text as an `E'…'` constant, or bind it as a value.
///
/// `Tx` does not imply any particular database privileges. It is the neutral
/// Paranoid transaction handle type.
pub struct Tx<'tx> {
	pub(crate) inner: OwnedTransaction,
	pool: PhantomData<&'tx Pool>,
	operation_observer: Option<DatabaseOperationObserver>,
	state_mutations: Arc<StateMutationTracker>,
	interrupted_statement: Arc<StatementInterruption>,
	/// Retained across application SQL: invalidating a pin must not permit mixed generations.
	native_generations: HashMap<SortableId, NonZeroU64>,
}

/// Paranoid-owned Postgres transaction for APIs that require write authority.
///
/// Like [`WritePool`], this is a Rust API marker over the connection
/// credentials that created the transaction. It does not inspect or enforce
/// Postgres privileges. A `&mut WriteTx` is a [`sqlx::Executor`] that behaves
/// like a `&mut Tx`.
pub struct WriteTx<'tx> {
	pub(super) tx: Tx<'tx>,
}

impl Pool {
	/// Opens a Paranoid-owned Postgres pool.
	pub async fn connect(config: PoolConfig) -> Result<Self, ConnectError> {
		let connect_options = validate_and_build_connect_options(&config)?;
		let pool_options = pg_pool_options_from_validated(&config);
		let client_connection_check_interval_millis =
			client_connection_check_interval_millis(&config);
		let runtime = tokio::runtime::Handle::current();
		let inner = pool_options
			.connect_with(connect_options.clone())
			.await
			.map_err(|error| DatabaseError::for_connection(CONNECT_LABEL, error))?;
		let work_connection_count = usize::try_from(
			inner
				.options()
				.get_max_connections()
				.saturating_sub(1)
				.max(1),
		)
		.expect("a connection count fits in usize");
		Ok(Self {
			inner,
			connect_options: Arc::new(connect_options),
			runtime,
			client_connection_check_interval_millis,
			transaction_control: Arc::default(),
			operation_observer: None,
			connection_reserve: ConnectionReserve::Unrestricted(Arc::new(
				tokio::sync::Semaphore::new(work_connection_count),
			)),
		})
	}

	/// Closes the underlying connection pool, as `sqlx`'s `close` does: it stops the pool from
	/// handing out connections, waits for every checked-out connection to be returned, and then
	/// closes every connection. Clones of this pool share the same underlying pool and are
	/// closed with it.
	///
	/// A `BEGIN`, `COMMIT`, or `ROLLBACK` that Paranoid has sent runs to its end even when its
	/// caller dropped the future, so `close` also waits for those statements' answers. A
	/// connection with an unanswered statement keeps `close` waiting until the operating system
	/// ends that connection.
	pub async fn close(&self) {
		self.inner.close().await;
	}

	/// The transaction-control statements of this pool that are running now.
	pub(crate) fn running_transaction_control(&self) -> RunningTransactionControl {
		self.transaction_control.running_statements()
	}

	/// Starts an explicit READ COMMITTED, READ ONLY Postgres transaction. PostgreSQL rejects a
	/// write in it with SQLSTATE 25006. Application executor calls check transaction-control
	/// SQL and reject prepared statement handles before sending an application query.
	pub async fn begin_transaction(&self) -> Result<Tx<'_>, DatabaseError> {
		self.begin_transaction_with(BEGIN_READ_ONLY_SQL, None, None)
			.await
	}

	/// Runs `work_fn` inside a `READ COMMITTED`, `READ ONLY` transaction begun from this pool,
	/// and ends that transaction with an explicit rollback so that the pooled connection returns
	/// to the pool instead of closing on drop.
	///
	/// PostgreSQL rejects any write inside the transaction with SQLSTATE 25006. Dropping the
	/// returned future while `work_fn` runs drops the transaction and closes its connection, as
	/// [`Tx`] documents.
	pub async fn run_read_transaction<R, E>(
		&self,
		work_fn: impl AsyncFnOnce(&mut Tx<'_>) -> Result<R, E>,
	) -> Result<R, TransactionError<E>> {
		let mut tx = self
			.begin_transaction()
			.await
			.map_err(TransactionError::Begin)?;
		match work_fn(&mut tx).await {
			Ok(value) => {
				tx.rollback().await.map_err(TransactionError::Rollback)?;
				Ok(value)
			}
			Err(error) => Err(rollback_failed_user_transaction(tx, error).await),
		}
	}

	/// Begins a READ ONLY transaction, as [`begin_transaction`](Self::begin_transaction) does,
	/// for the Paranoid operation `transaction_label`, which names the transaction in an
	/// observer's records.
	pub(crate) async fn begin_labeled_transaction(
		&self,
		transaction_label: &'static str,
	) -> Result<Tx<'_>, DatabaseError> {
		self.begin_transaction_with(BEGIN_READ_ONLY_SQL, None, Some(transaction_label))
			.await
	}

	async fn begin_transaction_with(
		&self,
		begin_statement: &'static str,
		registration: Option<OwnedTransactionRegistration>,
		transaction_label: Option<&'static str>,
	) -> Result<Tx<'_>, DatabaseError> {
		// The transaction holds a copy of the observer that carries the transaction's pending
		// statement fault and label.
		let (operation_observer, pending_statement_fault) = match &self.operation_observer {
			Some(operation_observer) => {
				let (operation_observer, pending_statement_fault) =
					operation_observer.for_transaction(transaction_label);
				(Some(operation_observer), Some(pending_statement_fault))
			}
			None => (None, None),
		};
		let recorded = record_transaction_control(
			operation_observer.as_ref(),
			DatabaseOperationKind::BeginTransaction,
			BEGIN_TRANSACTION_LABEL,
			Some(begin_statement),
		);
		let begun = match recorded {
			Ok(()) => {
				OwnedTransaction::begin(BeginOwnedTransactionInput {
					pool: &self.inner,
					runtime: self.runtime.clone(),
					transaction_connections: self.connection_reserve.reserved_semaphore(),
					transaction_control: &self.transaction_control,
					begin_statement,
					client_connection_check_interval_millis: self
						.client_connection_check_interval_millis,
					pending_statement_fault,
					registration,
				})
				.await
			}
			// The fault hook failed the begin, so Paranoid acquires no connection and no
			// transaction exists.
			Err(fault) => {
				let error = OwnedTransaction::begin_error(begin_statement, fault);
				if let Some(registration) = &registration {
					registration.publish_failure(&error);
				}
				Err(error)
			}
		};
		let inner = begun?;
		Ok(Tx {
			inner,
			pool: PhantomData,
			native_generations: HashMap::new(),
			operation_observer,
			state_mutations: Arc::default(),
			interrupted_statement: Arc::new(StatementInterruption::new()),
		})
	}

	/// Returns a clone of this pool that records its application executor calls and
	/// Paranoid database operations in `operation_observer`.
	///
	/// Tests use this to assert how many Postgres operations a Paranoid operation performs
	/// and, with [`DatabaseOperationObserver::with_operation_fault_hook`], to make chosen
	/// operations fail.
	pub fn clone_with_database_operation_observer(
		&self,
		operation_observer: DatabaseOperationObserver,
	) -> Self {
		Self {
			inner: self.inner.clone(),
			connect_options: Arc::clone(&self.connect_options),
			runtime: self.runtime.clone(),
			client_connection_check_interval_millis: self.client_connection_check_interval_millis,
			transaction_control: Arc::clone(&self.transaction_control),
			operation_observer: Some(operation_observer),
			connection_reserve: self.connection_reserve.clone(),
		}
	}
}

impl WritePool {
	/// Pool clones share acquisition capacity; independently connected pools do not.
	pub fn shares_connection_capacity(&self, other: &Self) -> bool {
		Arc::ptr_eq(
			&self.pool.transaction_control,
			&other.pool.transaction_control,
		)
	}

	pub(crate) fn max_connections(&self) -> u32 {
		self.pool.inner.options().get_max_connections()
	}

	/// Returns a clone of this pool that shares one limit with every clone obtained through this
	/// method on the same pool. Their transactions hold at most all but one of the pool's
	/// connections at once, leaving one for transactions through unrestricted clones. A transaction
	/// of the clone waits for a permit before acquiring a connection, and the pool's
	/// `acquire_timeout` bounds both waits together. Returns `None` when the pool has fewer than
	/// two connections and therefore cannot reserve a connection.
	pub(crate) fn try_clone_leaving_one_connection_free(&self) -> Option<Self> {
		if self.max_connections() < 2 {
			return None;
		}
		Some(Self {
			pool: Pool {
				connection_reserve: self.pool.connection_reserve.clone_reserved(),
				..self.pool.clone()
			},
		})
	}

	/// Executes one standalone autocommit SQL statement outside any transaction, such as
	/// `CREATE INDEX CONCURRENTLY` or `DROP INDEX CONCURRENTLY`.
	///
	/// If the caller drops the future while the statement is in flight or a transport error
	/// leaves the server state unknown, the pooled connection is closed rather than returned
	/// to the pool and exact-backend cancellation (`pg_cancel_backend`) is sent for the
	/// statement's unique marker.
	pub(crate) async fn execute_autocommit_statement(
		&self,
		label: &'static str,
		statement: &super::AuditedSql,
	) -> Result<(), DatabaseError> {
		if let Some(observer) = &self.pool.operation_observer {
			observer
				.record_operation(
					DatabaseOperationKind::Execute,
					label,
					Some(statement.as_str()),
				)
				.map_err(|fault| DatabaseError::for_statement(label, statement.as_str(), fault))?;
		}
		let marker_id = SortableId::generate().map_err(|error| {
			DatabaseError::for_statement(
				label,
				statement.as_str(),
				sqlx::Error::Configuration(Box::new(error)),
			)
		})?;
		let marker = format_autocommit_cancel_marker(marker_id);
		let tagged_sql = format!("{marker}{}", statement.as_str());
		let (permit, pooled) = acquire_pool_connection(
			&self.pool.inner,
			self.pool.connection_reserve.reserved_semaphore(),
		)
		.await
		.map_err(|error| DatabaseError::for_connection(label, error))?;
		let mut connection = AutocommitConnection::new(
			pooled,
			permit,
			AutocommitCancelContext {
				pool: self.pool.inner.clone(),
				connect_options: Arc::clone(&self.pool.connect_options),
				marker,
			},
			self.pool.runtime.clone(),
		);
		let executed = super::unparameterized_simple_query(sqlx::AssertSqlSafe(tagged_sql))
			.execute(connection.connection_mut())
			.await;
		match executed {
			Ok(_) => {
				connection.return_to_pool().await;
				Ok(())
			}
			Err(error) => {
				if error.as_database_error().is_some() {
					connection.mark_completed_with_server_error();
				}
				Err(DatabaseError::for_statement(
					label,
					statement.as_str(),
					error,
				))
			}
		}
	}

	/// Opens a Paranoid-owned Postgres pool for APIs that require write authority.
	pub async fn connect(config: PoolConfig) -> Result<Self, ConnectError> {
		Ok(Self {
			pool: Pool::connect(config).await?,
		})
	}

	/// Closes the underlying connection pool. See [`Pool::close`].
	pub async fn close(&self) {
		self.pool.close().await;
	}

	/// Starts an explicit READ COMMITTED Postgres transaction for write-requiring APIs. The
	/// statement names no access mode, so the transaction inherits the role's
	/// `default_transaction_read_only`: a role that sets it to `on` keeps that safeguard, and a
	/// write fails with SQLSTATE 25006. Application SQL follows the same transaction-control
	/// and prepared-handle restrictions as [`Pool::begin_transaction`].
	pub async fn begin_transaction(&self) -> Result<WriteTx<'_>, DatabaseError> {
		Ok(WriteTx {
			tx: self
				.pool
				.begin_transaction_with(BEGIN_WRITE_POOL_SQL, None, None)
				.await?,
		})
	}

	/// Runs `work_fn` inside a `READ COMMITTED` transaction begun from this pool, committing on
	/// `Ok` and rolling back explicitly on `Err` so that the pooled connection returns to the
	/// pool instead of closing on drop.
	///
	/// Dropping the returned future while `work_fn` runs drops the transaction and closes its
	/// connection, as [`Tx`] documents.
	pub async fn run_write_transaction<R, E>(
		&self,
		work_fn: impl AsyncFnOnce(&mut WriteTx<'_>) -> Result<R, E>,
	) -> Result<R, TransactionError<E>> {
		let mut tx = self
			.begin_transaction()
			.await
			.map_err(TransactionError::Begin)?;
		match work_fn(&mut tx).await {
			Ok(value) => {
				tx.commit().await.map_err(TransactionError::Commit)?;
				Ok(value)
			}
			Err(error) => Err(rollback_failed_user_transaction(tx.tx, error).await),
		}
	}

	/// Begins a transaction, as [`begin_transaction`](Self::begin_transaction) does, for the
	/// Paranoid operation `transaction_label`, which names the transaction in an observer's
	/// records.
	pub(crate) async fn begin_labeled_transaction(
		&self,
		transaction_label: &'static str,
	) -> Result<WriteTx<'_>, DatabaseError> {
		Ok(WriteTx {
			tx: self
				.pool
				.begin_transaction_with(BEGIN_WRITE_POOL_SQL, None, Some(transaction_label))
				.await?,
		})
	}

	/// Retains fixed local work ownership before acquisition and background BEGIN.
	/// `transaction_label` names the transaction in an observer's records.
	pub(crate) async fn begin_registered_transaction(
		&self,
		registration: OwnedTransactionRegistration,
		transaction_label: &'static str,
	) -> Result<WriteTx<'_>, DatabaseError> {
		Ok(WriteTx {
			tx: self
				.pool
				.begin_transaction_with(
					BEGIN_WRITE_POOL_SQL,
					Some(registration),
					Some(transaction_label),
				)
				.await?,
		})
	}

	/// Retains fixed local work ownership before acquisition and background READ ONLY BEGIN.
	/// `transaction_label` names the transaction in an observer's records.
	pub(crate) async fn begin_registered_read_transaction(
		&self,
		registration: OwnedTransactionRegistration,
		transaction_label: &'static str,
	) -> Result<Tx<'_>, DatabaseError> {
		self.pool
			.begin_transaction_with(
				BEGIN_READ_ONLY_SQL,
				Some(registration),
				Some(transaction_label),
			)
			.await
	}

	/// Returns a clone of this pool that records its application executor calls and
	/// Paranoid database operations in `operation_observer`.
	///
	/// Tests use this to assert how many Postgres operations a Paranoid operation performs
	/// and, with [`DatabaseOperationObserver::with_operation_fault_hook`], to make chosen
	/// operations fail.
	pub fn clone_with_database_operation_observer(
		&self,
		operation_observer: DatabaseOperationObserver,
	) -> Self {
		Self {
			pool: self
				.pool
				.clone_with_database_operation_observer(operation_observer),
		}
	}
}

impl Deref for WritePool {
	type Target = Pool;

	fn deref(&self) -> &Self::Target {
		&self.pool
	}
}

async fn rollback_failed_user_transaction<E>(tx: Tx<'_>, error: E) -> TransactionError<E> {
	let statement_was_interrupted = tx.statement_was_interrupted();
	match tx.rollback().await {
		Ok(()) => TransactionError::Work(error),
		Err(_) if statement_was_interrupted => TransactionError::Work(error),
		Err(rollback_error) => TransactionError::RollbackFailed {
			error,
			rollback_error,
		},
	}
}

impl<'tx> Tx<'tx> {
	/// Identifies this actual transaction before protected work; it grants no execution authority.
	pub(crate) fn ending_receipt(&mut self) -> TransactionEndingReceipt {
		self.inner.ending_receipt()
	}

	/// Retains an owned resource until transaction control finishes or the connection is
	/// discarded. This includes background commit or rollback after the awaiting caller cancels.
	/// Savepoint rollback does not release retained resources. Retention does not confirm
	/// server-side rollback after a connection failure. Resources are never exposed in `Debug`.
	pub fn retain_resource(&mut self, resource: impl Send + Sync + 'static) {
		self.inner.retain_resource(Box::new(resource));
	}

	pub(crate) fn retain_runtime_permit(&mut self, permit: RuntimeTransactionPermit) {
		self.inner.retain_runtime_permit(permit);
	}

	/// Selects one sticky generation per installation for this whole transaction.
	/// A savepoint rollback can release the physical pin but cannot clear this selection.
	pub(crate) fn select_native_generation(
		&mut self,
		installation_id: SortableId,
		generation: NonZeroU64,
	) -> bool {
		match self.native_generations.entry(installation_id) {
			std::collections::hash_map::Entry::Occupied(selected) => *selected.get() == generation,
			std::collections::hash_map::Entry::Vacant(selected) => {
				selected.insert(generation);
				true
			}
		}
	}

	pub(crate) fn database_operation_observer(&self) -> Option<&DatabaseOperationObserver> {
		self.operation_observer.as_ref()
	}

	/// Records a statement of this transaction, directly before the caller runs the statement
	/// on this transaction.
	pub(crate) fn record_database_operation(
		&self,
		kind: DatabaseOperationKind,
		label: &'static str,
		statement: Option<&str>,
	) {
		if let Some(operation_observer) = &self.operation_observer {
			operation_observer.record_statement(kind, label, statement);
		}
	}

	/// Records that a statement of this transaction failed in the database.
	pub(crate) fn note_statement_failure(&self) {
		self.inner.note_statement_failure();
	}

	/// Tracks mutation completion without borrowing the transaction across guard construction.
	pub(crate) fn track_state_mutation(&mut self) -> StateMutationCompletion {
		self.state_mutations.start()
	}

	/// Used only when a bounded wait can drop a statement before the driver reads its answer.
	pub(crate) fn statement_interruption_marker(&mut self) -> StatementInterruptionMarker {
		StatementInterruptionMarker::new(Arc::clone(&self.interrupted_statement))
	}

	pub(crate) fn track_statement_interruption(&mut self) -> StatementInterruptionGuard {
		self.statement_interruption_marker().arm()
	}

	/// Whether Paranoid interrupted a statement of this transaction through its
	/// [`StatementInterruptionMarker`], which means that ending the transaction discards its
	/// connection.
	pub(crate) fn statement_was_interrupted(&self) -> bool {
		self.interrupted_statement.was_interrupted()
	}

	fn interrupted_statement_error(phase: TransactionPhase) -> DatabaseError {
		let error = DatabaseError::for_transaction(
			DISCARD_INTERRUPTED_STATEMENT_LABEL,
			phase,
			None,
			sqlx::Error::Configuration(Box::new(InterruptedStatementDiscardError)),
		);
		match phase {
			// The discard sends no `COMMIT`.
			TransactionPhase::Commit => error.with_commit_attempted(false),
			_ => error,
		}
	}

	/// Commits this transaction.
	///
	/// PostgreSQL aborts a transaction when one of its statements fails with an error that the
	/// server reports, in any message of the simple or the extended query protocol. This
	/// includes a statement that a cancellation or `statement_timeout` ends (SQLSTATE 57014), a
	/// lock timeout (55P03), and a deadlock (40P01). Inside a savepoint, the failure aborts the
	/// savepoint's subtransaction, and a `ROLLBACK TO SAVEPOINT` to that savepoint or to an
	/// earlier one restores the transaction. An error that a PL/pgSQL `EXCEPTION` clause catches
	/// aborts nothing, and neither does an error that only the driver detects, such as a missing
	/// row or a value that cannot be decoded. A `COMMIT` of an aborted transaction rolls the
	/// transaction back, and PostgreSQL reports no error. After a failure of the connection,
	/// PostgreSQL rolls the transaction back when it notices the closed connection, and no later
	/// statement of the transaction succeeds.
	///
	/// The transaction's connection records every failure of a statement that runs on it,
	/// whether the statement belongs to the application or to a Paranoid operation, and
	/// whichever error the statement's caller then returns: every error that PostgreSQL
	/// reports, also an error of an earlier statement that the driver reads first, every
	/// failure of the connection, and every failure that a fault hook injects. A query that
	/// finds no row has not failed. After a recorded failure, this method runs an observed
	/// `db.tx.commit_probe` statement before it sends `COMMIT`. The probe succeeds when a
	/// savepoint rollback restored the transaction, and the transaction then commits. A failed
	/// probe requests an observed rollback and returns the probe failure in the
	/// [`TransactionPhase::Commit`] phase, preserving any rollback failure, so this method does
	/// not report a commit of a transaction that a failed statement aborted.
	///
	/// When a state mutation or its rejection cleanup was abandoned, this method sends a
	/// rollback instead of a commit and returns an error in the commit phase. The error has
	/// the operation label `db.tx.commit_abandoned_state_mutation`. A rollback failure retains
	/// its database classification. The observer records the rollback that was attempted.
	///
	/// When the fault hook of the transaction's [`DatabaseOperationObserver`] fails the commit,
	/// this method sends a `ROLLBACK` in place of the `COMMIT` and returns the failure with
	/// the [`TransactionPhase::Commit`] phase.
	pub async fn commit(self) -> Result<(), DatabaseError> {
		if self.statement_was_interrupted() {
			return self
				.inner
				.discard(Self::interrupted_statement_error(TransactionPhase::Commit));
		}
		if self.state_mutations.requires_rollback() {
			let recorded = record_transaction_control(
				self.operation_observer.as_ref(),
				DatabaseOperationKind::RollbackTransaction,
				ROLLBACK_ABANDONED_STATE_MUTATION_LABEL,
				None,
			);
			return self
				.inner
				.rollback(
					PendingTransactionEnding::rejected_commit(
						COMMIT_ABANDONED_STATE_MUTATION_LABEL,
						sqlx::Error::Configuration(Box::new(AbandonedStateMutationError)),
					),
					recorded,
				)
				.await;
		}
		let recorded = record_transaction_control(
			self.operation_observer.as_ref(),
			DatabaseOperationKind::CommitTransaction,
			COMMIT_LABEL,
			None,
		);
		match recorded {
			Ok(()) => {
				let after_failed_statement = self.inner.has_observed_statement_failure();
				self.inner
					.commit(after_failed_statement, self.operation_observer)
					.await
			}
			Err(fault) => {
				let rollback = record_transaction_control(
					self.operation_observer.as_ref(),
					DatabaseOperationKind::RollbackTransaction,
					ROLLBACK_LABEL,
					None,
				);
				self.inner
					.rollback(
						PendingTransactionEnding::rejected_commit(COMMIT_LABEL, fault),
						rollback,
					)
					.await
			}
		}
	}

	/// Rolls this transaction back. A rejected or failed rollback queues driver cleanup,
	/// without confirming that PostgreSQL has released the transaction's locks.
	pub async fn rollback(self) -> Result<(), DatabaseError> {
		if self.statement_was_interrupted() {
			return self.inner.discard(Self::interrupted_statement_error(
				TransactionPhase::Rollback,
			));
		}
		let recorded = record_transaction_control(
			self.operation_observer.as_ref(),
			DatabaseOperationKind::RollbackTransaction,
			ROLLBACK_LABEL,
			None,
		);
		self.inner
			.rollback(
				PendingTransactionEnding::Rollback {
					operation_label: ROLLBACK_LABEL,
				},
				recorded,
			)
			.await
	}
}

impl<'tx> WriteTx<'tx> {
	/// Commits this transaction.
	pub async fn commit(self) -> Result<(), DatabaseError> {
		self.tx.commit().await
	}

	/// Rolls this transaction back.
	pub async fn rollback(self) -> Result<(), DatabaseError> {
		self.tx.rollback().await
	}
}

impl<'tx> Deref for WriteTx<'tx> {
	type Target = Tx<'tx>;

	fn deref(&self) -> &Self::Target {
		&self.tx
	}
}

impl<'tx> DerefMut for WriteTx<'tx> {
	fn deref_mut(&mut self) -> &mut Self::Target {
		&mut self.tx
	}
}

impl fmt::Debug for Pool {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter
			.debug_struct("Pool")
			.field("inner", &self.inner)
			.finish_non_exhaustive()
	}
}

impl fmt::Debug for WritePool {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter
			.debug_struct("WritePool")
			.field("pool", &self.pool)
			.finish()
	}
}

impl fmt::Debug for Tx<'_> {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter
			.debug_struct("Tx")
			.field("inner", &self.inner)
			.finish_non_exhaustive()
	}
}

impl fmt::Debug for WriteTx<'_> {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter
			.debug_struct("WriteTx")
			.field("tx", &self.tx)
			.finish()
	}
}
