//! Unit tests for `PoolConfig`, `build_pooler_safe_pg_connect_options`, and
//! `build_pg_pool_options`.

use super::{
	DatabaseTls, PoolConfig, PoolConfigError, build_pg_pool_options,
	build_pooler_safe_pg_connect_options,
};
use secrecy::SecretString;
use sqlx::ConnectOptions;
use sqlx::postgres::PgSslMode;
use std::collections::BTreeMap;
use std::time::Duration;

const URL: &str = "postgres://database-user:super-secret@localhost:5432/app";

fn test_pool_config(database_url: &str) -> PoolConfig {
	PoolConfig {
		database_url: SecretString::from(database_url.to_owned()),
		tls: DatabaseTls::Disabled,
		application_name: "paranoid-unit-test".to_owned(),
		max_connections: 10,
		min_connections: 0,
		acquire_timeout: Duration::from_secs(60 * 60),
		idle_timeout: Some(Duration::from_secs(10 * 60)),
		max_lifetime: Some(Duration::from_secs(30 * 60)),
		client_connection_check_interval: Duration::from_millis(500),
	}
}

/// Both builders give the same verdict, and a rejection never contains the URL text.
fn assert_rejected(config: &PoolConfig, url: &str) {
	for outcome in [
		build_pooler_safe_pg_connect_options(config).map(drop),
		build_pg_pool_options(config).map(drop),
	] {
		let error = outcome.expect_err("the configuration is rejected");
		for text in [error.to_string(), format!("{error:?}")] {
			assert!(!text.contains("super-secret"), "{text}");
			assert!(url.trim().is_empty() || !text.contains(url), "{text}");
		}
	}
}

#[test]
fn the_config_in_these_tests_is_accepted() {
	let config = test_pool_config(URL);
	build_pooler_safe_pg_connect_options(&config).expect("connect options");
	build_pg_pool_options(&config).expect("pool options");
}

#[test]
fn blank_application_names_are_rejected() {
	for name in ["", "  ", "\n\t", "a\0b"] {
		let mut config = test_pool_config(URL);
		config.application_name = name.to_owned();
		assert!(
			matches!(
				build_pooler_safe_pg_connect_options(&config),
				Err(PoolConfigError::InvalidConfig { .. })
			),
			"{name:?}"
		);
	}
}

#[test]
fn urls_that_are_not_pg_urls_are_rejected_without_showing_them() {
	for url in [
		"https://user:super-secret@example.test/db",
		"mysql://user:super-secret@example.test/db",
		"not a url, super-secret",
		"",
		"   ",
	] {
		assert_rejected(&test_pool_config(url), url);
	}
	for url in [
		"postgres://user:secret@example.test/db",
		"postgresql://user:secret@example.test/db",
	] {
		build_pooler_safe_pg_connect_options(&test_pool_config(url)).expect(url);
	}
}

#[test]
fn settings_that_the_config_owns_are_rejected_in_the_url_without_showing_it() {
	for url in [
		"postgres://user:super-secret@example.test/db?sslmode=disable",
		"postgres://user:super-secret@example.test/db?sslrootcert=/secret/ca.pem",
		"postgres://user:super-secret@example.test/db?application_name=other",
		"postgres://user:super-secret@example.test/db?statement-cache-capacity=100",
	] {
		assert_rejected(&test_pool_config(url), url);
	}
}

#[test]
fn certificate_verification_needs_root_certificates() {
	let mut config = test_pool_config(URL);
	config.tls = DatabaseTls::VerifyFull {
		root_certificates: Vec::new(),
	};
	assert!(matches!(
		build_pooler_safe_pg_connect_options(&config),
		Err(PoolConfigError::InvalidConfig { .. })
	));
}

#[test]
fn the_url_and_its_password_stay_out_of_the_config_inspection() {
	let config = test_pool_config(URL);
	for text in [format!("{config:?}"), format!("{config:#?}")] {
		assert!(!text.contains("super-secret"), "{text}");
		assert!(!text.contains("postgres://"), "{text}");
	}
}

#[test]
fn a_timeout_of_none_is_the_named_choice_to_have_none() {
	let mut config = test_pool_config(URL);
	config.idle_timeout = None;
	config.max_lifetime = None;
	let options = build_pg_pool_options(&config).expect("pool options");
	assert_eq!(options.get_idle_timeout(), None);
	assert_eq!(options.get_max_lifetime(), None);
}

