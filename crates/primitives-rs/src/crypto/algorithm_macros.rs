// Shared implementations keep the algorithm modules' byte and secret contracts consistent.
macro_rules! fixed_bytes_traits {
	($name:ident, $size:ident) => {
		impl TryFrom<&[u8]> for $name {
			type Error = std::array::TryFromSliceError;
			fn try_from(bytes: &[u8]) -> Result<Self, Self::Error> {
				Ok(Self::from_array(bytes.try_into()?))
			}
		}
		impl serde::Serialize for $name {
			fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
				use serde::ser::SerializeTuple;
				let mut tuple = serializer.serialize_tuple($size)?;
				for byte in self.as_bytes() {
					tuple.serialize_element(byte)?;
				}
				tuple.end()
			}
		}
		impl<'de> serde::Deserialize<'de> for $name {
			fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
				struct Visitor;
				impl<'de> serde::de::Visitor<'de> for Visitor {
					type Value = $name;
					fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
						write!(f, "exactly {} bytes", $size)
					}
					fn visit_seq<A: serde::de::SeqAccess<'de>>(
						self,
						mut sequence: A,
					) -> Result<Self::Value, A::Error> {
						let mut bytes = [0_u8; $size];
						for (index, byte) in bytes.iter_mut().enumerate() {
							*byte = sequence
								.next_element()?
								.ok_or_else(|| serde::de::Error::invalid_length(index, &self))?;
						}
						if sequence.next_element::<serde::de::IgnoredAny>()?.is_some() {
							return Err(serde::de::Error::invalid_length($size + 1, &self));
						}
						Ok($name::from_array(bytes))
					}
				}
				deserializer.deserialize_tuple($size, Visitor)
			}
		}
	};
}

macro_rules! hash_algorithm {
	($backend:ty, $size:literal) => {
		/// The digest size in bytes.
		pub const DIGEST_LEN: usize = $size;
		/// A complete digest from this algorithm.
		#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
		pub struct Digest([u8; DIGEST_LEN]);
		fixed_bytes_traits!(Digest, DIGEST_LEN);
		impl Digest {
			/// Constructs a digest from its complete byte representation.
			pub fn from_array(bytes: [u8; DIGEST_LEN]) -> Self {
				Self(bytes)
			}
			/// Returns the complete digest bytes.
			pub fn as_bytes(&self) -> &[u8; DIGEST_LEN] {
				&self.0
			}
		}
		impl AsRef<[u8]> for Digest {
			fn as_ref(&self) -> &[u8] {
				self.as_bytes()
			}
		}
		/// An incremental hash of a byte stream.
		#[derive(Clone)]
		pub struct Hasher($backend);
		impl Hasher {
			/// Starts an empty byte stream.
			pub fn new() -> Self {
				Self(<$backend as ::sha2::Digest>::new())
			}
			/// Appends bytes without inserting separators or lengths.
			pub fn update(&mut self, bytes: &[u8]) {
				::sha2::Digest::update(&mut self.0, bytes);
			}
			/// Consumes the stream and returns its complete digest.
			pub fn finalize(self) -> Digest {
				Digest(::sha2::Digest::finalize(self.0).into())
			}
			/// Consumes the stream and writes its complete digest directly into caller-owned storage.
			pub fn finalize_into(self, out: &mut [u8; DIGEST_LEN]) {
				::sha2::digest::FixedOutput::finalize_into(self.0, out.into());
			}
		}
		impl Default for Hasher {
			fn default() -> Self {
				Self::new()
			}
		}
		impl std::fmt::Debug for Hasher {
			fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
				f.write_str("Hasher([redacted])")
			}
		}
		/// Hashes the bytes without framing.
		pub fn hash(bytes: &[u8]) -> Digest {
			hash_parts(&[bytes])
		}
		/// Hashes concatenated slices without inserting separators or lengths.
		pub fn hash_parts(parts: &[&[u8]]) -> Digest {
			let mut hasher = Hasher::new();
			for part in parts {
				hasher.update(part);
			}
			hasher.finalize()
		}
	};
}
