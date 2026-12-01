//! Content-Security-Policy header assembly from Vorma's build-derived
//! [`CspSources`].

use std::fmt;

use http::HeaderValue;

use crate::build_output::CspSources;

/// A Content-Security-Policy header builder that starts from Vorma's required
/// sources and lets an application extend or replace directives.
///
/// `CspPolicy` implements `TryFrom<CspPolicy> for http::HeaderValue`, so it can
/// be passed directly to `set_header(header::CONTENT_SECURITY_POLICY, policy)`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[must_use]
pub struct CspPolicy {
	directives: Vec<(String, Vec<String>)>,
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
			.set_directive("default-src", ["'none'"])
			.set_directive("script-src", directive_values(&sources.script_src))
			.set_directive("style-src", directive_values(&sources.style_src))
			.set_directive("connect-src", directive_values(&sources.connect_src))
			.set_directive("img-src", directive_values(&sources.img_src))
			.set_directive("font-src", directive_values(&sources.font_src))
			.set_directive("worker-src", directive_values(&sources.worker_src))
			.set_directive("base-uri", ["'none'"])
			.set_directive("frame-ancestors", ["'none'"])
			.set_directive("form-action", ["'self'"])
	}

	/// Sets or replaces the values for one CSP directive, preserving directive
	/// order when replacing an existing directive.
	pub fn set_directive<Value: Into<String>>(
		mut self,
		name: impl Into<String>,
		values: impl IntoIterator<Item = Value>,
	) -> Self {
		let name = name.into();
		let values: Vec<String> = values.into_iter().map(Into::into).collect();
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

	/// Appends additional sources to a CSP directive. If the directive is absent,
	/// adds it. If the directive currently holds only `'none'`, replaces `'none'`
	/// with the added sources.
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
			if existing.len() == 1 && existing[0] == "'none'" {
				existing.clear();
			}
			for source in additions {
				if !existing.contains(&source) {
					existing.push(source);
				}
			}
		} else {
			self.directives.push((directive, additions));
		}
		self
	}

	/// Formats this policy as a `Content-Security-Policy` header value string.
	pub fn to_header_value(&self) -> String {
		self.directives
			.iter()
			.map(|(name, values)| {
				if values.is_empty() {
					format!("{name} 'none'")
				} else {
					format!("{name} {}", values.join(" "))
				}
			})
			.collect::<Vec<_>>()
			.join("; ")
	}
}

impl fmt::Display for CspPolicy {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str(&self.to_header_value())
	}
}

impl TryFrom<CspPolicy> for HeaderValue {
	type Error = http::Error;

	fn try_from(policy: CspPolicy) -> Result<Self, Self::Error> {
		HeaderValue::from_str(&policy.to_header_value()).map_err(http::Error::from)
	}
}

impl CspSources {
	/// Builds a strict default [`CspPolicy`] from these Vorma CSP sources.
	pub fn strict_policy(&self) -> CspPolicy {
		CspPolicy::strict_defaults(self)
	}
}

fn directive_values(values: &[String]) -> Vec<String> {
	if values.is_empty() {
		vec!["'none'".to_owned()]
	} else {
		values.to_vec()
	}
}
