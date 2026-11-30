use std::fmt;

pub(crate) const SQLSTATE_UNIQUE_VIOLATION: &str = "23505";
pub(crate) const SQLSTATE_FOREIGN_KEY_VIOLATION: &str = "23503";
pub(crate) const SQLSTATE_CHECK_VIOLATION: &str = "23514";
pub(crate) const SQLSTATE_NOT_NULL_VIOLATION: &str = "23502";
pub(crate) const SQLSTATE_SERIALIZATION_FAILURE: &str = "40001";
pub(crate) const SQLSTATE_DEADLOCK_DETECTED: &str = "40P01";

/// Public SQLSTATE categories used by Paranoid storage code.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PgSqlState {
	/// SQLSTATE `23505`.
	UniqueViolation,
	/// SQLSTATE `23503`.
	ForeignKeyViolation,
	/// SQLSTATE `23514`.
	CheckViolation,
	/// SQLSTATE `23502`.
	NotNullViolation,
	/// SQLSTATE `40001`.
	SerializationFailure,
	/// SQLSTATE `40P01`.
	DeadlockDetected,
	/// Any SQLSTATE without a more specific Paranoid category.
	Other(String),
}

impl PgSqlState {
	/// Maps a five-byte SQLSTATE code into a public semantic category.
	pub fn from_code(code: impl AsRef<str>) -> Self {
		match code.as_ref() {
			SQLSTATE_UNIQUE_VIOLATION => Self::UniqueViolation,
			SQLSTATE_FOREIGN_KEY_VIOLATION => Self::ForeignKeyViolation,
			SQLSTATE_CHECK_VIOLATION => Self::CheckViolation,
			SQLSTATE_NOT_NULL_VIOLATION => Self::NotNullViolation,
			SQLSTATE_SERIALIZATION_FAILURE => Self::SerializationFailure,
			SQLSTATE_DEADLOCK_DETECTED => Self::DeadlockDetected,
			other => Self::Other(other.to_owned()),
		}
	}

	/// Returns this SQLSTATE category's raw five-byte code.
	pub fn as_str(&self) -> &str {
		match self {
			Self::UniqueViolation => SQLSTATE_UNIQUE_VIOLATION,
			Self::ForeignKeyViolation => SQLSTATE_FOREIGN_KEY_VIOLATION,
			Self::CheckViolation => SQLSTATE_CHECK_VIOLATION,
			Self::NotNullViolation => SQLSTATE_NOT_NULL_VIOLATION,
			Self::SerializationFailure => SQLSTATE_SERIALIZATION_FAILURE,
			Self::DeadlockDetected => SQLSTATE_DEADLOCK_DETECTED,
			Self::Other(code) => code,
		}
	}
}

impl fmt::Display for PgSqlState {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.as_str())
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn pg_sql_state_maps_known_codes_and_preserves_unknown_codes() {
		assert_eq!(
			PgSqlState::from_code(SQLSTATE_UNIQUE_VIOLATION),
			PgSqlState::UniqueViolation
		);
		assert_eq!(
			PgSqlState::from_code(SQLSTATE_FOREIGN_KEY_VIOLATION),
			PgSqlState::ForeignKeyViolation
		);
		assert_eq!(
			PgSqlState::from_code(SQLSTATE_CHECK_VIOLATION),
			PgSqlState::CheckViolation
		);
		assert_eq!(
			PgSqlState::from_code(SQLSTATE_NOT_NULL_VIOLATION),
			PgSqlState::NotNullViolation
		);
		assert_eq!(
			PgSqlState::from_code(SQLSTATE_SERIALIZATION_FAILURE),
			PgSqlState::SerializationFailure
		);
		assert_eq!(
			PgSqlState::from_code(SQLSTATE_DEADLOCK_DETECTED),
			PgSqlState::DeadlockDetected
		);

		let other = PgSqlState::from_code("ZZ999");
		assert_eq!(other, PgSqlState::Other("ZZ999".to_owned()));
		assert_eq!(other.as_str(), "ZZ999");
	}
}
