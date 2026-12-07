//! Closed native sequence/event acquisition, without installation or payload authority.
//!
//! The fixed owning operation binds current core/scoped policy before calling this adapter.
//! Actual event encoding and selected sequence encoding remain its preparation obligation.

use crate::contract::BoundComponentContract;
use crate::db::WriteTx;
use crate::fleet::TopicKey;
use crate::fleet::payload::identity::NativeFleetPayloadIdentity;
use crate::fleet::scalar::NativeFleetScalarResource;
use crate::fleet::scalar_codec::{ScalarSchemaBinding, ScalarStateError};
use crate::fleet::topic::event_state::{TopicEventIdentity, TopicEventIdentityFields};
use crate::fleet::topic::state::TopicMetadataComponent;
use crate::installation::creation::PgNativeFleetScalarStorage;
use crate::records::postgres::PgPointStorage;
use crate::records::postgres::attempt_boundary::{
	GroupAttemptRejectionError, PgRecordGroupAttemptBudget,
};
use crate::records::postgres::record_set::{
	PgAcquiringRecordSet, PgPlacedRecordIdentity, PgRecordSetLock, PgRecordTarget,
	PgRecordTargetFields,
};
use crate::records::{
	EncodedRecord, RecordIdentity, RecordMutation, RecordNamespace, StateTimestampMicros,
};

mod error;
pub(in crate::fleet::topic) use error::{
	TopicPublicationRejectionError, TopicPublicationStorageError,
};

pub(in crate::fleet::topic) struct TopicSequenceTargetFields<'storage, 'policy, 'bound, 'code> {
	pub(in crate::fleet::topic) fleet_scalar: &'storage PgNativeFleetScalarStorage,
	pub(in crate::fleet::topic) component: &'policy TopicMetadataComponent,
	pub(in crate::fleet::topic) contract:
		&'policy BoundComponentContract<'bound, 'code, TopicMetadataComponent>,
}
/// Construction checks actual component/schema identity, but grants no current admission.
pub(in crate::fleet::topic) struct TopicSequenceTarget<'storage, 'policy> {
	fleet_scalar: &'storage PgNativeFleetScalarStorage,
	component: &'policy TopicMetadataComponent,
	schema: ScalarSchemaBinding<'policy, i64>,
}
impl<'storage, 'policy> TopicSequenceTarget<'storage, 'policy> {
	pub(in crate::fleet::topic) fn new(
		fields: TopicSequenceTargetFields<'storage, 'policy, '_, '_>,
	) -> Result<Self, ScalarStateError> {
		Ok(Self {
			fleet_scalar: fields.fleet_scalar,
			component: fields.component,
			schema: fields.component.bind_sequence(fields.contract)?,
		})
	}
	fn next(
		&self,
		acquiring: &PgAcquiringRecordSet<'_, '_>,
		identity: &PgPlacedRecordIdentity,
	) -> Result<i64, TopicPublicationRejectionError> {
		let current = acquiring
			.record(identity)
			.map_err(TopicPublicationRejectionError::Plan)?
			.map(|record| self.schema.decode_record(record))
			.transpose()
			.map_err(|error| TopicPublicationRejectionError::Sequence {
				identity: Box::new(identity.clone()),
				source: Box::new(error),
			})?;
		self.component.next_sequence(current).map_err(|error| {
			TopicPublicationRejectionError::Sequence {
				identity: Box::new(identity.clone()),
				source: Box::new(error),
			}
		})
	}
}

pub(in crate::fleet::topic) struct TopicEventTarget<'storage> {
	pub(in crate::fleet::topic) storage: &'storage PgPointStorage,
	pub(in crate::fleet::topic) namespace: &'storage RecordNamespace,
}
pub(in crate::fleet::topic) struct TopicPublicationLockFields<'a, 'tx, 'policy> {
	pub(in crate::fleet::topic) tx: &'a mut WriteTx<'tx>,
	pub(in crate::fleet::topic) sequence: TopicSequenceTarget<'a, 'policy>,
	pub(in crate::fleet::topic) events: TopicEventTarget<'a>,
	pub(in crate::fleet::topic) topic: &'a TopicKey,
	pub(in crate::fleet::topic) budget: PgRecordGroupAttemptBudget,
}

