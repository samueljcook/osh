//! Shared protocol, storage, cryptographic domain, and CLI constants for `labs-rs`.

/// Stored encrypted vault file name inside the vault directory.
pub const VAULT_FILE: &str = "vault.json";
/// Process lock file name inside the vault directory.
pub const LOCK_FILE: &str = "vault.lock";
/// Ignore file name written inside the vault directory when absent.
pub const IGNORE_FILE: &str = ".gitignore";
/// Ignore file contents that prevent Git from tracking vault files.
pub const IGNORE_CONTENT: &[u8] = b"*\n";

/// Stored vault record format version.
pub const RECORD_FORMAT_VERSION: u32 = 1;
/// Root purpose string for deriving the vault keyset hierarchy.
pub const KEYSET_PURPOSE: &str = "labs-rs.local-env-vault.v1";
/// Child keyset purpose string for encrypting individual environment values.
pub const ENCRYPTION_CHILD_PURPOSE: &str = "environment-values";
/// Child keyset purpose string for authenticating the complete vault record.
pub const AUTHENTICATION_CHILD_PURPOSE: &str = "record-authentication";
/// Hash domain purpose for binding the password-encrypted master key.
pub const MASTER_KEY_CONTEXT_PURPOSE: &[u8] = b"labs-rs/local-env-vault/master-key/v1";
/// Hash domain purpose for binding individual encrypted environment values.
pub const VALUE_CONTEXT_PURPOSE: &[u8] = b"labs-rs/local-env-vault/value/v1";

/// Subcommand name for interactive vault configuration.
pub const CMD_CONFIGURE: &str = "configure";
/// Subcommand name for checking profile completeness without decryption.
pub const CMD_CHECK: &str = "check";
/// Subcommand name for decrypting a profile and launching a child command.
pub const CMD_RUN: &str = "run";
/// Separator between the `run` profile argument and the child command.
pub const CMD_ARG_SEPARATOR: &str = "--";
