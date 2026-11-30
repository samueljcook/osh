use crate::bytes::write_length_prefixed;

pub(crate) fn update_fields(update_fn: &mut impl FnMut(&[u8]), domain: &[u8], fields: &[&[u8]]) {
	write_length_prefixed(domain, &mut *update_fn);
	let field_count = u64::try_from(fields.len()).expect("field count fits in u64");
	update_fn(&field_count.to_be_bytes());
	for field in fields {
		write_length_prefixed(field, &mut *update_fn);
	}
}
