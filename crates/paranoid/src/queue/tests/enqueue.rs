use super::*;

#[test]
fn queue_job_id_from_bytes_accepts_only_exact_sortable_id_byte_length() {
	for len in 0..=(primitives_rs::id::time_sortable::SORTABLE_ID_LEN * 2) {
		let bytes = (0..len).map(|index| index as u8).collect::<Vec<_>>();
		let parsed = JobId::from_bytes(&bytes);
		if len == primitives_rs::id::time_sortable::SORTABLE_ID_LEN {
			assert_eq!(
				parsed
					.expect("exact id byte length should parse")
					.as_bytes(),
				bytes.as_slice()
			);
		} else {
			assert!(
				matches!(parsed, Err(primitives_rs::id::time_sortable::SortableIdParseError::InvalidByteLength { actual }) if actual == len),
				"byte length {len} should be rejected"
			);
		}
	}
}
