use super::{EntryIdentity, Error};
use apple_native_keyring_store::keychain;
use keyring_core::api::CredentialStoreApi;
use std::sync::Arc;
use zeroize::Zeroize;

pub(super) struct Store(Arc<keychain::Store>);

impl Store {
	pub(super) fn macos_keychain() -> Result<Self, Error> {
		keychain::Store::new().map(Self).map_err(map_error)
	}

	pub(super) fn entry(&self, identity: EntryIdentity<'_>) -> Result<Entry, Error> {
		self.0
			.build(identity.service, identity.account, None)
			.map(Entry)
			.map_err(map_error)
	}
}

pub(super) struct Entry(keyring_core::Entry);

impl Entry {
	pub(super) fn write(&self, bytes: &[u8]) -> Result<(), Error> {
		self.0.set_secret(bytes).map_err(map_error)
	}
	pub(super) fn read(&self) -> Result<Vec<u8>, Error> {
		self.0.get_secret().map_err(map_error)
	}
	pub(super) fn delete(&self) -> Result<(), Error> {
		self.0.delete_credential().map_err(map_error)
	}
}

fn map_error(error: keyring_core::Error) -> Error {
	match error {
		keyring_core::Error::NoEntry => Error::NotFound,
		keyring_core::Error::NoStorageAccess(_) => Error::AccessUnavailable,
		keyring_core::Error::PlatformFailure(source) => {
			if let Some(error) = source.downcast_ref::<security_framework::base::Error>()
				// The native adapter reports these Security.framework access errors
				// as PlatformFailure rather than NoStorageAccess.
				// errSecUserCanceled, errSecAuthFailed, errSecNoDefaultKeychain,
				// errSecInteractionNotAllowed, and errSecInteractionRequired.
				&& matches!(error.code(), -128 | -25293 | -25307 | -25308 | -25315)
			{
				return Error::AccessUnavailable;
			}
			Error::BackendFailure
		}
		keyring_core::Error::Ambiguous(_) => Error::Ambiguous,
		keyring_core::Error::BadEncoding(mut bytes)
		| keyring_core::Error::BadDataFormat(mut bytes, _) => {
			bytes.zeroize();
			Error::InvalidStoredValue
		}
		keyring_core::Error::BadStoreFormat(_) => Error::InvalidStore,
		keyring_core::Error::TooLong(_, _) | keyring_core::Error::Invalid(_, _) => {
			Error::BackendRejectedValue
		}
		keyring_core::Error::NotSupportedByStore(_) => Error::Unsupported,
		_ => Error::BackendFailure,
	}
}
