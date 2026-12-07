pub(super) mod aggregate;
pub(super) mod delete;
pub(super) mod error;
pub(super) mod many;
pub(super) mod page;
pub(crate) mod scope;
pub(super) mod slot;
pub(crate) mod store;

use crate::records::postgres::PgPointStorage;
use crate::runtime::admission::PgNativeAdmission;
use crate::scope::RawScopeDeclaration;

/// Borrowed target bindings shared by every scoped native raw KV operation.
#[derive(Clone, Copy)]
pub(super) struct NativeRawScopeTarget<'a> {
	pub(super) declaration: &'a RawScopeDeclaration,
	pub(super) storage: &'a PgPointStorage,
	pub(super) admission: &'a PgNativeAdmission,
}
