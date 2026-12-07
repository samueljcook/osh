//! Attribute names, rename rule tokens, and phase keywords recognized by `TsGen` derive.

pub(crate) const ATTR_DOC: &str = "doc";
pub(crate) const ATTR_SERDE: &str = "serde";
pub(crate) const ATTR_TSGEN: &str = "tsgen";

pub(crate) const TSGEN_CONCRETE: &str = "concrete";

pub(crate) const SERDE_CONTENT: &str = "content";
pub(crate) const SERDE_DEFAULT: &str = "default";
pub(crate) const SERDE_DENY_UNKNOWN_FIELDS: &str = "deny_unknown_fields";
pub(crate) const SERDE_DESERIALIZE: &str = "deserialize";
pub(crate) const SERDE_DESERIALIZE_WITH: &str = "deserialize_with";
pub(crate) const SERDE_FLATTEN: &str = "flatten";
pub(crate) const SERDE_RENAME: &str = "rename";
pub(crate) const SERDE_RENAME_ALL: &str = "rename_all";
pub(crate) const SERDE_RENAME_ALL_FIELDS: &str = "rename_all_fields";
pub(crate) const SERDE_SERIALIZE: &str = "serialize";
pub(crate) const SERDE_SERIALIZE_WITH: &str = "serialize_with";
pub(crate) const SERDE_SKIP: &str = "skip";
pub(crate) const SERDE_SKIP_DESERIALIZING: &str = "skip_deserializing";
pub(crate) const SERDE_SKIP_SERIALIZING: &str = "skip_serializing";
pub(crate) const SERDE_SKIP_SERIALIZING_IF: &str = "skip_serializing_if";
pub(crate) const SERDE_TAG: &str = "tag";
pub(crate) const SERDE_TRANSPARENT: &str = "transparent";
pub(crate) const SERDE_UNTAGGED: &str = "untagged";
pub(crate) const SERDE_WITH: &str = "with";

pub(crate) const RENAME_LOWERCASE: &str = "lowercase";
pub(crate) const RENAME_UPPERCASE: &str = "UPPERCASE";
pub(crate) const RENAME_PASCAL_CASE: &str = "PascalCase";
pub(crate) const RENAME_CAMEL_CASE: &str = "camelCase";
pub(crate) const RENAME_SNAKE_CASE: &str = "snake_case";
pub(crate) const RENAME_SCREAMING_SNAKE_CASE: &str = "SCREAMING_SNAKE_CASE";
pub(crate) const RENAME_KEBAB_CASE: &str = "kebab-case";
pub(crate) const RENAME_SCREAMING_KEBAB_CASE: &str = "SCREAMING-KEBAB-CASE";
