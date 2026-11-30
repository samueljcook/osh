use super::*;

#[test]
fn queue_task_name_validation_matches_ascii_protocol_language() {
	for byte in 0_u8..=127 {
		let first_candidate = char::from(byte).to_string();
		let first_should_be_valid = byte == b'_' || byte.is_ascii_alphanumeric();
		assert_eq!(
			TaskName::new(first_candidate).is_ok(),
			first_should_be_valid,
			"first byte 0x{byte:02x} should have validity {first_should_be_valid}"
		);

		let trailing_candidate = format!("a{}", char::from(byte));
		let trailing_should_be_valid = first_should_be_valid || byte == b'.' || byte == b'-';
		assert_eq!(
			TaskName::new(trailing_candidate).is_ok(),
			trailing_should_be_valid,
			"trailing byte 0x{byte:02x} should have validity {trailing_should_be_valid}"
		);
	}

	assert!(matches!(
		TaskName::new("éclair"),
		Err(TaskNameError::InvalidByte)
	));
	assert!(matches!(
		TaskName::new("task/name"),
		Err(TaskNameError::InvalidByte)
	));
}

#[test]
fn queue_job_run_at_or_after_converts_only_unambiguous_times() {
	assert_eq!(
		JobRunAtOrAfter::from_unix_micros(0)
			.expect("Unix epoch")
			.as_unix_micros(),
		0
	);
	assert_eq!(
		JobRunAtOrAfter::from_unix_micros(MAX_RUN_AT_OR_AFTER_UNIX_MICROS)
			.expect("maximum schedule time")
			.as_unix_micros(),
		MAX_RUN_AT_OR_AFTER_UNIX_MICROS
	);
	assert!(matches!(
		JobRunAtOrAfter::from_unix_micros(-1),
		Err(RunAtOrAfterMicrosError::Negative { actual }) if actual == -1
	));
	assert!(matches!(
		JobRunAtOrAfter::from_unix_micros(
			MAX_RUN_AT_OR_AFTER_UNIX_MICROS + 1
		),
		Err(RunAtOrAfterMicrosError::TooLarge { actual, max })
			if actual == MAX_RUN_AT_OR_AFTER_UNIX_MICROS + 1
				&& max == MAX_RUN_AT_OR_AFTER_UNIX_MICROS
	));
	assert_eq!(
		JobRunAtOrAfter::from_system_time(std::time::UNIX_EPOCH + Duration::from_micros(7))
			.expect("system time schedule")
			.as_unix_micros(),
		7
	);
	assert!(matches!(
		JobRunAtOrAfter::from_system_time(std::time::UNIX_EPOCH - Duration::from_micros(1)),
		Err(RunAtOrAfterSystemTimeError::BeforeUnixEpoch)
	));
	assert!(matches!(
		JobRunAtOrAfter::from_system_time(
			std::time::UNIX_EPOCH
				+ Duration::from_micros(
					(MAX_RUN_AT_OR_AFTER_UNIX_MICROS + 1) as u64
				)
		),
		Err(RunAtOrAfterSystemTimeError::TooLarge { actual, max })
			if actual == (MAX_RUN_AT_OR_AFTER_UNIX_MICROS + 1) as u128
				&& max == MAX_RUN_AT_OR_AFTER_UNIX_MICROS
	));
}
