use std::cmp::Ordering;

/// A map key that sorts in DAG-CBOR order: shorter keys first, keys of the same
/// length bytewise.
#[derive(Clone, Copy)]
pub(crate) struct SortKey<'a> {
    // The first 8 bytes settle nearly every comparison without reading the key.
    prefix: u64,
    bytes: &'a [u8],
}

impl<'a> SortKey<'a> {
    #[inline]
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        // Big-endian, so that integers order like the bytes they hold.
        let prefix = match bytes.first_chunk::<8>() {
            Some(first) => u64::from_be_bytes(*first),
            None => bytes.iter().fold(0, |acc, &b| acc << 8 | b as u64),
        };
        SortKey { prefix, bytes }
    }

    #[inline]
    pub(crate) fn bytes(&self) -> &'a [u8] {
        self.bytes
    }

    #[inline]
    pub(crate) fn cmp(&self, other: &Self) -> Ordering {
        (self.bytes.len(), self.prefix)
            .cmp(&(other.bytes.len(), other.prefix))
            .then_with(|| self.bytes.cmp(other.bytes))
    }

    /// For a single comparison, where the lengths alone are usually enough.
    #[inline]
    pub(crate) fn is_less(a: &[u8], b: &[u8]) -> bool {
        if a.len() != b.len() {
            return a.len() < b.len();
        }
        SortKey::new(a).cmp(&SortKey::new(b)).is_lt()
    }
}
