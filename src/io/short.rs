//! Copy and scan primitives for short runs, where calling `memcpy` or `memcmp`
//! costs more than the work itself.
//!
//! They all rely on one fact: the first and the last `N` bytes together cover
//! any run of `N..=2 * N` bytes, so two fixed-size operations replace a loop.

/// # Safety
/// As for `std::ptr::copy_nonoverlapping`.
#[inline(always)]
pub(crate) unsafe fn copy_short(src: *const u8, dst: *mut u8, len: usize) {
    #[inline(always)]
    unsafe fn copy_ends<const N: usize>(src: *const u8, dst: *mut u8, len: usize) {
        let first = src.cast::<[u8; N]>().read();
        let last = src.add(len - N).cast::<[u8; N]>().read();
        dst.cast::<[u8; N]>().write(first);
        dst.add(len - N).cast::<[u8; N]>().write(last);
    }

    // An `if` chain, because a `match` compiles to a slower branch order.
    if len > 32 {
        std::ptr::copy_nonoverlapping(src, dst, len);
    } else if len >= 16 {
        copy_ends::<16>(src, dst, len)
    } else if len >= 8 {
        copy_ends::<8>(src, dst, len)
    } else if len >= 4 {
        copy_ends::<4>(src, dst, len)
    } else if len >= 2 {
        copy_ends::<2>(src, dst, len)
    } else if len == 1 {
        *dst = *src;
    }
}

#[cfg(all(CPython, not(Py_GIL_DISABLED)))]
#[inline(always)]
pub(crate) fn eq_short(a: &[u8], b: &[u8]) -> bool {
    #[inline(always)]
    fn eq_ends<const N: usize>(a: &[u8], b: &[u8]) -> bool {
        a[..N] == b[..N] && a[a.len() - N..] == b[b.len() - N..]
    }

    a.len() == b.len()
        && match a.len() {
            0..=3 => a.iter().eq(b),
            4..=8 => eq_ends::<4>(a, b),
            9..=16 => eq_ends::<8>(a, b),
            17..=32 => eq_ends::<16>(a, b),
            _ => a == b,
        }
}

/// Faster than `<[u8]>::is_ascii`, which goes byte by byte on short input and
/// is not vectorized on every target.
#[cfg(CPython)]
#[inline]
pub(crate) fn is_ascii(bytes: &[u8]) -> bool {
    const HIGH_BITS: u64 = 0x8080_8080_8080_8080;
    let half_is_ascii = |half: &[u8; 4]| u32::from_ne_bytes(*half) & HIGH_BITS as u32 == 0;
    let word_is_ascii = |word: &[u8; 8]| u64::from_ne_bytes(*word) & HIGH_BITS == 0;
    // No early exit, so that this compiles to a few vector instructions.
    let block_is_ascii = |block: &[u8; 32]| block.iter().fold(0, |seen, b| seen | b) < 0x80;

    match bytes.len() {
        0..=3 => bytes.iter().all(u8::is_ascii),
        4..=7 => all_chunks(bytes, half_is_ascii),
        8..=31 => all_chunks(bytes, word_is_ascii),
        _ => all_chunks(bytes, block_is_ascii),
    }
}

/// Like `chunks_exact(N).all(..)`, but the last chunk overlaps the one before it
/// instead of leaving a remainder.
#[cfg(CPython)]
#[inline(always)]
fn all_chunks<const N: usize>(bytes: &[u8], test: impl Fn(&[u8; N]) -> bool) -> bool {
    bytes
        .chunks_exact(N)
        .all(|chunk| chunk.first_chunk().is_none_or(&test))
        && bytes.last_chunk().is_none_or(&test)
}
