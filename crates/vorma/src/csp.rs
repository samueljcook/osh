//! Content-Security-Policy header assembly from Vorma's build-derived
//! [`CspSources`].

use std::error::Error as StdError;
use std::fmt;

use http::HeaderValue;

use crate::build_output::CspSources;

pub(crate) const CSP_NONE: &str = "'none'";
pub(crate) const CSP_SELF: &str = "'self'";

const DIRECTIVE_DEFAULT_SRC: &str = "default-src";
const DIRECTIVE_SCRIPT_SRC: &str = "script-src";
const DIRECTIVE_STYLE_SRC: &str = "style-src";
const DIRECTIVE_CONNECT_SRC: &str = "connect-src";
const DIRECTIVE_IMG_SRC: &str = "img-src";
const DIRECTIVE_FONT_SRC: &str = "font-src";
const DIRECTIVE_WORKER_SRC: &str = "worker-src";
const DIRECTIVE_BASE_URI: &str = "base-uri";
const DIRECTIVE_FRAME_ANCESTORS: &str = "frame-ancestors";
const DIRECTIVE_FORM_ACTION: &str = "form-action";

/// Validation error returned when serializing an invalid [`CspPolicy`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CspPolicyError {
	/// A CSP directive name was empty or contained characters outside ASCII
	/// letters, ASCII digits, and `-`.
	InvalidDirectiveName {
		/// Invalid directive name.
		name: String,
	},
	/// A value-bearing CSP directive was configured with zero source tokens.
	/// Use [`CspPolicy::set_flag_directive`] for valueless directives, or pass
	/// `["'none'"]` to block all sources on a fetch directive.
	EmptyDirectiveValues {
		/// Directive name with no source tokens.
		directive: String,
	},
	/// A CSP directive value token was empty or contained whitespace, `;`, `,`,
	/// or non-visible ASCII characters.
	InvalidSourceToken {
		/// Directive name containing the invalid token.
		directive: String,
		/// Invalid token.
		token: String,
	},
}

impl fmt::Display for CspPolicyError {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::InvalidDirectiveName { name } => {
				write!(formatter, "invalid CSP directive name {name:?}")
			}
			Self::EmptyDirectiveValues { directive } => {
				write!(
					formatter,
					"CSP directive {directive:?} has no source tokens; use set_flag_directive for valueless directives or pass \"'none'\""
				)
			}
			Self::InvalidSourceToken { directive, token } => {
				write!(
					formatter,
					"invalid CSP source token {token:?} in directive {directive:?}"
				)
			}
		}
	}
}

impl StdError for CspPolicyError {}

