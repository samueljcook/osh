//! Serde `rename_all` casing rules for struct fields and enum variants.

use crate::contract::{
	RENAME_CAMEL_CASE, RENAME_KEBAB_CASE, RENAME_LOWERCASE, RENAME_PASCAL_CASE,
	RENAME_SCREAMING_KEBAB_CASE, RENAME_SCREAMING_SNAKE_CASE, RENAME_SNAKE_CASE, RENAME_UPPERCASE,
};

#[derive(Clone, Copy)]
pub(crate) enum RenameRule {
	Lower,
	Upper,
	Pascal,
	Camel,
	Snake,
	ScreamingSnake,
	Kebab,
	ScreamingKebab,
}

impl RenameRule {
	pub(crate) fn parse(value: &str) -> Result<Self, String> {
		match value {
			RENAME_LOWERCASE => Ok(Self::Lower),
			RENAME_UPPERCASE => Ok(Self::Upper),
			RENAME_PASCAL_CASE => Ok(Self::Pascal),
			RENAME_CAMEL_CASE => Ok(Self::Camel),
			RENAME_SNAKE_CASE => Ok(Self::Snake),
			RENAME_SCREAMING_SNAKE_CASE => Ok(Self::ScreamingSnake),
			RENAME_KEBAB_CASE => Ok(Self::Kebab),
			RENAME_SCREAMING_KEBAB_CASE => Ok(Self::ScreamingKebab),
			_ => Err(format!("unsupported serde rename rule {value:?}")),
		}
	}

	pub(crate) fn apply_to_field(self, field: &str) -> String {
		match self {
			Self::Lower | Self::Snake => field.to_owned(),
			Self::Upper => field.to_ascii_uppercase(),
			Self::Pascal => pascal_case(field),
			Self::Camel => camel_case(&pascal_case(field)),
			Self::ScreamingSnake => field.to_ascii_uppercase(),
			Self::Kebab => field.replace('_', "-"),
			Self::ScreamingKebab => field.to_ascii_uppercase().replace('_', "-"),
		}
	}

	pub(crate) fn apply_to_variant(self, variant: &str) -> String {
		match self {
			Self::Pascal => variant.to_owned(),
			Self::Lower => variant.to_ascii_lowercase(),
			Self::Upper => variant.to_ascii_uppercase(),
			Self::Camel => camel_case(variant),
			Self::Snake => snake_case_variant(variant),
			Self::ScreamingSnake => snake_case_variant(variant).to_ascii_uppercase(),
			Self::Kebab => snake_case_variant(variant).replace('_', "-"),
			Self::ScreamingKebab => snake_case_variant(variant)
				.to_ascii_uppercase()
				.replace('_', "-"),
		}
	}
}

pub(crate) fn parse_rename_rule(value: &syn::LitStr) -> syn::Result<RenameRule> {
	RenameRule::parse(&value.value()).map_err(|err| syn::Error::new_spanned(value, err))
}

fn pascal_case(field: &str) -> String {
	field
		.split('_')
		.flat_map(|word| {
			let mut chars = word.chars();
			chars
				.next()
				.map(|first| first.to_ascii_uppercase())
				.into_iter()
				.chain(chars)
		})
		.collect()
}

fn camel_case(value: &str) -> String {
	let Some(first) = value.chars().next() else {
		return String::new();
	};
	let first_len = first.len_utf8();
	first.to_ascii_lowercase().to_string() + &value[first_len..]
}

fn snake_case_variant(variant: &str) -> String {
	let mut snake = String::new();
	for (index, ch) in variant.char_indices() {
		if index > 0 && ch.is_uppercase() {
			snake.push('_');
		}
		snake.push(ch.to_ascii_lowercase());
	}
	snake
}
