use super::statement_state::StatementFailureTracker;
use crate::contract::constants::{
	DB_TX_FAULT_ABORT_LABEL, DB_TX_FAULT_ABORT_SQL, PG_AUTOCOMMIT_CANCEL_MARKER_PREFIX,
	PG_AUTOCOMMIT_CANCEL_MARKER_SUFFIX, PG_CANCEL_AUTOCOMMIT_BACKEND_SQL,
	SQLSTATE_DIVISION_BY_ZERO, SQLSTATE_IN_FAILED_SQL_TRANSACTION,
};
use crate::db::operation_observer::{OperationFaultError, PendingStatementFault};
use crate::db::{DatabaseError, owned_portable_query, unparameterized_simple_query};
use futures_core::future::BoxFuture;
use futures_core::stream::BoxStream;
use primitives_rs::id::time_sortable::SortableId;
use sqlx::pool::PoolConnection;
use sqlx::postgres::{PgConnectOptions, PgQueryResult, PgRow, PgStatement, PgTypeInfo};
use sqlx::{
	Connection as _, Describe, Either, Execute, Executor, PgConnection, PgPool, Postgres, SqlStr,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

/// Matches sqlx's close-on-drop bound while the transaction retains its connection permit.
const DISCARDED_CONNECTION_CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
pub(super) enum ConnectionReserve {
	Unrestricted(Arc<tokio::sync::Semaphore>),
	Reserved(Arc<tokio::sync::Semaphore>),
}

impl ConnectionReserve {
	pub(super) fn clone_reserved(&self) -> Self {
		match self {
			Self::Unrestricted(semaphore) | Self::Reserved(semaphore) => {
				Self::Reserved(Arc::clone(semaphore))
			}
		}
	}

	pub(super) fn reserved_semaphore(&self) -> Option<&Arc<tokio::sync::Semaphore>> {
		match self {
			Self::Unrestricted(_) => None,
			Self::Reserved(semaphore) => Some(semaphore),
		}
	}
}

async fn within_pool_deadline<F: Future>(
	deadline: Option<tokio::time::Instant>,
	future: F,
) -> Result<F::Output, sqlx::Error> {
	match deadline {
		Some(deadline) => tokio::time::timeout_at(deadline, future)
			.await
			.map_err(|_| sqlx::Error::PoolTimedOut),
		None => Ok(future.await),
	}
}

pub(super) async fn acquire_pool_connection(
	pool: &PgPool,
	connection_reserve: Option<&Arc<tokio::sync::Semaphore>>,
) -> Result<
	(
		Option<tokio::sync::OwnedSemaphorePermit>,
		PoolConnection<Postgres>,
	),
	sqlx::Error,
> {
	let Some(connection_reserve) = connection_reserve else {
		return Ok((None, pool.acquire().await?));
	};
	let deadline = tokio::time::Instant::now().checked_add(pool.options().get_acquire_timeout());
	let permit = within_pool_deadline(deadline, Arc::clone(connection_reserve).acquire_owned())
		.await?
		.expect("the connection permits of a pool are never closed");
	let pooled = within_pool_deadline(deadline, pool.acquire()).await??;
	Ok((Some(permit), pooled))
}

/// Formats the unique SQL comment marker prepended to one standalone autocommit statement.
pub(super) fn format_autocommit_cancel_marker(id: SortableId) -> String {
	format!(
		"{PG_AUTOCOMMIT_CANCEL_MARKER_PREFIX}{}{PG_AUTOCOMMIT_CANCEL_MARKER_SUFFIX}",
		id.to_text()
	)
}

/// Information required to cancel an abandoned standalone autocommit statement's exact backend.
pub(super) struct AutocommitCancelContext {
	pub(super) pool: PgPool,
	pub(super) connect_options: Arc<PgConnectOptions>,
	pub(super) marker: String,
}

/// Ownership state of a pooled connection executing one standalone autocommit statement.
///
/// Only a cleanly completed statement transitions to `Released` via `return_to_pool`. Dropping
/// while `Active` (caller abandonment or transport failure) closes the connection and cancels
/// the exact PostgreSQL backend matching the statement's unique marker. Dropping while
/// `CompletedWithServerError` closes the connection without sending a backend cancellation
/// because PostgreSQL already ended the statement and returned its error response.
enum AutocommitConnectionState {
	Active {
		pooled: PoolConnection<Postgres>,
		permit: Option<tokio::sync::OwnedSemaphorePermit>,
		cancel: AutocommitCancelContext,
	},
	CompletedWithServerError {
		pooled: PoolConnection<Postgres>,
		permit: Option<tokio::sync::OwnedSemaphorePermit>,
	},
	Released,
}

/// Guards a pooled connection borrowed for backend cancellation so that timing out mid-query
/// closes the connection instead of returning an unknown-state connection to the pool.
struct CancelPoolConnection(Option<PoolConnection<Postgres>>);

impl CancelPoolConnection {
	fn connection_mut(&mut self) -> &mut PgConnection {
		self.0
			.as_mut()
			.expect("cancel pool connection is present until returned or closed")
	}

	async fn return_to_pool(mut self) {
		if let Some(mut pooled) = self.0.take() {
			pooled.return_to_pool().await;
		}
	}

	async fn close(mut self) {
		if let Some(mut pooled) = self.0.take() {
			pooled.close_on_drop();
			let _ = pooled.close().await;
		}
	}
}

impl Drop for CancelPoolConnection {
	fn drop(&mut self) {
		if let Some(mut pooled) = self.0.take() {
			pooled.close_on_drop();
		}
	}
}

async fn cancel_autocommit_backend(cancel: AutocommitCancelContext) {
	let marker_len = i32::try_from(cancel.marker.len())
		.expect("autocommit cancel marker length fits in PostgreSQL int4");
	let query = owned_portable_query(PG_CANCEL_AUTOCOMMIT_BACKEND_SQL)
		.bind_validated(marker_len)
		.bind_validated(cancel.marker);
	match cancel.pool.acquire().await {
		Ok(pooled) => {
			let mut conn = CancelPoolConnection(Some(pooled));
			if query.execute(conn.connection_mut()).await.is_ok() {
				conn.return_to_pool().await;
			} else {
				conn.close().await;
			}
		}
		Err(sqlx::Error::PoolClosed) => {
			if let Ok(mut direct) = PgConnection::connect_with(&cancel.connect_options).await {
				let _ = query.execute(&mut direct).await;
				let _ = direct.close().await;
			}
		}
		Err(_) => {}
	}
}

pub(super) struct AutocommitConnection {
	state: AutocommitConnectionState,
	runtime: tokio::runtime::Handle,
}

impl AutocommitConnection {
	pub(super) fn new(
		pooled: PoolConnection<Postgres>,
		permit: Option<tokio::sync::OwnedSemaphorePermit>,
		cancel: AutocommitCancelContext,
		runtime: tokio::runtime::Handle,
	) -> Self {
		Self {
			state: AutocommitConnectionState::Active {
				pooled,
				permit,
				cancel,
			},
			runtime,
		}
	}

	pub(super) fn connection_mut(&mut self) -> &mut PgConnection {
		match &mut self.state {
			AutocommitConnectionState::Active { pooled, .. } => pooled,
			AutocommitConnectionState::CompletedWithServerError { .. }
			| AutocommitConnectionState::Released => {
				unreachable!("an autocommit connection is used only while active")
			}
		}
	}

	/// Records that PostgreSQL returned a server-side `DatabaseError`, so the server has already
	/// finished executing the statement and dropping only needs to close the connection.
	pub(super) fn mark_completed_with_server_error(&mut self) {
		let state = std::mem::replace(&mut self.state, AutocommitConnectionState::Released);
		match state {
			AutocommitConnectionState::Active { pooled, permit, .. } => {
				self.state = AutocommitConnectionState::CompletedWithServerError { pooled, permit };
			}
			AutocommitConnectionState::CompletedWithServerError { .. }
			| AutocommitConnectionState::Released => {
				unreachable!("an autocommit connection finishes at most once");
			}
		}
	}

	pub(super) async fn return_to_pool(mut self) {
		let AutocommitConnectionState::Active {
			mut pooled, permit, ..
		} = std::mem::replace(&mut self.state, AutocommitConnectionState::Released)
		else {
			unreachable!("an autocommit connection is returned at most once");
		};
		pooled.return_to_pool().await;
		drop(permit);
	}
}

impl Drop for AutocommitConnection {
	fn drop(&mut self) {
		let state = std::mem::replace(&mut self.state, AutocommitConnectionState::Released);
		let (mut pooled, permit, cancel) = match state {
			AutocommitConnectionState::Active {
				pooled,
				permit,
				cancel,
			} => (pooled, permit, Some(cancel)),
			AutocommitConnectionState::CompletedWithServerError { pooled, permit } => {
				(pooled, permit, None)
			}
			AutocommitConnectionState::Released => return,
		};
		pooled.close_on_drop();
		let _enter = self.runtime.enter();
		self.runtime.spawn(async move {
			let _ = tokio::time::timeout(DISCARDED_CONNECTION_CLOSE_TIMEOUT, pooled.close()).await;
			if let Some(cancel) = cancel {
				let _ = tokio::time::timeout(
					DISCARDED_CONNECTION_CLOSE_TIMEOUT,
					cancel_autocommit_backend(cancel),
				)
				.await;
			}
			drop(permit);
		});
	}
}

/// BEGIN, active work, and ending own the connection until control completes.
/// Only Returning permits SQLx to return the connection or run its queued cleanup.
#[derive(Debug)]
pub(super) enum TransactionConnectionLifecycle {
	Beginning { statement: &'static str },
	Active,
	Ending,
	Returning,
}

#[derive(Debug)]
enum TransactionConnectionOwnership {
	Attached {
		pooled: PoolConnection<Postgres>,
		permit: Option<tokio::sync::OwnedSemaphorePermit>,
		lifecycle: TransactionConnectionLifecycle,
	},
	Released,
}

/// The connection of a transaction, as the executor of the transaction's statements.
///
/// It runs each statement on the connection, except a statement that the fault hook of a
/// [`DatabaseOperationObserver`](crate::db::DatabaseOperationObserver) failed. In place of that
/// statement it sends `DB_TX_FAULT_ABORT_SQL`, and it returns the fault as the statement's
/// failure. PostgreSQL's transaction is then in the state that a failed statement leaves, so the
/// transaction's later statements, its savepoints, and its commit behave as they do after a
/// statement that failed in the database.
#[derive(Debug)]
pub(crate) struct TransactionConnection {
	ownership: TransactionConnectionOwnership,
	/// Captured from the Tokio runtime that created the pool so dropping outside a runtime
	/// context or during shutdown never panics in `tokio::spawn` or `sqlx_core::rt::spawn`.
	runtime: tokio::runtime::Handle,
	/// The fault hook's decision for the statement that the transaction recorded last. `None`
	/// when the transaction has no observer.
	pending_statement_fault: Option<PendingStatementFault>,
	/// Whether a statement on this connection failed, whichever error its caller returned. Such
	/// a failure can leave PostgreSQL's transaction aborted, and PostgreSQL ends an aborted
	/// transaction with a rollback when it commits, and reports no error.
	statement_failed: StatementFailureTracker,
}

impl TransactionConnection {
	pub(super) fn new_beginning(
		pooled: PoolConnection<Postgres>,
		permit: Option<tokio::sync::OwnedSemaphorePermit>,
		begin_statement: &'static str,
		runtime: tokio::runtime::Handle,
		pending_statement_fault: Option<PendingStatementFault>,
	) -> Self {
		Self {
			ownership: TransactionConnectionOwnership::Attached {
				pooled,
				permit,
				lifecycle: TransactionConnectionLifecycle::Beginning {
					statement: begin_statement,
				},
			},
			runtime,
			pending_statement_fault,
			statement_failed: StatementFailureTracker::new(),
		}
	}

	pub(super) fn connection_mut(&mut self) -> &mut PgConnection {
		self.connection_and_failure_tracker().0
	}

	/// The connection, and the tracker that records the failures of its statements.
	fn connection_and_failure_tracker(&mut self) -> (&mut PgConnection, &StatementFailureTracker) {
		let connection = match &mut self.ownership {
			TransactionConnectionOwnership::Attached { pooled, .. } => &mut **pooled,
			TransactionConnectionOwnership::Released => {
				unreachable!("only dropping releases the connection")
			}
		};
		(connection, &self.statement_failed)
	}

	pub(super) fn note_statement_failure(&self) {
		self.statement_failed.note_failure();
	}

	pub(super) fn has_observed_statement_failure(&self) -> bool {
		self.statement_failed.has_observed_failure()
	}

	pub(super) fn lifecycle(&self) -> &TransactionConnectionLifecycle {
		match &self.ownership {
			TransactionConnectionOwnership::Attached { lifecycle, .. } => lifecycle,
			TransactionConnectionOwnership::Released => {
				unreachable!("only dropping releases the connection")
			}
		}
	}

	fn lifecycle_mut(&mut self) -> &mut TransactionConnectionLifecycle {
		match &mut self.ownership {
			TransactionConnectionOwnership::Attached { lifecycle, .. } => lifecycle,
			TransactionConnectionOwnership::Released => {
				unreachable!("only dropping releases the connection")
			}
		}
	}

	pub(super) fn confirm_begin(&mut self) {
		let lifecycle = self.lifecycle_mut();
		assert!(
			matches!(lifecycle, TransactionConnectionLifecycle::Beginning { .. }),
			"only BEGIN can activate a transaction"
		);
		*lifecycle = TransactionConnectionLifecycle::Active;
	}

	pub(super) fn start_ending(&mut self) {
		let lifecycle = self.lifecycle_mut();
		assert!(
			matches!(lifecycle, TransactionConnectionLifecycle::Active),
			"only an active transaction can start ending"
		);
		*lifecycle = TransactionConnectionLifecycle::Ending;
	}

	pub(super) fn return_after_control(&mut self) {
		let lifecycle = self.lifecycle_mut();
		assert!(
			matches!(
				lifecycle,
				TransactionConnectionLifecycle::Active | TransactionConnectionLifecycle::Ending
			),
			"only a begun transaction returns its connection, once"
		);
		*lifecycle = TransactionConnectionLifecycle::Returning;
	}

	fn take_pending_statement_fault(&self) -> Option<OperationFaultError> {
		self.pending_statement_fault
			.as_ref()
			.and_then(PendingStatementFault::take)
	}

	/// Sends the statement that PostgreSQL rejects, and returns `fault` as the failure of the
	/// statement that the fault hook failed.
	async fn fail_statement(&mut self, fault: OperationFaultError) -> sqlx::Error {
		self.note_statement_failure();
		let result = unparameterized_simple_query(DB_TX_FAULT_ABORT_SQL)
			.execute(self.connection_mut())
			.await;
		let fault = match result {
			Err(error)
				if !error.as_database_error().is_some_and(|database_error| {
					matches!(
						database_error.code().as_deref(),
						Some(SQLSTATE_DIVISION_BY_ZERO | SQLSTATE_IN_FAILED_SQL_TRANSACTION)
					)
				}) =>
			{
				fault.with_abort_statement_error(DatabaseError::for_statement(
					DB_TX_FAULT_ABORT_LABEL,
					DB_TX_FAULT_ABORT_SQL,
					error,
				))
			}
			_ => fault,
		};
		fault.into_driver_error()
	}
}

impl Drop for TransactionConnection {
	fn drop(&mut self) {
		let TransactionConnectionOwnership::Attached {
			mut pooled,
			permit,
			lifecycle,
		} = std::mem::replace(
			&mut self.ownership,
			TransactionConnectionOwnership::Released,
		)
		else {
			unreachable!("the connection is released once at drop");
		};
		let close = !matches!(lifecycle, TransactionConnectionLifecycle::Returning);
		if close {
			pooled.close_on_drop();
		}
		// Enter the captured runtime handle before spawning so both `spawn` and any synchronous
		// `PoolConnection::drop` fallback during runtime shutdown have a Tokio context and never
		// panic. The runtime's reserve permit stays held until async close or pool return finishes.
		let _enter = self.runtime.enter();
		self.runtime.spawn(async move {
			if close {
				let _ =
					tokio::time::timeout(DISCARDED_CONNECTION_CLOSE_TIMEOUT, pooled.close()).await;
			} else {
				pooled.return_to_pool().await;
			}
			drop(permit);
		});
	}
}

/// The results of a statement that a fault hook failed: the failure, and then the end.
struct FailedStatementStream<'e> {
	state: FailedStatementStreamState<'e>,
}

enum FailedStatementStreamState<'e> {
	Pending(BoxFuture<'e, sqlx::Error>),
	Exhausted,
}

impl futures_core::Stream for FailedStatementStream<'_> {
	type Item = Result<Either<PgQueryResult, PgRow>, sqlx::Error>;

	fn poll_next(mut self: Pin<&mut Self>, ctx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
		let FailedStatementStreamState::Pending(failure) = &mut self.state else {
			return Poll::Ready(None);
		};
		let error = std::task::ready!(failure.as_mut().poll(ctx));
		self.state = FailedStatementStreamState::Exhausted;
		Poll::Ready(Some(Err(error)))
	}
}