/// The sequence and derived event identities remain locked until consumption.
/// A success is physical preparation, not commit, a private grant or source exclusion.
pub(in crate::fleet::topic) struct PgTopicPublicationLock<'a, 'tx> {
	set: PgRecordSetLock<'a, 'tx>,
	sequence: PgPlacedRecordIdentity,
	event: PgPlacedRecordIdentity,
	topic_event_identity: TopicEventIdentity,
}
pub(in crate::fleet::topic) struct TopicPublicationRecords {
	pub(in crate::fleet::topic) sequence: EncodedRecord,
	pub(in crate::fleet::topic) event: EncodedRecord,
}
impl<'a, 'tx> PgTopicPublicationLock<'a, 'tx> {
	/// Locks the Topic sequence first, allocates the next sequence number while holding that
	/// exclusive lock, and acquires the newly allocated Topic event record in the same set.
	pub(in crate::fleet::topic) async fn acquire(
		fields: TopicPublicationLockFields<'a, 'tx, '_>,
	) -> Result<Result<Self, TopicPublicationRejectionError>, TopicPublicationStorageError> {
		if fields.budget.identity_count.get() < 2 {
			return Ok(Err(TopicPublicationRejectionError::Budget(
				GroupAttemptRejectionError::IdentityBudgetExhausted,
			)));
		}
		if fields.sequence.fleet_scalar.storage().table() == fields.events.storage.table()
			&& fields.sequence.fleet_scalar.topic_sequence() == fields.events.namespace
		{
			return Ok(Err(TopicPublicationRejectionError::OverlappingPlacement));
		}
		let sequence_record = RecordIdentity::new(
			fields.sequence.fleet_scalar.topic_sequence().clone(),
			NativeFleetScalarResource::TopicSequence(fields.topic).record_key(),
		);
		let sequence_target = PgRecordTarget::new(PgRecordTargetFields {
			storage: fields.sequence.fleet_scalar.storage(),
			record: sequence_record,
		});
		let sequence_identity = sequence_target.identity().clone();

		let mut set = PgAcquiringRecordSet::begin(fields.tx);
		set.acquire_known(vec![sequence_target], fields.budget.conflict_attempts)
			.await?;
		let next = match fields.sequence.next(&set, &sequence_identity) {
			Ok(next) => next,
			Err(rejection) => return reject_acquiring(set, rejection).await,
		};
		let topic_event_identity = TopicEventIdentity::new(TopicEventIdentityFields {
			topic: fields.topic.clone(),
			sequence: next,
		})
		.expect("actual checked Topic allocation is positive");
		let event_target = PgRecordTarget::new(PgRecordTargetFields {
			storage: fields.events.storage,
			record: RecordIdentity::new(
				fields.events.namespace.clone(),
				NativeFleetPayloadIdentity::TopicEvent(&topic_event_identity).record_key(),
			),
		});
		let event_identity = event_target.identity().clone();
		set.acquire_allocator_derived_target(event_target, fields.budget.conflict_attempts)
			.await?;
		match set.record(&event_identity) {
			Ok(None) => {}
			Ok(Some(_)) => {
				return reject_acquiring(
					set,
					TopicPublicationRejectionError::OccupiedEvent {
						identity: Box::new(event_identity),
					},
				)
				.await;
			}
			Err(rejection) => {
				return reject_acquiring(set, TopicPublicationRejectionError::Plan(rejection))
					.await;
			}
		}
		let set = set.finish().await?;
		Ok(Ok(Self {
			set,
			sequence: sequence_identity,
			event: event_identity,
			topic_event_identity,
		}))
	}
	pub(in crate::fleet::topic) fn topic_event_identity(&self) -> &TopicEventIdentity {
		&self.topic_event_identity
	}
	pub(in crate::fleet::topic) fn sequence_identity(&self) -> &PgPlacedRecordIdentity {
		&self.sequence
	}
	pub(in crate::fleet::topic) fn event_identity(&self) -> &PgPlacedRecordIdentity {
		&self.event
	}
	pub(in crate::fleet::topic) fn observed_at(&self) -> StateTimestampMicros {
		self.set.observed_at()
	}

	/// The owning actual bound codecs must prepare both records and all metadata before this call.
	/// Physical preparation still derives every projection/cleanup subset before any write.
	pub(in crate::fleet::topic) async fn apply(
		self,
		records: TopicPublicationRecords,
	) -> Result<Result<(), TopicPublicationRejectionError>, TopicPublicationStorageError> {
		let actions = vec![
			(self.sequence, RecordMutation::Write(records.sequence)),
			(self.event, RecordMutation::Write(records.event)),
		];
		let result = self.set.apply(actions).await?;
		Ok(result.map_err(TopicPublicationRejectionError::Plan))
	}
	/// The caller retains its pure preparation cause and pairs any cleanup error with that cause.
	pub(in crate::fleet::topic) async fn reject(self) -> Result<(), TopicPublicationStorageError> {
		self.set.keep().await?;
		Ok(())
	}
}

async fn reject_acquiring<'a, 'tx>(
	acquiring: PgAcquiringRecordSet<'a, 'tx>,
	rejection: TopicPublicationRejectionError,
) -> Result<
	Result<PgTopicPublicationLock<'a, 'tx>, TopicPublicationRejectionError>,
	TopicPublicationStorageError,
> {
	let cleanup = acquiring.keep().await;
	match cleanup {
		Ok(()) => Ok(Err(rejection)),
		Err(cleanup) => Err(TopicPublicationStorageError::RejectionCleanup {
			rejection_error: Box::new(rejection),
			cleanup_error: Box::new(cleanup),
		}),
	}
}