#[test]
fn each_tls_mode_selects_its_ssl_mode() {
	for (tls, expected) in [
		(DatabaseTls::Disabled, PgSslMode::Disable),
		(DatabaseTls::Required, PgSslMode::Require),
		(
			DatabaseTls::VerifyFull {
				root_certificates: b"-----BEGIN CERTIFICATE-----\n-----END CERTIFICATE-----\n"
					.to_vec(),
			},
			PgSslMode::VerifyFull,
		),
		(
			DatabaseTls::VerifyFullWithPublicRoots,
			PgSslMode::VerifyFull,
		),
	] {
		let mut config = test_pool_config(URL);
		config.tls = tls;
		let options = build_pooler_safe_pg_connect_options(&config).expect("connect options");
		assert_eq!(
			format!("{:?}", options.get_ssl_mode()),
			format!("{expected:?}")
		);
	}
}

#[test]
fn pooler_safe_connect_options_use_zero_statement_cache_capacity_and_configured_tls() {
	let mut config = test_pool_config("postgres://paranoid:secret@127.0.0.1:5432/paranoid_test");
	config.application_name = "paranoid_db_foundation_test".to_owned();
	config.tls = DatabaseTls::VerifyFull {
		root_certificates: b"-----BEGIN CERTIFICATE-----\n-----END CERTIFICATE-----\n".to_vec(),
	};

	let options = build_pooler_safe_pg_connect_options(&config).expect("connect options");
	let url = options.to_url_lossy();
	let query_pairs = url.query_pairs().into_owned().collect::<BTreeMap<_, _>>();

	assert_eq!(
		query_pairs
			.get("statement-cache-capacity")
			.map(String::as_str),
		Some("0")
	);
	assert_eq!(
		options.get_application_name(),
		Some("paranoid_db_foundation_test")
	);
	assert!(matches!(options.get_ssl_mode(), PgSslMode::VerifyFull));
}

#[test]
fn connect_options_use_the_configured_tls_mode() {
	let mut config = test_pool_config("postgres://paranoid:secret@127.0.0.1:5432/paranoid_test");
	config.tls = DatabaseTls::Required;

	let options = build_pooler_safe_pg_connect_options(&config).expect("connect options");

	assert!(matches!(options.get_ssl_mode(), PgSslMode::Require));
}

#[test]
fn pool_options_use_explicit_config_values() {
	let mut config = test_pool_config("postgres://paranoid:secret@localhost/paranoid_test");
	config.max_connections = 17;
	config.min_connections = 3;
	config.acquire_timeout = Duration::from_secs(11);
	config.idle_timeout = Some(Duration::from_secs(23));
	config.max_lifetime = Some(Duration::from_secs(41));

	let options = build_pg_pool_options(&config).expect("pool options");

	assert_eq!(options.get_max_connections(), 17);
	assert_eq!(options.get_min_connections(), 3);
	assert_eq!(options.get_acquire_timeout(), Duration::from_secs(11));
	assert_eq!(options.get_idle_timeout(), Some(Duration::from_secs(23)));
	assert_eq!(options.get_max_lifetime(), Some(Duration::from_secs(41)));
}

