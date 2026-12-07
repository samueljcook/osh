use super::connection::{
	TransactionConnection, TransactionConnectionLifecycle, acquire_pool_connection,
};
use super::control_tracker::{TransactionControlTracker, run_to_end_in_background};
use super::registration::OwnedTransactionRegistration;
use crate::contract::constants::{
	DB_BEGIN_TRANSACTION_LABEL as BEGIN_TRANSACTION_LABEL,
	DB_SET_LOCAL_CLIENT_CONNECTION_CHECK_INTERVAL_PREFIX_SQL, DB_TX_COMMIT_LABEL as COMMIT_LABEL,
	DB_TX_COMMIT_PROBE_LABEL as COMMIT_PROBE_LABEL, DB_TX_COMMIT_PROBE_SQL,
	DB_TX_ROLLBACK_LABEL as ROLLBACK_LABEL,
};
use crate::db::operation_observer::PendingStatementFault;
use crate::db::transaction_ending::{
	CommitAttemptMarker, PendingTransactionEnding, RequestedTransactionEnding,
	TransactionEndingDisposition, TransactionEndingPublisher, TransactionEndingReceipt,
	TransactionEndingResult, TransactionEndingSnapshot,
};
use crate::db::{
	DatabaseError, DatabaseOperationKind, DatabaseOperationObserver, TransactionPhase,
	unparameterized_simple_query,
};
use crate::runtime::local_admission::RuntimeTransactionPermit;
use crate::runtime::local_admission::lease_work::RuntimeLeaseCallerWorkPermit;
use sqlx::{Database, PgPool, Postgres, SqlSafeStr};
use sqlx_core::transaction::TransactionManager;
use std::fmt;
use std::sync::{Arc, OnceLock};

/// A transaction that owns its pooled connection.
///
/// A transaction that ends through `commit` or `rollback`
/// returns its connection to the pool. A transaction that drops before it ends, such as when
/// the caller drops the future of an operation while a statement of the application's or of an
/// operation's work runs, closes its connection instead: the connection may still be running
/// that statement, so it never returns to the pool as usable, and the pool opens a replacement
/// for later operations. PostgreSQL rolls back a transaction after its connection closes.
///
/// A transaction-control statement that Paranoid has started (`BEGIN`, `COMMIT`, `ROLLBACK`)
/// is the exception to that interruptibility. It runs in a task of its own, so a caller that
/// drops its future after Paranoid sent the statement does not stop it: the task reads the
/// statement's answer and then returns the connection to the pool, or closes it when the
/// answer shows that the connection is not safe to reuse. A pooler between Paranoid and
/// PostgreSQL then sees the statement end instead of a client that disconnects while the
/// statement is in flight, so the transaction's fate does not depend on whether a pooler is
/// present. A dropped future yields no result; a retained receipt can still observe local
/// disposal or transaction ending.
pub(crate) struct OwnedTransaction {
	connection: TransactionConnection,
	transaction_control: Arc<TransactionControlTracker>,
	/// Retained by the background ending task, including when the commit caller cancels.
	runtime_permits: Vec<RuntimeTransactionPermit>,
	retained_resources: Vec<Box<dyn Send + Sync>>,
	/// The same caller lifetime follows background BEGIN and ending ownership.
	lease_caller: Option<RuntimeLeaseCallerWorkPermit>,
	ending: OnceLock<TransactionEndingPublisher>,
}

/// The statement that ends a transaction, with what that statement needs. The requested ending
/// and the failure that replaced a requested commit are a [`PendingTransactionEnding`].
enum EndingStatement {
	Commit {
		after_failed_statement: bool,
		observer: Option<DatabaseOperationObserver>,
		attempted: CommitAttemptMarker,
	},
	Rollback {
		recorded: Result<(), sqlx::Error>,
	},
}

