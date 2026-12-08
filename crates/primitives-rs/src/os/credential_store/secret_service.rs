use super::{EntryIdentity, Error};
use crate::contract::{
	SECRET_SERVICE_ATTR_SERVICE, SECRET_SERVICE_ATTR_USERNAME, SECRET_SERVICE_CONTENT_TYPE,
	SECRET_SERVICE_LABEL_PREFIX,
};
use secret_service::{
	EncryptionType,
	blocking::{Item, SecretService},
};
use std::{collections::HashMap, sync::Arc};

pub(super) struct Store(Arc<SecretService<'static>>);

impl Store {
	pub(super) fn secret_service() -> Result<Self, Error> {
		// The Freedesktop Secret Service D-Bus specification permits only `plain` or
		// `dh-ietf1024-sha256-aes128-cbc-pkcs7` over the local Unix session socket, with
		// no post-quantum or AES-256 transport option.
		let session = SecretService::connect(EncryptionType::Dh).map_err(map_error)?;
		Ok(Self(Arc::new(session)))
	}

	pub(super) fn entry(&self, identity: EntryIdentity<'_>) -> Result<Entry, Error> {
		Ok(Entry {
			session: Arc::clone(&self.0),
			service: identity.service.to_owned(),
			account: identity.account.to_owned(),
		})
	}
}

pub(super) struct Entry {
	session: Arc<SecretService<'static>>,
	service: String,
	account: String,
}

impl Entry {
	fn attributes(&self) -> HashMap<&str, &str> {
		HashMap::from([
			(SECRET_SERVICE_ATTR_SERVICE, self.service.as_str()),
			(SECRET_SERVICE_ATTR_USERNAME, self.account.as_str()),
		])
	}

	fn find(&self) -> Result<Option<Item<'_>>, Error> {
		let found = self
			.session
			.search_items(self.attributes())
			.map_err(map_error)?;
		let mut matches = found
			.unlocked
			.into_iter()
			.map(|item| (item, false))
			.chain(found.locked.into_iter().map(|item| (item, true)));
		let Some((item, locked)) = matches.next() else {
			return Ok(None);
		};
		if matches.next().is_some() {
			return Err(Error::Ambiguous);
		}
		if locked {
			item.unlock().map_err(map_error)?;
		}
		Ok(Some(item))
	}

	pub(super) fn write(&self, bytes: &[u8]) -> Result<(), Error> {
		if let Some(item) = self.find()? {
			return item
				.set_secret(bytes, SECRET_SERVICE_CONTENT_TYPE)
				.map_err(map_error);
		}
		let collection = self.session.get_default_collection().map_err(map_error)?;
		if collection.is_locked().map_err(map_error)? {
			collection.unlock().map_err(map_error)?;
		}
		let label = format!(
			"{SECRET_SERVICE_LABEL_PREFIX}{}@{}",
			self.account, self.service
		);
		collection
			.create_item(
				&label,
				self.attributes(),
				bytes,
				true,
				SECRET_SERVICE_CONTENT_TYPE,
			)
			.map_err(map_error)?;
		Ok(())
	}

	pub(super) fn read(&self) -> Result<Vec<u8>, Error> {
		self.find()?
			.ok_or(Error::NotFound)?
			.get_secret()
			.map_err(map_error)
	}

	pub(super) fn delete(&self) -> Result<(), Error> {
		self.find()?
			.ok_or(Error::NotFound)?
			.delete()
			.map_err(map_error)
	}
}

fn map_error(error: secret_service::Error) -> Error {
	match error {
		secret_service::Error::Locked
		| secret_service::Error::NoResult
		| secret_service::Error::Prompt => Error::AccessUnavailable,
		_ => Error::BackendFailure,
	}
}
