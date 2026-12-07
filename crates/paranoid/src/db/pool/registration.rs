use super::owned_transaction::OwnedTransaction;
use crate::db::DatabaseError;
use crate::db::transaction_ending::{TransactionEndingPublisher, TransactionEndingReceipt};
use crate::runtime::local_admission::RuntimeTransactionPermit;
use crate::runtime::local_admission::lease_work::{
	LeaseCallerTransactionAssociationError, RuntimeLeaseCallerWorkPermit,
};
use std::fmt;

/// Linear local work ownership, transferred before an owned BEGIN task starts.
/// Its receipt observes disposal and ending without proving server-side drainage. A registration
/// that drops before its transfer publishes the drop through its publisher, before it releases
/// its permits.
pub(crate) struct OwnedTransactionRegistration {
	publisher: TransactionEndingPublisher,
	permit: RuntimeTransactionPermit,
	lease_caller: Option<RuntimeLeaseCallerWorkPermit>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub(crate) enum LeaseCallerRetentionError {
	#[error("owned transaction already retains a Lease caller")]
	AlreadyRetained,
	#[error("Lease caller does not match the transaction membership")]
	Association(#[source] LeaseCallerTransactionAssociationError),
}

/// A rejected attachment retains the supplied caller without changing its count.
pub(crate) struct RetainLeaseCallerError<C> {
	pub(crate) caller: C,
	pub(crate) source: LeaseCallerRetentionError,
}

impl<C> fmt::Debug for RetainLeaseCallerError<C> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("RetainLeaseCallerError")
			.field("source", &self.source)
			.finish_non_exhaustive()
	}
}

impl<C> fmt::Display for RetainLeaseCallerError<C> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		fmt::Display::fmt(&self.source, f)
	}
}

impl<C> std::error::Error for RetainLeaseCallerError<C> {
	fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
		Some(&self.source)
	}
}

impl OwnedTransactionRegistration {
	pub(crate) fn new(permit: RuntimeTransactionPermit) -> Self {
		Self {
			publisher: TransactionEndingPublisher::new(),
			permit,
			lease_caller: None,
		}
	}

	/// Transfers an existing caller lifetime without incrementing or replacing its count.
	pub(crate) fn retain_lease_caller(
		&mut self,
		caller: RuntimeLeaseCallerWorkPermit,
	) -> Result<(), RetainLeaseCallerError<RuntimeLeaseCallerWorkPermit>> {
		let source = if self.lease_caller.is_some() {
			Some(LeaseCallerRetentionError::AlreadyRetained)
		} else {
			caller
				.check_transaction_association(&self.permit)
				.err()
				.map(LeaseCallerRetentionError::Association)
		};
		if let Some(source) = source {
			return Err(RetainLeaseCallerError { caller, source });
		}
		self.lease_caller = Some(caller);
		Ok(())
	}

	pub(crate) fn receipt(&self) -> TransactionEndingReceipt {
		self.publisher.receipt()
	}

	pub(super) fn publish_failure(&self, error: &DatabaseError) {
		self.publisher.complete_unconfirmed(error);
	}

	pub(super) fn transfer_to(self, transaction: &mut OwnedTransaction) {
		let Self {
			publisher,
			permit,
			lease_caller,
		} = self;
		transaction.attach_registration(publisher, permit, lease_caller);
	}
}
