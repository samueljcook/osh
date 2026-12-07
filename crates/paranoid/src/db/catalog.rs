use super::{PgIdentifier, PgQualifiedTableName};
pub(crate) use crate::contract::constants::{
	PG_BUILTIN_CHECK_EXPRESSIONS_SQL as BUILTIN_CHECK_EXPRESSIONS_SQL, PG_COLUMN_METADATA_SQL,
	PG_SINGLE_COLUMN_INDEX_EXISTS_SQL, PG_TIMESTAMPTZ_OPERATOR_CLASS as TIMESTAMPTZ_OPERATOR_CLASS,
	PG_USABLE_SINGLE_COLUMN_UNIQUE_INDEX_EXISTS_SQL, builtin_btree_index_conditions,
};
use primitives_rs::crypto::algorithms::blake3;
use primitives_rs::encoding::binary_to_text::ByteEncoding;

/// How a selection index `CREATE INDEX` statement runs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum IndexCreationMode {
	/// Runs inside a fresh-table creation transaction and fails if the index already exists.
	TransactionalNew,
	/// Runs outside a transaction with `CONCURRENTLY IF NOT EXISTS` so writes on populated tables
	/// are not blocked.
	OnlineConcurrently,
}

pub(crate) fn normalize_check_constraint_expression(expression: &str) -> String {
	let mut normalized = expression
		.chars()
		.filter(|character| !character.is_whitespace())
		.collect::<String>();

	while expression_has_single_outer_parentheses(&normalized) {
		normalized = normalized[1..normalized.len() - 1].to_owned();
	}

	normalized
}

fn expression_has_single_outer_parentheses(expression: &str) -> bool {
	if !expression.starts_with('(') || !expression.ends_with(')') {
		return false;
	}

	let mut depth = 0_i32;
	let final_index = expression.len() - 1;
	for (index, character) in expression.char_indices() {
		match character {
			'(' => depth += 1,
			')' => {
				depth -= 1;
				if depth == 0 && index != final_index {
					return false;
				}
			}
			_ => {}
		}
	}

	depth == 0
}

/// Normalizes only catalog expressions selected by `BUILTIN_CHECK_EXPRESSIONS_SQL`.
pub(crate) fn normalize_builtin_check_expression(expression: &str) -> String {
	let mut normalized = normalize_check_constraint_expression(expression)
		.replace("pg_catalog.octet_length(", "octet_length(")
		.replace("::pg_catalog.text", "::text");
	for operator in ["=", ">", "<="] {
		normalized = normalized.replace(&format!("OPERATOR(pg_catalog.{operator})"), operator);
	}
	normalized
}

pub(crate) struct MigrationObjectIdentifierInput<'a> {
	pub(crate) kind: &'a str,
	pub(crate) table_name: &'a PgQualifiedTableName,
	pub(crate) suffix: &'a str,
}

pub(crate) fn migration_object_identifier(
	input: MigrationObjectIdentifierInput<'_>,
) -> PgIdentifier {
	let quoted_table_name = input.table_name.quoted().to_string();
	let hash_input = [input.kind, quoted_table_name.as_str(), input.suffix].join("\0");
	let hash = blake3::hash(hash_input.as_bytes());
	PgIdentifier::new(format!(
		"{}_{}_{}",
		input.kind,
		input.suffix,
		ByteEncoding::HexLower.encode(&hash.as_bytes()[..8]),
	))
	.expect("generated migration object name must be valid")
}
