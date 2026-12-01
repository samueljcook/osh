//! Generic deployment skew-protection configuration plus an optional Vercel
//! deployment adapter ([`vercel`]).
//!
//! Core Vorma does not read deployment-vendor environment variables or reserve
//! vendor-specific query keys unless an application explicitly configures
//! [`SkewProtection`] (for example via [`vercel::from_env`]).

/// Deployment skew-protection configuration supplied to [`crate::App`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SkewProtection {
	/// Skew protection is off.
	#[default]
	Off,
	/// Skew protection is on for the configured deployment identifier, query
	/// parameter name, and optional request header name.
	Enabled {
		/// Deployment identifier sent by the browser client.
		deployment_id: DeploymentId,
		/// Query parameter key reserved for deployment routing (for example
		/// `"dpl"` on Vercel).
		query_param_name: String,
		/// Optional HTTP header name carried on client API requests (for
		/// example `"x-deployment-id"` on Vercel).
		header_name: Option<String>,
	},
}

impl SkewProtection {
	/// Constructs a custom deployment skew-protection configuration.
	///
	/// Returns `None` if `query_param_name` is empty or contains non-visible
	/// ASCII characters, or if `header_name` is `Some("")` or invalid ASCII.
	pub fn custom(
		deployment_id: DeploymentId,
		query_param_name: impl Into<String>,
		header_name: Option<String>,
	) -> Option<Self> {
		let query_param_name = query_param_name.into();
		if !is_visible_ascii(&query_param_name) {
			return None;
		}
		if let Some(ref header) = header_name
			&& !is_visible_ascii(header)
		{
			return None;
		}
		Some(Self::Enabled {
			deployment_id,
			query_param_name,
			header_name,
		})
	}

	/// The active deployment identifier, if skew protection is enabled.
	pub fn deployment_id(&self) -> Option<&str> {
		match self {
			Self::Off => None,
			Self::Enabled { deployment_id, .. } => Some(deployment_id.as_str()),
		}
	}

	/// The reserved deployment query parameter name, if skew protection is enabled.
	pub fn reserved_query_key(&self) -> Option<&str> {
		match self {
			Self::Off => None,
			Self::Enabled {
				query_param_name, ..
			} => Some(query_param_name.as_str()),
		}
	}

	/// The optional HTTP header name for deployment routing, if skew protection is enabled.
	pub fn header_name(&self) -> Option<&str> {
		match self {
			Self::Off => None,
			Self::Enabled { header_name, .. } => header_name.as_deref(),
		}
	}
}

/// A deployment identifier: one or more visible ASCII characters (`!` through
/// `~`), with no whitespace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeploymentId(String);

impl DeploymentId {
	/// Parses a deployment identifier, returning `None` for empty text or text
	/// that contains non-visible ASCII characters.
	pub fn new(deployment_id: impl Into<String>) -> Option<Self> {
		let deployment_id = deployment_id.into();
		is_visible_ascii(&deployment_id).then_some(Self(deployment_id))
	}

	/// The deployment identifier's text.
	pub fn as_str(&self) -> &str {
		&self.0
	}
}

/// Whether `text` is one or more visible ASCII characters, `!` through `~`.
pub(crate) fn is_visible_ascii(text: &str) -> bool {
	!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_graphic())
}

/// Optional Vercel deployment skew-protection adapter.
///
/// Applications deployed on Vercel opt in explicitly by passing
/// `vorma::vercel::from_env()?` to [`crate::AppBuilder::skew_protection`].
pub mod vercel {
	use super::{DeploymentId, SkewProtection};

	/// The query parameter key that Vercel skew protection reads.
	pub const DEPLOYMENT_QUERY_KEY: &str = "dpl";

	/// The HTTP request header that Vercel skew protection reads on API calls.
	pub const DEPLOYMENT_HEADER: &str = "x-deployment-id";

	const VERCEL_SKEW_PROTECTION_ENABLED_ENV_VAR: &str = "VERCEL_SKEW_PROTECTION_ENABLED";
	const VERCEL_DEPLOYMENT_ID_ENV_VAR: &str = "VERCEL_DEPLOYMENT_ID";

	/// Creates a Vercel [`SkewProtection`] configuration from a deployment ID.
	pub fn from_deployment_id(deployment_id: DeploymentId) -> SkewProtection {
		SkewProtection::Enabled {
			deployment_id,
			query_param_name: DEPLOYMENT_QUERY_KEY.to_owned(),
			header_name: Some(DEPLOYMENT_HEADER.to_owned()),
		}
	}

	/// Reads Vercel skew-protection settings from `VERCEL_SKEW_PROTECTION_ENABLED`
	/// and `VERCEL_DEPLOYMENT_ID`.
	///
	/// `VERCEL_SKEW_PROTECTION_ENABLED` accepts `true`, `yes`, `on`, `1`, and `y`,
	/// or `false`, `no`, `off`, `0`, and `n` (case-sensitive).
	pub fn from_env() -> Result<SkewProtection, String> {
		let Some(enabled) = std::env::var_os(VERCEL_SKEW_PROTECTION_ENABLED_ENV_VAR) else {
			return Ok(SkewProtection::Off);
		};
		let enabled = match enabled.to_str() {
			Some("true" | "yes" | "on" | "1" | "y") => true,
			Some("false" | "no" | "off" | "0" | "n") => false,
			_ => {
				return Err(format!(
					"{VERCEL_SKEW_PROTECTION_ENABLED_ENV_VAR} must be one of true, yes, on, 1, y, false, no, off, 0, or n"
				));
			}
		};
		if !enabled {
			return Ok(SkewProtection::Off);
		}
		match std::env::var(VERCEL_DEPLOYMENT_ID_ENV_VAR)
			.ok()
			.and_then(DeploymentId::new)
		{
			Some(deployment_id) => Ok(from_deployment_id(deployment_id)),
			None => Err(format!(
				"{VERCEL_SKEW_PROTECTION_ENABLED_ENV_VAR} enables Vercel skew protection, but {VERCEL_DEPLOYMENT_ID_ENV_VAR} is not set to a deployment ID of one or more visible ASCII characters"
			)),
		}
	}
}
