use super::*;

#[test]
fn positional_placeholder_parser_handles_arbitrary_sql_text_boundaries() {
	let cases = [
		("", Vec::<usize>::new()),
		("no placeholders", Vec::new()),
		("$ without digits and $x still ignored", Vec::new()),
		("SELECT $1, $2, $10", vec![1, 2, 10]),
		("SELECT $$quoted$$, $3::bytea, '$4 literal'", vec![3, 4]),
		("SELECT $001, $1, $000", vec![1, 1, 0]),
		(
			"SELECT $9abc, ($10)::text, $11_ignored_suffix",
			vec![9, 10, 11],
		),
	];

	for (query, expected) in cases {
		assert_eq!(
			positional_placeholder_numbers(query),
			expected,
			"placeholder parser should extract the numeric token after '$' in {query:?}"
		);
	}

	let synthetic = (1..=64)
		.map(|placeholder| format!(" ${placeholder}::text "))
		.collect::<String>();
	assert_eq!(
		positional_placeholder_numbers(&synthetic),
		(1..=64).collect::<Vec<_>>()
	);
}