#[test]
fn pool_config_rejects_ambiguous_or_useless_values() {
	let mut zero_max = test_pool_config("postgres://paranoid:secret@localhost/paranoid_test");
	zero_max.max_connections = 0;
	assert!(matches!(
		build_pg_pool_options(&zero_max),
		Err(PoolConfigError::InvalidConfig { .. })
	));

	let mut excessive_min = test_pool_config("postgres://paranoid:secret@localhost/paranoid_test");
	excessive_min.max_connections = 2;
	excessive_min.min_connections = 3;
	assert!(matches!(
		build_pg_pool_options(&excessive_min),
		Err(PoolConfigError::InvalidConfig { .. })
	));

	let mut empty_application_name =
		test_pool_config("postgres://paranoid:secret@localhost/paranoid_test");
	empty_application_name.application_name = String::new();
	assert!(matches!(
		build_pooler_safe_pg_connect_options(&empty_application_name),
		Err(PoolConfigError::InvalidConfig { .. })
	));

	let mut zero_acquire_timeout =
		test_pool_config("postgres://paranoid:secret@localhost/paranoid_test");
	zero_acquire_timeout.acquire_timeout = Duration::ZERO;
	assert!(matches!(
		build_pg_pool_options(&zero_acquire_timeout),
		Err(PoolConfigError::InvalidConfig { .. })
	));

	let mut zero_idle_timeout =
		test_pool_config("postgres://paranoid:secret@localhost/paranoid_test");
	zero_idle_timeout.idle_timeout = Some(Duration::ZERO);
	assert!(matches!(
		build_pg_pool_options(&zero_idle_timeout),
		Err(PoolConfigError::InvalidConfig { .. })
	));

	let mut zero_max_lifetime =
		test_pool_config("postgres://paranoid:secret@localhost/paranoid_test");
	zero_max_lifetime.max_lifetime = Some(Duration::ZERO);
	assert!(matches!(
		build_pg_pool_options(&zero_max_lifetime),
		Err(PoolConfigError::InvalidConfig { .. })
	));

	for invalid_interval in [
		Duration::ZERO,
		Duration::from_micros(500),
		Duration::from_micros(1_500),
		Duration::from_millis(u64::from(i32::MAX as u32) + 1),
	] {
		let mut invalid = test_pool_config("postgres://paranoid:secret@localhost/paranoid_test");
		invalid.client_connection_check_interval = invalid_interval;
		assert!(
			matches!(
				build_pg_pool_options(&invalid),
				Err(PoolConfigError::InvalidConfig { .. })
			),
			"{invalid_interval:?}"
		);
	}
	for valid_interval in [
		Duration::from_millis(1),
		Duration::from_millis(i32::MAX as u64),
	] {
		let mut valid = test_pool_config("postgres://paranoid:secret@localhost/paranoid_test");
		valid.client_connection_check_interval = valid_interval;
		build_pg_pool_options(&valid).expect("valid interval");
	}
}

#[test]
fn pool_config_debug_does_not_expose_database_url_secret() {
	let config =
		test_pool_config("postgres://paranoid:super_secret_password@localhost/paranoid_test");

	let debug_output = format!("{config:?}");

	assert!(!debug_output.contains("super_secret_password"));
	assert!(!debug_output.contains("postgres://"));
}

#[test]
fn empty_identity_query_parameters_are_rejected() {
	for url in [
		"postgres:///db?user=user&password=super-secret&host=",
		"postgres://localhost/db?password=super-secret&user=",
		"postgres://user:super-secret@localhost/?dbname=",
		"postgres://user:super-secret@localhost/db?host=",
		"postgres://user:super-secret@localhost/db?user=",
		"postgres://user:super-secret@localhost/db?dbname=",
		"postgres://user:super-secret@localhost/db?hostaddr=",
	] {
		assert_rejected(&test_pool_config(url), url);
	}
}

#[test]
fn hostaddr_preserves_dns_host_for_verify_full_and_rejects_missing_dns_host() {
	let with_dns = "postgres://user:secret@db.example.test:5432/app?hostaddr=127.0.0.1";
	let mut verify_with_dns = test_pool_config(with_dns);
	verify_with_dns.tls = DatabaseTls::VerifyFullWithPublicRoots;
	let options = build_pooler_safe_pg_connect_options(&verify_with_dns)
		.expect("hostaddr with DNS host must succeed under VerifyFull");
	assert_eq!(options.get_host(), "db.example.test");
	assert!(
		format!("{options:?}").contains("127.0.0.1"),
		"expected hostaddr in connect options: {options:?}"
	);

	let without_dns = "postgres:///app?user=user&password=super-secret&hostaddr=127.0.0.1";
	let mut disabled_without_dns = test_pool_config(without_dns);
	disabled_without_dns.tls = DatabaseTls::Disabled;
	let options = build_pooler_safe_pg_connect_options(&disabled_without_dns)
		.expect("hostaddr without DNS host is allowed when TLS is Disabled");
	assert!(
		format!("{options:?}").contains("127.0.0.1"),
		"expected hostaddr in connect options: {options:?}"
	);

	let mut verify_without_dns = test_pool_config(without_dns);
	verify_without_dns.tls = DatabaseTls::VerifyFullWithPublicRoots;
	assert_rejected(&verify_without_dns, without_dns);

	let percent_encoded_host = "postgres://user:secret@local%68ost:5432/app";
	let options = build_pooler_safe_pg_connect_options(&test_pool_config(percent_encoded_host))
		.expect("percent-encoded non-socket host");
	assert_eq!(options.get_host(), "localhost");
}
