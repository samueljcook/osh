//! Metadata-based record mutations retain storage authority without requiring stored bodies.

use crate::records::{
	EncodedMetadataUpdate, EncodedRecord, PointRecordLock, RecordMetadata, StateTimestampMicros,
};

pub struct RecordMutationCurrentMetadata {
	pub live_metadata: Option<RecordMetadata>,
	pub observed_at: StateTimestampMicros,
}

pub trait RecordMetadataMutationLock: Sized + Send {
	type Error: std::error::Error + Send + Sync + 'static;
	fn current(&self) -> RecordMutationCurrentMetadata;
	fn write(self, record: EncodedRecord) -> impl Future<Output = Result<(), Self::Error>> + Send;
	fn delete(self) -> impl Future<Output = Result<bool, Self::Error>> + Send;
	fn keep(self) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

impl<L: PointRecordLock> RecordMetadataMutationLock for L {
	type Error = L::Error;
	fn current(&self) -> RecordMutationCurrentMetadata {
		let snapshot = self.snapshot();
		RecordMutationCurrentMetadata {
			live_metadata: snapshot.live_record().map(|record| record.metadata()),
			observed_at: snapshot.observed_at(),
		}
	}
	fn write(self, record: EncodedRecord) -> impl Future<Output = Result<(), Self::Error>> + Send {
		PointRecordLock::write(self, record)
	}
	fn delete(self) -> impl Future<Output = Result<bool, Self::Error>> + Send {
		PointRecordLock::delete(self)
	}
	fn keep(self) -> impl Future<Output = Result<(), Self::Error>> + Send {
		PointRecordLock::keep(self)
	}
}

/// Updating an existing body in place requires a physical route that preserves that body.
pub trait RecordMetadataUpdateLock: RecordMetadataMutationLock {
	fn update_metadata(
		self,
		update: EncodedMetadataUpdate,
	) -> impl Future<Output = Result<(), Self::Error>> + Send;
}
