//! Bounds for the compiled TOP key catalogue. Arbitrary Root writes are outside this model.

pub(crate) const TYPED_STORAGE_OWNERS: usize = 246;

// Three Blake2_128Concat components of HeldNonFungibleAssetTraps. The integrity test checks
// the metadata recursion and constructs a key from the widest tagged SCALE variants.
pub(crate) const MAX_TYPED_KEY: usize = 32 + 3 * 16 + 603 + 604 + 33;

// A V1 branch may retain an unrelated partial after a miss or collapse. A four-bit size
// prefix carries 14 nibbles before extension bytes, then at most 255 per extension.
const PARTIAL_HEADER: usize = 1 + (2 * MAX_TYPED_KEY - 14).div_ceil(255);
// Header, bitmap, child references, partial, value slot and Recorder Vec length.
pub(crate) const FOREIGN_NODE: usize = PARTIAL_HEADER + 2 + 16 * 33 + MAX_TYPED_KEY + 33 + 2;
