//! Typed scalar SQL projection lookups and literals for Document index expressions and queries.

use std::fmt;

use crate::contract::constants::{
	PROJECTION_WIRE_HEX_FORMAT, PROJECTION_WIRE_TRUE_COVERAGE_JSONB_SQL, PROJECTION_WIRE_VALUE_KEY,
};
use crate::db::AuditedSqlBuilder;
use crate::kv::document::schema::IndexScalarType;
use crate::records::{IndexFields, IndexScalar};

/// A logical projection name; SQL and persisted JSON derive the same canonical hex key.
pub(crate) struct ProjectionFieldKey(String);

impl ProjectionFieldKey {
	pub(crate) fn new(name: String) -> Self {
		Self(name)
	}
	pub(crate) fn lookup<'a>(&self, fields: &'a IndexFields) -> Option<&'a IndexScalar> {
		fields.get(&self.0)
	}
	pub(super) fn append_json_lookup(&self, sql: &mut AuditedSqlBuilder) {
		sql.push_text("pg_catalog.jsonb_extract_path(index_fields, pg_catalog.encode(");
		sql.push_argument(self.0.as_bytes());
		sql.push_text(", '");
		sql.push_text(PROJECTION_WIRE_HEX_FORMAT);
		sql.push_text("'))");
	}
	pub(super) fn append_value_lookup(&self, sql: &mut AuditedSqlBuilder) {
		sql.push_text("pg_catalog.jsonb_extract_path_text(index_fields, pg_catalog.encode(");
		sql.push_argument(self.0.as_bytes());
		sql.push_text(", '");
		sql.push_text(PROJECTION_WIRE_HEX_FORMAT);
		sql.push_text("'), '");
		sql.push_text(PROJECTION_WIRE_VALUE_KEY);
		sql.push_text("')");
	}
}

impl fmt::Debug for ProjectionFieldKey {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("ProjectionFieldKey")
			.field("byte_len", &self.0.len())
			.finish()
	}
}

#[derive(Debug, thiserror::Error)]
#[error("projection scalar has another declared type")]
pub(crate) struct ProjectionScalarTypeMismatchError;

/// One runtime bind value for a parameterized document selection query.
pub(crate) enum SelectionBind<'a> {
	Bool(bool),
	Int64(i64),
	Bytes(&'a [u8]),
}

pub(super) fn append_scalar_parameter<'a>(
	kind: IndexScalarType,
	value: &'a IndexScalar,
	sql: &mut AuditedSqlBuilder,
	binds: &mut Vec<SelectionBind<'a>>,
) -> Result<(), ProjectionScalarTypeMismatchError> {
	if !kind.matches(value) {
		return Err(ProjectionScalarTypeMismatchError);
	}
	let param_index = binds.len() + 1;
	match value {
		IndexScalar::Boolean(value) => {
			sql.push_parameter(param_index);
			binds.push(SelectionBind::Bool(*value));
		}
		IndexScalar::SignedInteger(value) => {
			sql.push_parameter(param_index);
			binds.push(SelectionBind::Int64(*value));
		}
		IndexScalar::Timestamp(value) => {
			sql.push_parameter(param_index);
			binds.push(SelectionBind::Int64(value.as_i64()));
		}
		IndexScalar::BytewiseText(value) => {
			sql.push_text("(pg_catalog.encode(");
			sql.push_parameter(param_index);
			sql.push_text(", '");
			sql.push_text(PROJECTION_WIRE_HEX_FORMAT);
			sql.push_text("') COLLATE pg_catalog.\"C\")");
			binds.push(SelectionBind::Bytes(value.as_bytes()));
		}
		IndexScalar::Bytes(value) => {
			sql.push_parameter(param_index);
			binds.push(SelectionBind::Bytes(value.as_slice()));
		}
	}
	Ok(())
}

pub(super) fn append_true_coverage(sql: &mut AuditedSqlBuilder) {
	sql.push_text(PROJECTION_WIRE_TRUE_COVERAGE_JSONB_SQL);
}
