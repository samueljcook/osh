//! Local admission uses a renewal only while both the prior lifetime and the request deadline hold.

use super::{
	Arc, Instant, NativeParticipationError, NativeParticipationFenceError, authority_lost,
	commit_outcome_is_unknown,
};

pub(super) struct RenewalWindow {
	pub(super) confirmed_until: Instant,
	pub(super) operation_until: Instant,
}

#[derive(Debug)]
pub(super) enum RenewalReply {
	Confirmed,
	Retry(Arc<NativeParticipationError>),
}

impl RenewalWindow {
	pub(super) fn deadline(&self) -> Instant {
		self.confirmed_until.min(self.operation_until)
	}

	pub(super) fn observe(
		&self,
		result: Result<(), NativeParticipationError>,
		now: Instant,
	) -> Result<RenewalReply, NativeParticipationFenceError> {
		let reply = match result {
			Ok(()) => RenewalReply::Confirmed,
			Err(error) if commit_outcome_is_unknown(&error) => {
				return Err(NativeParticipationFenceError::RenewalCommitUnknown(
					Arc::new(error),
				));
			}
			Err(error) if authority_lost(&error) => {
				return Err(NativeParticipationFenceError::AuthorityLost(Arc::new(
					error,
				)));
			}
			Err(error) => RenewalReply::Retry(Arc::new(error)),
		};
		if now >= self.confirmed_until {
			return Err(NativeParticipationFenceError::ConfirmedLifetimeElapsed);
		}
		if now >= self.operation_until {
			return Err(NativeParticipationFenceError::RenewalReplyLate);
		}
		Ok(reply)
	}
}

impl NativeParticipationFenceError {
	pub(crate) fn commit_outcome_is_unknown(&self) -> bool {
		match self {
			Self::RenewalTimedOut | Self::RenewalCommitUnknown(_) | Self::RenewalTaskAbandoned => {
				true
			}
			Self::AuthorityLost(source) => commit_outcome_is_unknown(source),
			Self::ConfirmedLifetimeElapsed
			| Self::RenewalReplyLate
			| Self::AdmissionFenced
			| Self::RuntimeAbandoned
			| Self::LocalClockDomain
			| Self::LocalConfirmationRejected(_) => false,
		}
	}
}
