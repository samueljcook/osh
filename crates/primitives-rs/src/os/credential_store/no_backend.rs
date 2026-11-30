//! Without a selected native backend, consumers can name the public credential
//! types but cannot construct a store or an entry.

use super::{EntryIdentity, Error};

pub(super) enum Store {}
pub(super) enum Entry {}

impl Store {
	pub(super) fn entry(&self, _identity: EntryIdentity<'_>) -> Result<Entry, Error> {
		match *self {}
	}
}

impl Entry {
	pub(super) fn read(&self) -> Result<Vec<u8>, Error> {
		match *self {}
	}

	pub(super) fn write(&self, _bytes: &[u8]) -> Result<(), Error> {
		match *self {}
	}

	pub(super) fn delete(&self) -> Result<(), Error> {
		match *self {}
	}
}