/// Records every failure of a statement on a transaction's connection in `statement_failed`,
/// whatever its kind: an error that PostgreSQL reports, an error of an earlier statement that the
/// driver reads before this one, and a failure of the connection. A query that finds no row
/// returns no error at this level; `sqlx::Error::RowNotFound` arises above it, in `fetch_one`.
fn note_statement_result<T>(
	statement_failed: &StatementFailureTracker,
	result: Result<T, sqlx::Error>,
) -> Result<T, sqlx::Error> {
	if result.is_err() {
		statement_failed.note_failure();
	}
	result
}

/// The results of a statement on a transaction's connection, which records the statement's
/// failure when the stream yields one.
struct FailureNotingStream<'a, T> {
	statement_failed: &'a StatementFailureTracker,
	stream: BoxStream<'a, Result<T, sqlx::Error>>,
}

impl<T> futures_core::Stream for FailureNotingStream<'_, T> {
	type Item = Result<T, sqlx::Error>;
	fn poll_next(mut self: Pin<&mut Self>, ctx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
		let poll = self.stream.as_mut().poll_next(ctx);
		if let Poll::Ready(Some(Err(_))) = &poll {
			self.statement_failed.note_failure();
		}
		poll
	}
}

/// Runs a statement of the transaction on the connection, or fails the statement when a fault
/// hook failed it. Either way, the connection records the statement's failure so that
/// [`Tx::commit`](super::Tx::commit) learns of it whatever error the caller of the statement
/// returns.
impl<'c> Executor<'c> for &'c mut TransactionConnection {
	type Database = Postgres;

	fn fetch_many<'e, 'q: 'e, E>(
		self,
		query: E,
	) -> BoxStream<'e, Result<Either<PgQueryResult, PgRow>, sqlx::Error>>
	where
		'c: 'e,
		E: 'q + Execute<'q, Postgres>,
	{
		match self.take_pending_statement_fault() {
			None => {
				let (connection, statement_failed) = self.connection_and_failure_tracker();
				Box::pin(FailureNotingStream {
					statement_failed,
					stream: connection.fetch_many(query),
				})
			}
			Some(fault) => Box::pin(FailedStatementStream {
				state: FailedStatementStreamState::Pending(Box::pin(self.fail_statement(fault))),
			}),
		}
	}

	fn fetch_optional<'e, 'q: 'e, E>(
		self,
		query: E,
	) -> BoxFuture<'e, Result<Option<PgRow>, sqlx::Error>>
	where
		'c: 'e,
		E: 'q + Execute<'q, Postgres>,
	{
		match self.take_pending_statement_fault() {
			None => {
				let (connection, statement_failed) = self.connection_and_failure_tracker();
				let fetched = connection.fetch_optional(query);
				Box::pin(async move { note_statement_result(statement_failed, fetched.await) })
			}
			Some(fault) => Box::pin(async move { Err(self.fail_statement(fault).await) }),
		}
	}

	fn prepare_with<'e>(
		self,
		sql: SqlStr,
		parameters: &'e [PgTypeInfo],
	) -> BoxFuture<'e, Result<PgStatement, sqlx::Error>>
	where
		'c: 'e,
	{
		match self.take_pending_statement_fault() {
			None => {
				let (connection, statement_failed) = self.connection_and_failure_tracker();
				let prepared = connection.prepare_with(sql, parameters);
				Box::pin(async move { note_statement_result(statement_failed, prepared.await) })
			}
			Some(fault) => Box::pin(async move { Err(self.fail_statement(fault).await) }),
		}
	}

	fn describe<'e>(self, sql: SqlStr) -> BoxFuture<'e, Result<Describe<Postgres>, sqlx::Error>>
	where
		'c: 'e,
	{
		match self.take_pending_statement_fault() {
			None => {
				let (connection, statement_failed) = self.connection_and_failure_tracker();
				let described = connection.describe(sql);
				Box::pin(async move { note_statement_result(statement_failed, described.await) })
			}
			Some(fault) => Box::pin(async move { Err(self.fail_statement(fault).await) }),
		}
	}
}
