//! Queue payload conversion checkpoints use work format version 2.

use super::super::UpgradeWorkError;
use super::ScanProgressWire;
use crate::contract::policy_wire::ComponentPolicyWire;
use crate::upgrade::policy::request::PolicyUpgradeRequestError;
use crate::upgrade::work::queue_checkpoint::QueueJobConversionCheckpoint;
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct QueueJobCheckpointWire<'a> {
	invariant: ComponentPolicyWire<'a>,
	progress: ScanProgressWire<'a>,
}

impl<'a> QueueJobCheckpointWire<'a> {
	pub(super) fn from_checkpoint(checkpoint: &'a QueueJobConversionCheckpoint) -> Self {
		Self {
			invariant: ComponentPolicyWire::from_policy(checkpoint.invariant()),
			progress: ScanProgressWire::from_progress(checkpoint.progress()),
		}
	}
	pub(super) fn into_checkpoint(self) -> Result<QueueJobConversionCheckpoint, UpgradeWorkError> {
		Ok(QueueJobConversionCheckpoint {
			invariant: self
				.invariant
				.into_policy()
				.map_err(PolicyUpgradeRequestError::from)?,
			progress: self.progress.into_progress(),
		})
	}
}