/// The failure that an ending reports when its own statement failed. A rollback in place of a
/// requested commit reports the failure that prevented the commit, with the rollback's failure
/// as its rollback error.
fn ending_error(
	request: &PendingTransactionEnding,
	failure: TransactionEndingFailure,
) -> DatabaseError {
	let error = match request.primary() {
		Some(primary) => primary.shared().with_rollback_error(
			failure.into_database_error(ROLLBACK_LABEL, TransactionPhase::Rollback),
		),
		None => failure.into_database_error(request.operation_label(), request.requested().phase()),
	};
	requested_ending_error(request, error)
}

/// `error` as the failure of `request`: the failure of a requested commit records whether
/// Paranoid asked the driver to send the `COMMIT`.
fn requested_ending_error(
	request: &PendingTransactionEnding,
	error: DatabaseError,
) -> DatabaseError {
	match request.requested() {
		RequestedTransactionEnding::Commit => {
			error.with_commit_attempted(request.commit_attempted())
		}
		RequestedTransactionEnding::Rollback => error,
	}
}

/// Driver causes retained until the consuming transaction publishes its typed failure.
struct TransactionEndingFailure {
	primary: Arc<sqlx::Error>,
	rollback: Option<Box<Self>>,
}

impl From<sqlx::Error> for TransactionEndingFailure {
	fn from(primary: sqlx::Error) -> Self {
		Self {
			primary: Arc::new(primary),
			rollback: None,
		}
	}
}

impl TransactionEndingFailure {
	fn with_rollback(primary: Arc<sqlx::Error>, rollback: Result<(), Self>) -> Self {
		Self {
			primary,
			rollback: rollback.err().map(Box::new),
		}
	}

	fn into_database_error(
		self,
		operation_label: &'static str,
		phase: TransactionPhase,
	) -> DatabaseError {
		let error =
			DatabaseError::for_transaction_shared_driver(operation_label, phase, self.primary);
		match self.rollback {
			Some(rollback) => error.with_rollback_error(
				rollback.into_database_error(ROLLBACK_LABEL, TransactionPhase::Rollback),
			),
			None => error,
		}
	}
}

/// Records the begin, commit, or rollback of a transaction when an observer is attached, and
/// returns the failure when the observer's fault hook fails the operation. The failure stands
/// in the place of the driver's error of the operation.
pub(super) fn record_transaction_control(
	operation_observer: Option<&DatabaseOperationObserver>,
	kind: DatabaseOperationKind,
	label: &'static str,
	statement: Option<&str>,
) -> Result<(), sqlx::Error> {
	match operation_observer {
		Some(operation_observer) => operation_observer.record_operation(kind, label, statement),
		None => Ok(()),
	}
}

pub(super) struct BeginOwnedTransactionInput<'a> {
	pub(super) pool: &'a PgPool,
	pub(super) runtime: tokio::runtime::Handle,
	pub(super) transaction_connections: Option<&'a Arc<tokio::sync::Semaphore>>,
	pub(super) transaction_control: &'a Arc<TransactionControlTracker>,
	pub(super) begin_statement: &'static str,
	pub(super) client_connection_check_interval_millis: u32,
	pub(super) pending_statement_fault: Option<PendingStatementFault>,
	pub(super) registration: Option<OwnedTransactionRegistration>,
}

impl OwnedTransaction {
	pub(super) fn attach_registration(
		&mut self,
		publisher: TransactionEndingPublisher,
		permit: RuntimeTransactionPermit,
		lease_caller: Option<RuntimeLeaseCallerWorkPermit>,
	) {
		self.runtime_permits.push(permit);
		self.lease_caller = lease_caller;
		assert!(
			self.ending.set(publisher).is_ok(),
			"registration transfers into an unobserved transaction"
		);
	}

	pub(super) fn ending_receipt(&mut self) -> TransactionEndingReceipt {
		self.ending
			.get_or_init(TransactionEndingPublisher::new)
			.receipt()
	}

	pub(super) fn retain_resource(&mut self, resource: Box<dyn Send + Sync>) {
		self.retained_resources.push(resource);
	}

