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

#[cfg(test)]
mod tests {
	use super::*;
	use std::time::Duration;

	#[test]
	fn a_late_reply_fences_without_turning_a_known_result_into_an_unknown_commit() {
		let deadline = Instant::now();
		let window = RenewalWindow {
			operation_until: deadline,
			confirmed_until: deadline + Duration::from_secs(1),
		};
		for result in [
			Ok(()),
			Err(NativeParticipationError::ParticipationNotInstalled),
		] {
			let error = window.observe(result, deadline).unwrap_err();
			assert!(matches!(
				error,
				NativeParticipationFenceError::RenewalReplyLate
			));
			assert!(!error.commit_outcome_is_unknown());
		}
		assert!(NativeParticipationFenceError::RenewalTimedOut.commit_outcome_is_unknown());
		assert!(matches!(
			window.observe(Ok(()), window.confirmed_until),
			Err(NativeParticipationFenceError::ConfirmedLifetimeElapsed)
		));
	}
}
