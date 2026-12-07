//! Published Item key and scope authentication composes with opaque Raw bytes without a Document schema.

use primitives_rs::crypto::{
	encryption::{DecryptError, DecryptInput, EncryptError, EncryptInput, decrypt, encrypt},
	keysets::Keyset,
};
use primitives_rs::secret_bytes::SecretBytes;

use crate::kv::{Key, KeyError};
use crate::records::{RecordKey, RecordMetadata, StateTimestampMicros};
use crate::scope::ScopeIdentity;

mod mutation;
pub use mutation::{
	DecryptedRawLiveMutationCurrent, DecryptedRawLiveOrInitMutationResult,
	DecryptedRawMutationCurrent, DecryptedRawMutationResult, EncryptedRawMutation,
};

#[derive(Debug, thiserror::Error)]
pub(in crate::kv) enum PublishedItemKeyError {
	#[error("published Item encryption requires a UTF-8 key")]
	Utf8(#[source] std::str::Utf8Error),
	#[error("published Item encryption requires a canonical complete Key")]
	Key(#[source] KeyError),
}
pub(in crate::kv) fn prepare_published_item_key(
	key: &RecordKey,
) -> Result<Key, PublishedItemKeyError> {
	let text = std::str::from_utf8(key.as_bytes()).map_err(PublishedItemKeyError::Utf8)?;
	Key::from_persisted_text(text.to_owned()).map_err(PublishedItemKeyError::Key)
}

pub(in crate::kv) struct PublishedItemEncryptionFields<'a> {
	pub(in crate::kv) keyset: &'a Keyset,
	pub(in crate::kv) scope: Option<&'a ScopeIdentity>,
	pub(in crate::kv) key: &'a Key,
}
pub(in crate::kv) struct PublishedItemEncryption<'a> {
	keyset: &'a Keyset,
	associated_data: Vec<u8>,
}
impl<'a> PublishedItemEncryption<'a> {
	pub(crate) fn new(fields: PublishedItemEncryptionFields<'a>) -> Self {
		Self {
			keyset: fields.keyset,
			associated_data: item_associated_data(fields.scope, fields.key),
		}
	}
	pub(in crate::kv) fn encrypt(&self, plaintext: &[u8]) -> Result<Vec<u8>, EncryptError> {
		encrypt(
			self.keyset,
			EncryptInput {
				plaintext,
				associated_data: &self.associated_data,
			},
		)
	}
	pub(in crate::kv) fn decrypt(&self, envelope: &[u8]) -> Result<SecretBytes, DecryptError> {
		decrypt(
			self.keyset,
			DecryptInput {
				envelope,
				associated_data: &self.associated_data,
			},
		)
	}
}

use crate::contract::constants::{
	RAW_KV_APP_SCOPE_TAG as APP_SCOPE_TAG, RAW_KV_CORE_SCOPE_TAG as CORE_SCOPE_TAG,
	RAW_KV_ITEM_ASSOCIATED_DATA_HEADER as ITEM_ASSOCIATED_DATA_HEADER,
};

fn append_u32_length_prefixed(out: &mut Vec<u8>, bytes: &[u8]) {
	let len = u32::try_from(bytes.len()).expect("associated data field length fits in u32");
	out.extend_from_slice(&len.to_be_bytes());
	out.extend_from_slice(bytes);
}

fn item_associated_data(scope: Option<&ScopeIdentity>, key: &Key) -> Vec<u8> {
	let key_bytes = key.as_str().as_bytes();
	let scope_encoded_len = match scope {
		None => 1,
		Some(scope) => {
			1 + 4 + scope.storage().as_bytes().len() + 4 + scope.namespace().as_bytes().len()
		}
	};
	let mut associated_data = Vec::with_capacity(
		ITEM_ASSOCIATED_DATA_HEADER.len() + scope_encoded_len + 4 + key_bytes.len(),
	);
	associated_data.extend_from_slice(ITEM_ASSOCIATED_DATA_HEADER);
	match scope {
		None => associated_data.push(CORE_SCOPE_TAG),
		Some(scope) => {
			associated_data.push(APP_SCOPE_TAG);
			append_u32_length_prefixed(&mut associated_data, scope.storage().as_bytes());
			append_u32_length_prefixed(&mut associated_data, scope.namespace().as_bytes());
		}
	}
	append_u32_length_prefixed(&mut associated_data, key_bytes);
	associated_data
}

/// A live record's decrypted value and its metadata.
///
/// Paranoid zeroes the plaintext buffer when it is dropped. Copies that the app makes are not
/// zeroed.
pub struct DecryptedRawValue {
	plaintext: SecretBytes,
	metadata: RecordMetadata,
}
impl DecryptedRawValue {
	pub(crate) fn new(plaintext: SecretBytes, metadata: RecordMetadata) -> Self {
		Self {
			plaintext,
			metadata,
		}
	}
	/// The decrypted value.
	pub fn plaintext(&self) -> &SecretBytes {
		&self.plaintext
	}
	/// The record's expiry and modification time.
	pub fn metadata(&self) -> RecordMetadata {
		self.metadata
	}
	/// The decrypted value and the metadata.
	pub fn into_parts(self) -> (SecretBytes, RecordMetadata) {
		(self.plaintext, self.metadata)
	}
}
impl std::fmt::Debug for DecryptedRawValue {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("DecryptedRawValue").finish_non_exhaustive()
	}
}

/// The result of an encrypted read of one record: its decrypted live value, if any, and the
/// database time of the read.
pub struct DecryptedRawObservation {
	value: Option<DecryptedRawValue>,
	observed_at: StateTimestampMicros,
}
impl DecryptedRawObservation {
	pub(crate) fn new(value: Option<DecryptedRawValue>, observed_at: StateTimestampMicros) -> Self {
		Self { value, observed_at }
	}
	/// The decrypted live value, or `None` when the record is absent or expired.
	pub fn value(&self) -> Option<&DecryptedRawValue> {
		self.value.as_ref()
	}
	/// The database time of the read.
	pub fn observed_at(&self) -> StateTimestampMicros {
		self.observed_at
	}
	/// The value and the database time.
	pub fn into_parts(self) -> (Option<DecryptedRawValue>, StateTimestampMicros) {
		(self.value, self.observed_at)
	}
}
impl std::fmt::Debug for DecryptedRawObservation {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("DecryptedRawObservation")
			.finish_non_exhaustive()
	}
}
