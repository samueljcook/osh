use super::{JsonError, SerializeOptions, serialize_to_writer};
use serde::Serialize;
use std::io::{self, Write};
#[cfg(feature = "json-secret")]
use zeroize::Zeroize;

#[derive(Clone, Copy)]
pub(super) enum BufferZeroization {
	Disabled,
	#[cfg(feature = "json-secret")]
	Enabled,
}

impl BufferZeroization {
	fn clear(self, bytes: &mut Vec<u8>) {
		match (self, bytes) {
			(Self::Disabled, _) => {}
			#[cfg(feature = "json-secret")]
			(Self::Enabled, bytes) => bytes.zeroize(),
		}
	}
}

pub(super) fn serialize<T: Serialize + ?Sized>(
	value: &T,
	options: SerializeOptions<'_>,
	zeroization: BufferZeroization,
) -> Result<Vec<u8>, JsonError> {
	let mut buffer = OutputBuffer {
		state: BufferState::Writing(Vec::new()),
		max_size: options.limits.max_size,
		zeroization,
	};
	let result = serialize_to_writer(&mut buffer, value, options);
	match std::mem::replace(&mut buffer.state, BufferState::AllocationFailed) {
		BufferState::AllocationFailed => Err(JsonError::AllocationFailed),
		BufferState::Writing(mut bytes) => match result {
			Ok(()) => Ok(bytes),
			Err(error) => {
				buffer.zeroization.clear(&mut bytes);
				Err(error)
			}
		},
	}
}

enum BufferState {
	Writing(Vec<u8>),
	AllocationFailed,
}

struct OutputBuffer {
	state: BufferState,
	max_size: usize,
	zeroization: BufferZeroization,
}
impl OutputBuffer {
	fn reserve(
		bytes: &mut Vec<u8>,
		required: usize,
		max_size: usize,
		zeroization: BufferZeroization,
	) -> Result<(), std::collections::TryReserveError> {
		if required <= bytes.capacity() {
			return Ok(());
		}
		let capacity = required
			.max(bytes.capacity().saturating_mul(2))
			.max(256)
			.min(max_size);
		match zeroization {
			BufferZeroization::Disabled => bytes.try_reserve_exact(capacity - bytes.len()),
			#[cfg(feature = "json-secret")]
			BufferZeroization::Enabled => {
				let mut replacement = Vec::new();
				replacement.try_reserve_exact(capacity)?;
				replacement.extend_from_slice(bytes);
				bytes.zeroize();
				*bytes = replacement;
				Ok(())
			}
		}
	}
}
impl Write for OutputBuffer {
	fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
		let BufferState::Writing(buffer) = &mut self.state else {
			return Err(io::Error::other("JSON buffer allocation failed"));
		};
		let required = buffer
			.len()
			.checked_add(bytes.len())
			.filter(|size| *size <= self.max_size)
			.ok_or_else(|| io::Error::other("JSON buffer exceeds its size limit"))?;
		if Self::reserve(buffer, required, self.max_size, self.zeroization).is_err() {
			self.zeroization.clear(buffer);
			self.state = BufferState::AllocationFailed;
			return Err(io::Error::other("JSON buffer allocation failed"));
		}
		buffer.extend_from_slice(bytes);
		Ok(bytes.len())
	}
	fn flush(&mut self) -> io::Result<()> {
		Ok(())
	}
}
impl Drop for OutputBuffer {
	fn drop(&mut self) {
		if let BufferState::Writing(bytes) = &mut self.state {
			self.zeroization.clear(bytes);
		}
	}
}
