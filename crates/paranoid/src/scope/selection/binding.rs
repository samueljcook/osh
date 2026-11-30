//! Scope policies that Paranoid has checked against their declarations.

use super::ScopeSelection;
use crate::fleet::primitive_scope::{PrimitiveScopeBindingError, PrimitiveScopeDeclaration};
use crate::scope::{
	ComponentScopeDeclaration, ComponentScopeKind, DocumentScopeDeclaration, ScopeError,
	ScopeIdentity, ScopeOwner, ScopePolicy,
};
use std::fmt;

/// A target checked against the actual producer and complete retained projection functions.
pub(crate) struct CandidateDocumentScopePolicy {
	policy: ScopePolicy,
}

impl CandidateDocumentScopePolicy {
	pub(crate) fn new<T, C, P>(
		declaration: &DocumentScopeDeclaration<'_, '_, T, C, P>,
		policy: ScopePolicy,
	) -> Result<Self, ScopeBindingError> {
		declaration.bind_producer(&policy)?;
		declaration.bind_maintenance(&policy)?;
		Ok(Self { policy })
	}
	pub(crate) fn policy(&self) -> &ScopePolicy {
		&self.policy
	}
}

impl fmt::Debug for CandidateDocumentScopePolicy {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter
			.debug_struct("CandidateDocumentScopePolicy")
			.finish_non_exhaustive()
	}
}

impl ScopeSelection {
	pub(crate) fn from_document(candidate: CandidateDocumentScopePolicy) -> Self {
		Self {
			policy: candidate.policy,
		}
	}
	pub(crate) fn from_component<T>(
		declaration: &ComponentScopeDeclaration<'_, '_, T>,
		policy: ScopePolicy,
	) -> Result<Self, ScopeBindingError> {
		if declaration.kind() != ComponentScopeKind::Raw {
			return Err(ScopeError::WrongOwner.into());
		}
		declaration.bind(declaration.identity(), &policy)?;
		Ok(Self { policy })
	}
	/// Binds complete actual intrinsic code; structured payloads require their separate code owner.
	pub(crate) fn from_primitive(
		declaration: &PrimitiveScopeDeclaration<'_, '_>,
		policy: ScopePolicy,
	) -> Result<Self, ScopeBindingError> {
		if matches!(policy.owner(), ScopeOwner::Primitive(primitive) if matches!(primitive.payload(), crate::scope::PrimitivePayloadPolicy::Schema(_)))
		{
			return Err(ScopeBindingError::ActualPayloadCodeRequired {
				scope: policy.identity().clone(),
			});
		}
		declaration.require_writer(&policy)?;
		Ok(Self { policy })
	}
	pub(crate) fn from_payload_primitive<T, C>(
		declaration: &PrimitiveScopeDeclaration<'_, '_>,
		payload: &crate::scope::payload::PayloadSchemaDeclaration<'_, '_, T, C>,
		policy: ScopePolicy,
	) -> Result<Self, ScopeBindingError> {
		declaration.require_writer(&policy)?;
		payload.bind_reader(declaration.identity(), &policy)?;
		payload.bind_producer(declaration.identity(), &policy)?;
		Ok(Self { policy })
	}

	/// Intrinsic no-access meaning grants no permission to discard or adopt existing data.
	pub(crate) fn closed(policy: ScopePolicy) -> Result<Self, ScopeBindingError> {
		if !matches!(policy.owner(), ScopeOwner::Closed) {
			return Err(ScopeError::WrongOwner.into());
		}
		Ok(Self { policy })
	}
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ScopeBindingError {
	#[error("structured Primitive target requires its payload reader and producer")]
	ActualPayloadCodeRequired { scope: ScopeIdentity },
	#[error("scope target or role does not match scope declarations")]
	Scope(#[from] ScopeError),
	#[error("scope target does not bind its primitive family writer")]
	Primitive(#[from] PrimitiveScopeBindingError),
}