	pub(super) fn retain_runtime_permit(&mut self, permit: RuntimeTransactionPermit) {
		let runtime_identity = permit.runtime_identity();
		if !self
			.runtime_permits
			.iter()
			.any(|held| held.runtime_identity() == runtime_identity)
		{
			self.runtime_permits.push(permit);
		}
	}

	pub(super) fn note_statement_failure(&self) {
		self.connection.note_statement_failure();
	}

	pub(super) fn has_observed_statement_failure(&self) -> bool {
		self.connection.has_observed_statement_failure()
	}

	/// Begins the transaction with `begin_statement` and sets `client_connection_check_interval`
	/// locally in the same simple query, so the setting applies before any statement that can
	/// wait.
	///
	/// Acquiring the connection is a wait that the caller can interrupt. The `BEGIN` is not: when
	/// the caller drops the future after `BEGIN` was sent, the task reads its answer and queues
	/// rollback before returning the connection. Queued cleanup confirms no server rollback. A
	/// `BEGIN` that fails closes the connection instead of returning it.
	pub(super) async fn begin(
		input: BeginOwnedTransactionInput<'_>,
	) -> Result<Self, DatabaseError> {
		let BeginOwnedTransactionInput {
			pool,
			runtime,
			transaction_connections,
			transaction_control,
			begin_statement,
			client_connection_check_interval_millis,
			pending_statement_fault,
			registration,
		} = input;
		let (connection_permit, pooled) = acquire_pool_connection(pool, transaction_connections)
			.await
			.map_err(|driver_error| {
				let error = Self::begin_error(begin_statement, driver_error);
				if let Some(registration) = &registration {
					registration.publish_failure(&error);
				}
				error
			})?;
		// The transaction exists before BEGIN is sent, so a transaction that the task cannot
		// finish closes the connection.
		let mut transaction = OwnedTransaction {
			connection: TransactionConnection::new_beginning(
				pooled,
				connection_permit,
				begin_statement,
				runtime,
				pending_statement_fault,
			),
			transaction_control: Arc::clone(transaction_control),
			runtime_permits: Vec::new(),
			retained_resources: Vec::new(),
			lease_caller: None,
			ending: OnceLock::new(),
		};
		if let Some(registration) = registration {
			registration.transfer_to(&mut transaction);
		}
		let receipt = transaction
			.ending
			.get()
			.map(TransactionEndingPublisher::receipt);
		let in_flight = transaction_control.register_statement();
		run_to_end_in_background(
			in_flight,
			async move {
				transaction
					.run_begin(begin_statement, client_connection_check_interval_millis)
					.await
			},
			|begun: Result<Self, DatabaseError>| {
				if let Ok(transaction) = begun {
					transaction.abandon_begun_transaction();
				}
			},
		)
		.await
		.map_err(|driver_error| {
			if let Some(receipt) = &receipt
				&& let TransactionEndingSnapshot::Terminal(outcome) = receipt.snapshot()
				&& let Some(error) = outcome.error()
			{
				return error.shared();
			}
			Self::begin_error(begin_statement, driver_error)
		})?
	}

	pub(super) fn begin_error(
		begin_statement: &'static str,
		driver_error: sqlx::Error,
	) -> DatabaseError {
		DatabaseError::for_transaction(
			BEGIN_TRANSACTION_LABEL,
			TransactionPhase::Begin,
			Some(begin_statement),
			driver_error,
		)
	}

	fn publish_disposal_failure(&self, error: &DatabaseError) {
		if let Some(publisher) = self.ending.get() {
			publisher.complete_unconfirmed(error);
		}
	}

