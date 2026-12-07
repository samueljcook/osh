pub mod relocating_point;
pub mod source_point;
pub mod source_timestamp;

/// Direct v10 source and post-retirement relocation adapters sharing one validated relation pair.
#[derive(Clone)]
pub(crate) struct PgV10PointSourceStorage {
	source: source_point::PgSourcePointStorage,
	relocation: relocating_point::PgRelocatingPointStorage,
}

impl PgV10PointSourceStorage {
	pub(crate) fn new(relocation: relocating_point::PgRelocatingPointStorage) -> Self {
		Self {
			source: relocation.source_point_storage(),
			relocation,
		}
	}

	pub(crate) fn source(&self) -> &source_point::PgSourcePointStorage {
		&self.source
	}

	pub(crate) fn relocation(&self) -> &relocating_point::PgRelocatingPointStorage {
		&self.relocation
	}
}
