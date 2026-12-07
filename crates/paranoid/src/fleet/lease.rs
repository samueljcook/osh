use super::error::{ClaimError, OperationError, RandomnessError};
use std::time::Duration as StdDuration;

/// Separator used when composing persisted lease keys from key parts.
pub const LEASE_KEY_SEPARATOR: &str = crate::contract::constants::KEY_SEPARATOR;

/// Maximum accepted persisted lease key length, in bytes.
pub const MAX_LEASE_KEY_LEN: usize = 2048;

/// Maximum accepted lease holder identifier length, in bytes.
pub const MAX_HOLDER_ID_LEN: usize = 512;

/// Minimum accepted positive lease duration.
pub const MIN_CLAIM_DURATION: StdDuration = StdDuration::from_secs(1);

const LEASE_TOKEN_LEN: usize = 32;

pub(crate) mod cleanup_target;
mod driver_io;
pub(crate) mod driver_timing;
pub(crate) mod engine;
mod error;
pub(crate) mod handle;
mod model;
pub(crate) mod owned_driver;
mod state;
pub(crate) mod v10;

pub(crate) use engine::{
	NativeLeaseBindings, NativeLeaseError, NativeLeaseSourceBindings, PgNativeLease,
};
pub use error::{
	ClaimDurationError, CoordinationKeyError, HolderIdError, HolderPrefixError, PersistedLeaseError,
};
pub(crate) use model::Token;
pub use model::{
	Claim, ClaimDuration, FencingToken, HolderId, HolderPrefix, HolderSnapshot, LeaseKey,
	MAX_HOLDER_PREFIX_LEN,
};
pub(crate) use state::{
	LeaseAcquisition, LeaseBindingError, LeaseComponent, TentativeLeaseAuthority,
};
pub(crate) use v10::schema::validate_schema_in_current_transaction;
pub(crate) use v10::source_bridge::LeaseSourceInitialPolicyError;
pub(crate) use v10::source_bridge::{LeaseSourceBindingError, LeaseSourceBridge};
pub use v10::store::StoreConfig;

pub(crate) use crate::contract::constants::{
	LEASE_ACQUIRE_LABEL, LEASE_RELEASE_LABEL, LEASE_RELEASE_UNDELIVERED_LABEL, LEASE_RENEW_LABEL,
	LEASE_SCHEMA_VALIDATE_CHECK_CONSTRAINTS_LABEL, LEASE_SCHEMA_VALIDATE_COLUMNS_LABEL,
	LEASE_SCHEMA_VALIDATE_EXPIRES_AT_INDEX_LABEL, LEASE_SCHEMA_VALIDATE_KEY_CONFLICT_ARBITER_LABEL,
};
