//! Closed document conversion procedure and explicit required cursor values.

use serde::{Deserialize, Serialize};

use crate::scope::wire::ScopePolicyWire;
use crate::upgrade::policy::request::PolicyUpgradeRequestError;

use super::super::UpgradeWorkError;
use super::super::document_checkpoint::{
	DocumentCheckpointProcedure, DocumentConversionCheckpoint,
};
use super::ScanProgressWire;

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum ProcedureWire {
	DocumentSelectedWriterConversionV1 {},
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DocumentCheckpointWire<'a> {
	invariant: ScopePolicyWire<'a>,
	procedure: ProcedureWire,
	progress: ScanProgressWire<'a>,
}
impl<'a> DocumentCheckpointWire<'a> {
	pub(super) fn from_checkpoint(checkpoint: &'a DocumentConversionCheckpoint) -> Self {
		Self {
			invariant: ScopePolicyWire::from_policy(checkpoint.invariant()),
			procedure: match checkpoint.procedure() {
				DocumentCheckpointProcedure::DocumentSelectedWriterConversionV1 => {
					ProcedureWire::DocumentSelectedWriterConversionV1 {}
				}
			},
			progress: ScanProgressWire::from_progress(checkpoint.progress()),
		}
	}
	pub(super) fn into_checkpoint(self) -> Result<DocumentConversionCheckpoint, UpgradeWorkError> {
		Ok(DocumentConversionCheckpoint {
			invariant: self
				.invariant
				.into_policy()
				.map_err(PolicyUpgradeRequestError::from)?,
			procedure: match self.procedure {
				ProcedureWire::DocumentSelectedWriterConversionV1 {} => {
					DocumentCheckpointProcedure::DocumentSelectedWriterConversionV1
				}
			},
			progress: self.progress.into_progress(),
		})
	}
}