fn is_valid_directive_name(name: &str) -> bool {
	!name.is_empty()
		&& name
			.bytes()
			.all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn is_valid_source_token(token: &str) -> bool {
	!token.is_empty()
		&& token
			.bytes()
			.all(|byte| matches!(byte, 0x21..=0x7E) && byte != b';' && byte != b',')
}

fn sources_or_none(sources: &[String]) -> Vec<String> {
	if sources.is_empty() {
		vec![CSP_NONE.to_owned()]
	} else {
		sources.to_vec()
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum DirectiveValue {
	Sources(Vec<String>),
	Flag,
}

/// A Content-Security-Policy header builder that starts from Vorma's required
/// sources and lets an application extend or replace directives.
///
/// `CspPolicy` implements `TryFrom<CspPolicy> for http::HeaderValue`, so it can
/// be passed directly to `set_header(header::CONTENT_SECURITY_POLICY, policy)`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[must_use]
pub struct CspPolicy {
	directives: Vec<(String, DirectiveValue)>,
}

impl CspPolicy {
	/// Creates an empty policy with no directives.
	pub fn new() -> Self {
		Self::default()
	}

	/// Creates a strict default policy that admits the sources Vorma needs for
	/// page scripts, styles, API requests, images, fonts, and development
	/// sessions, and denies unlisted directives (`default-src 'none'`,
	/// `base-uri 'none'`, `frame-ancestors 'none'`, `form-action 'self'`).
	pub fn strict_defaults(sources: &CspSources) -> Self {
		Self::new()
			.set_directive(DIRECTIVE_DEFAULT_SRC, [CSP_NONE])
			.set_directive(DIRECTIVE_SCRIPT_SRC, sources_or_none(&sources.script_src))
			.set_directive(DIRECTIVE_STYLE_SRC, sources_or_none(&sources.style_src))
			.set_directive(DIRECTIVE_CONNECT_SRC, sources_or_none(&sources.connect_src))
			.set_directive(DIRECTIVE_IMG_SRC, sources_or_none(&sources.img_src))
			.set_directive(DIRECTIVE_FONT_SRC, sources_or_none(&sources.font_src))
			.set_directive(DIRECTIVE_WORKER_SRC, sources_or_none(&sources.worker_src))
			.set_directive(DIRECTIVE_BASE_URI, [CSP_NONE])
			.set_directive(DIRECTIVE_FRAME_ANCESTORS, [CSP_NONE])
			.set_directive(DIRECTIVE_FORM_ACTION, [CSP_SELF])
	}

	/// Sets or replaces the values for one value-bearing CSP directive,
	/// preserving directive order when replacing an existing directive.
	///
	/// Passing an empty iterator fails validation when formatting the policy.
	/// Use [`Self::set_flag_directive`] for valueless directives such as
	/// `upgrade-insecure-requests` or `sandbox`, or pass `["'none'"]` to block
	/// all sources on a fetch directive.
	pub fn set_directive<Value: Into<String>>(
		mut self,
		name: impl Into<String>,
		values: impl IntoIterator<Item = Value>,
	) -> Self {
		let name = name.into();
		let values = DirectiveValue::Sources(values.into_iter().map(Into::into).collect());
		if let Some((_, existing)) = self
			.directives
			.iter_mut()
			.find(|(existing_name, _)| existing_name.eq_ignore_ascii_case(&name))
		{
			*existing = values;
		} else {
			self.directives.push((name, values));
		}
		self
	}

	/// Sets or replaces a valueless flag directive such as
	/// `upgrade-insecure-requests` or `sandbox`, preserving directive order
	/// when replacing an existing directive.
	pub fn set_flag_directive(mut self, name: impl Into<String>) -> Self {
		let name = name.into();
		if let Some((_, existing)) = self
			.directives
			.iter_mut()
			.find(|(existing_name, _)| existing_name.eq_ignore_ascii_case(&name))
		{
			*existing = DirectiveValue::Flag;
		} else {
			self.directives.push((name, DirectiveValue::Flag));
		}
		self
	}

	/// Appends additional sources to a CSP directive. If the directive is absent,
	/// adds it. If the directive holds only `'none'` or is a valueless flag
	/// directive, replaces it with the added sources.
	pub fn add_sources<Value: Into<String>>(
		mut self,
		directive: impl Into<String>,
		sources: impl IntoIterator<Item = Value>,
	) -> Self {
		let directive = directive.into();
		let additions: Vec<String> = sources.into_iter().map(Into::into).collect();
		if additions.is_empty() {
			return self;
		}
		if let Some((_, existing)) = self
			.directives
			.iter_mut()
			.find(|(existing_name, _)| existing_name.eq_ignore_ascii_case(&directive))
		{
			match existing {
				DirectiveValue::Flag => {
					*existing = DirectiveValue::Sources(additions);
				}
				DirectiveValue::Sources(values) => {
					if values.len() == 1 && values[0].eq_ignore_ascii_case(CSP_NONE) {
						values.clear();
					}
					for source in additions {
						if !values.contains(&source) {
							values.push(source);
						}
					}
				}
			}
		} else {
			self.directives
				.push((directive, DirectiveValue::Sources(additions)));
		}
		self
	}

	/// Formats this policy as a `Content-Security-Policy` header value string
	/// after validating every directive name and source token.
	pub fn to_header_value(&self) -> Result<String, CspPolicyError> {
		let mut formatted = Vec::with_capacity(self.directives.len());
		for (name, value) in &self.directives {
			if !is_valid_directive_name(name) {
				return Err(CspPolicyError::InvalidDirectiveName { name: name.clone() });
			}
			match value {
				DirectiveValue::Flag => formatted.push(name.clone()),
				DirectiveValue::Sources(values) => {
					if values.is_empty() {
						return Err(CspPolicyError::EmptyDirectiveValues {
							directive: name.clone(),
						});
					}
					for token in values {
						if !is_valid_source_token(token) {
							return Err(CspPolicyError::InvalidSourceToken {
								directive: name.clone(),
								token: token.clone(),
							});
						}
					}
					formatted.push(format!("{name} {}", values.join(" ")));
				}
			}
		}
		Ok(formatted.join("; "))
	}
}

impl TryFrom<CspPolicy> for HeaderValue {
	type Error = CspPolicyError;

	fn try_from(policy: CspPolicy) -> Result<Self, Self::Error> {
		let value = policy.to_header_value()?;
		Ok(HeaderValue::from_str(&value)
			.expect("validated CSP directive names and source tokens are printable ASCII"))
	}
}

impl CspSources {
	/// Builds a strict default [`CspPolicy`] from these Vorma CSP sources.
	pub fn strict_policy(&self) -> CspPolicy {
		CspPolicy::strict_defaults(self)
	}
}
