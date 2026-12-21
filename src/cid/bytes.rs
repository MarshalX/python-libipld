use crate::cid::SHA256_CID_LEN;

// The most that keeps a Python `CID` object at 64 bytes.
const INLINE_CAPACITY: usize = 38;

/// Owned binary CID, stored inline unless its digest is unusually long.
// `repr(u8)` makes all-zero memory a valid, empty `Inline`: that is what
// `object.__new__` leaves behind on PyPy.
#[repr(u8)]
pub(crate) enum CidBytes {
    Inline { len: u8, buf: [u8; INLINE_CAPACITY] } = 0,
    Heap(Box<[u8]>) = 1,
}

impl CidBytes {
    #[inline(always)]
    pub(crate) fn new(bytes: &[u8]) -> Self {
        let mut buf = [0; INLINE_CAPACITY];
        // The usual length on its own, for a copy of constant size.
        if let Ok(bytes) = <&[u8; SHA256_CID_LEN]>::try_from(bytes) {
            buf[..SHA256_CID_LEN].copy_from_slice(bytes);
            let len = SHA256_CID_LEN as u8;
            return CidBytes::Inline { len, buf };
        }
        if bytes.len() > INLINE_CAPACITY {
            return CidBytes::Heap(bytes.into());
        }
        buf[..bytes.len()].copy_from_slice(bytes);
        let len = bytes.len() as u8;
        CidBytes::Inline { len, buf }
    }

    #[inline]
    pub(crate) fn as_slice(&self) -> &[u8] {
        match self {
            CidBytes::Inline { len, buf } => &buf[..*len as usize],
            CidBytes::Heap(bytes) => bytes,
        }
    }
}
