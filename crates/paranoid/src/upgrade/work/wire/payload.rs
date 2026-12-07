//! Closed Primitive payload conversion procedure and explicit required cursor values.

use serde::{Deserialize, Serialize};

use crate::scope::wire::ScopePolicyWire;
use crate::upgrade::policy::request::PolicyUpgradeRequestError;

use super::super::UpgradeWorkError;
use super::super::payload_checkpoint::{PayloadCheckpointProcedure, PayloadConversionCheckpoint};
use super::ScanProgressWire;

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum ProcedureWire {
	PrimitivePayloadSelectedWriterConversionV1 {},
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PayloadCheckpointWire<'a> {
	invariant: ScopePolicyWire<'a>,
	procedure: ProcedureWire,
	progress: ScanProgressWire<'a>,
}
impl<'a> PayloadCheckpointWire<'a> {
	pub(super) fn from_checkpoint(checkpoint: &'a PayloadConversionCheckpoint) -> Self {
		Self {
			invariant: ScopePolicyWire::from_policy(checkpoint.invariant()),
			procedure: match checkpoint.procedure() {
				PayloadCheckpointProcedure::PrimitivePayloadSelectedWriterConversionV1 => {
					ProcedureWire::PrimitivePayloadSelectedWriterConversionV1 {}
				}
			},
			progress: ScanProgressWire::from_progress(checkpoint.progress()),
		}
	}
	pub(super) fn into_checkpoint(self) -> Result<PayloadConversionCheckpoint, UpgradeWorkError> {
		Ok(PayloadConversionCheckpoint {
			invariant: self
				.invariant
				.into_policy()
				.map_err(PolicyUpgradeRequestError::from)?,
			procedure: match self.procedure {
				ProcedureWire::PrimitivePayloadSelectedWriterConversionV1 {} => {
					PayloadCheckpointProcedure::PrimitivePayloadSelectedWriterConversionV1
				}
			},
			progress: self.progress.into_progress(),
		})
	}
}