	async fn run_begin(
		mut self,
		begin_statement: &'static str,
		client_connection_check_interval_millis: u32,
	) -> Result<Self, DatabaseError> {
		let begun = <Postgres as Database>::TransactionManager::begin(
			self.connection.connection_mut(),
			Some(
				sqlx::AssertSqlSafe(format!(
					"{begin_statement}; {DB_SET_LOCAL_CLIENT_CONNECTION_CHECK_INTERVAL_PREFIX_SQL}{client_connection_check_interval_millis}"
				))
				.into_sql_str(),
			),
		)
		.await;
		if let Err(driver_error) = begun {
			// The driver counts no transaction after a failed `BEGIN`, so it would queue no
			// rollback, but the session can still be inside the transaction block that the
			// `BEGIN` opened. The connection stays `Beginning`, and dropping the transaction
			// closes it.
			let error = Self::begin_error(begin_statement, driver_error);
			self.publish_disposal_failure(&error);
			return Err(error);
		}
		self.connection.confirm_begin();
		Ok(self)
	}

	pub(super) async fn commit(
		self,
		after_failed_statement: bool,
		observer: Option<DatabaseOperationObserver>,
	) -> Result<(), DatabaseError> {
		let attempted = CommitAttemptMarker::new();
		self.end(
			EndingStatement::Commit {
				after_failed_statement,
				observer,
				attempted: attempted.clone(),
			},
			PendingTransactionEnding::Commit {
				attempted,
				operation_label: COMMIT_LABEL,
			},
		)
		.await
	}

	pub(super) async fn rollback(
		self,
		request: PendingTransactionEnding,
		recorded: Result<(), sqlx::Error>,
	) -> Result<(), DatabaseError> {
		self.end(EndingStatement::Rollback { recorded }, request)
			.await
	}

	/// Publishes from owned ending work before delivery to its possibly cancelled waiter.
	async fn end(
		mut self,
		statement: EndingStatement,
		request: PendingTransactionEnding,
	) -> Result<(), DatabaseError> {
		self.connection.start_ending();
		let receipt = self.ending.get().map(TransactionEndingPublisher::receipt);
		let pending = request.shared();
		if let Some(publisher) = self.ending.get() {
			publisher.mark_pending(pending.shared());
		}
		let in_flight = self.transaction_control.register_statement();
		match run_to_end_in_background(
			in_flight,
			self.run_ending_statement(statement, request),
			|_| {},
		)
		.await
		{
			Ok(result) => result,
			Err(error) => {
				if let Some(receipt) = receipt {
					let outcome = receipt.wait_until_terminal().await;
					if let Some(error) = outcome.error() {
						return Err(error.shared());
					}
					if matches!(
						outcome.disposition(),
						TransactionEndingDisposition::KnownCommit
							| TransactionEndingDisposition::KnownRollback
					) {
						return Ok(());
					}
				}
				Err(pending.abandoned_error(error).1)
			}
		}
	}

	async fn run_ending_statement(
		mut self,
		statement: EndingStatement,
		request: PendingTransactionEnding,
	) -> Result<(), DatabaseError> {
		let (result, ending) = match statement {
			EndingStatement::Commit {
				after_failed_statement,
				observer,
				attempted,
			} => {
				let probe = if after_failed_statement {
					if let Some(observer) = &observer {
						observer.record_statement(
							DatabaseOperationKind::Execute,
							COMMIT_PROBE_LABEL,
							Some(DB_TX_COMMIT_PROBE_SQL),
						);
					}
					unparameterized_simple_query(DB_TX_COMMIT_PROBE_SQL)
						.execute(self.as_mut())
						.await
						.map(|_| ())
				} else {
					Ok(())
				};
				if let Err(primary) = probe {
					let primary = Arc::new(primary);
					if let Some(publisher) = self.ending.get() {
						publisher.record_primary_before_rollback(
							DatabaseError::for_transaction_shared_driver(
								request.operation_label(),
								request.requested().phase(),
								Arc::clone(&primary),
							)
							.with_commit_attempted(false),
						);
					}
					let recorded = record_transaction_control(
						observer.as_ref(),
						DatabaseOperationKind::RollbackTransaction,
						ROLLBACK_LABEL,
						None,
					);
					let rollback = self.perform_rollback(recorded).await;
					let rolled_back = rollback.is_ok();
					let error = ending_error(
						&request,
						TransactionEndingFailure::with_rollback(primary, rollback),
					);
					let ending = if rolled_back {
						TransactionEndingResult::KnownRollback {
							error: Some(error.shared()),
						}
					} else {
						TransactionEndingResult::UnconfirmedDisposal {
							error: Some(error.shared()),
						}
					};
					(Err(error), ending)
				} else {
					attempted.mark_attempted();
					let committed = <Postgres as Database>::TransactionManager::commit(
						self.connection.connection_mut(),
					)
					.await;
					match self.finish_connection(committed) {
						Ok(()) => (Ok(()), TransactionEndingResult::KnownCommit),
						Err(failure) => {
							let error = ending_error(&request, failure.into());
							let ending = TransactionEndingResult::Unknown {
								error: error.shared(),
							};
							(Err(error), ending)
						}
					}
				}
			}
			EndingStatement::Rollback { recorded } => {
				match (self.perform_rollback(recorded).await, request.primary()) {
					(Ok(()), None) => (
						Ok(()),
						TransactionEndingResult::KnownRollback { error: None },
					),
					(Ok(()), Some(primary)) => {
						let error = requested_ending_error(&request, primary.shared());
						let ending = TransactionEndingResult::KnownRollback {
							error: Some(error.shared()),
						};
						(Err(error), ending)
					}
					(Err(failure), _) => {
						let error = ending_error(&request, failure);
						let ending = TransactionEndingResult::UnconfirmedDisposal {
							error: Some(error.shared()),
						};
						(Err(error), ending)
					}
				}
			}
		};
		if let Some(publisher) = self.ending.get() {
			publisher.complete(ending);
		}
		result
	}

	async fn perform_rollback(
		&mut self,
		recorded: Result<(), sqlx::Error>,
	) -> Result<(), TransactionEndingFailure> {
		let rolled_back = match recorded {
			Ok(()) => {
				<Postgres as Database>::TransactionManager::rollback(
					self.connection.connection_mut(),
				)
				.await
			}
			Err(error) => Err(error),
		};
		self.finish_connection(rolled_back)
			.map_err(TransactionEndingFailure::from)
	}

	/// Returns the connection to the pool only after a confirmed `COMMIT` or `ROLLBACK`.
	/// On any error, the connection stays in `Ending` so dropping it closes and discards it.
	fn finish_connection(&mut self, completed: Result<(), sqlx::Error>) -> Result<(), sqlx::Error> {
		if completed.is_ok() {
			self.connection.return_after_control();
		}
		completed
	}

	pub(super) fn discard(self, error: DatabaseError) -> Result<(), DatabaseError> {
		self.publish_disposal_failure(&error);
		Err(error)
	}

	/// Returns the connection of a transaction that began after its caller stopped waiting. The
	/// connection's next use rolls the transaction back.
	fn abandon_begun_transaction(mut self) {
		<Postgres as Database>::TransactionManager::start_rollback(
			self.connection.connection_mut(),
		);
		self.connection.return_after_control();
	}
}

impl Drop for OwnedTransaction {
	fn drop(&mut self) {
		if let TransactionConnectionLifecycle::Beginning { statement } = self.connection.lifecycle()
		{
			self.publish_disposal_failure(&Self::begin_error(
				statement,
				sqlx::Error::WorkerCrashed,
			));
		}
		if let Some(publisher) = self.ending.get() {
			publisher.mark_owner_dropped();
		}
	}
}

/// The executor of the statements of Paranoid's operations in the transaction.
impl AsMut<TransactionConnection> for OwnedTransaction {
	fn as_mut(&mut self) -> &mut TransactionConnection {
		&mut self.connection
	}
}

impl fmt::Debug for OwnedTransaction {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter
			.debug_struct("OwnedTransaction")
			.field("lifecycle", self.connection.lifecycle())
			.finish_non_exhaustive()
	}
}
