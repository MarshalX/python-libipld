use std::mem::MaybeUninit;

const MAX_LEN: usize = 512;

pub(crate) type Buffer = [MaybeUninit<u32>; MAX_LEN];

pub(crate) const EMPTY_BUFFER: Buffer = [const { MaybeUninit::uninit() }; MAX_LEN];

/// Decoded text, for when its length and range must be known before the final
/// string is allocated.
pub(crate) struct CodePoints<'a> {
    pub(crate) chars: &'a [u32],
    /// All of `chars` OR-ed together, which tells the range of the greatest one.
    pub(crate) bits_used: u32,
}

impl<'a> CodePoints<'a> {
    /// `None` if `utf8` is invalid or does not fit into `buffer`.
    #[inline(always)]
    pub(crate) fn decode(mut utf8: &[u8], buffer: &'a mut Buffer) -> Option<Self> {
        let mut len = 0;
        let mut bits_used = 0;
        while let Some(&first) = utf8.first() {
            if first.is_ascii() {
                if let Some((ascii, rest)) = split_ascii_word(utf8) {
                    let slots = buffer.get_mut(len..len + ascii.len())?;
                    for (slot, &byte) in slots.iter_mut().zip(ascii) {
                        slot.write(byte as u32);
                    }
                    len += ascii.len();
                    utf8 = rest;
                    continue;
                }
            }
            let (code_point, rest) = split_code_point(utf8)?;
            buffer.get_mut(len)?.write(code_point);
            len += 1;
            bits_used |= code_point;
            utf8 = rest;
        }
        // The loop initialized the first `len` slots.
        let chars = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast(), len) };
        Some(CodePoints { chars, bits_used })
    }
}

#[inline(always)]
fn split_ascii_word(utf8: &[u8]) -> Option<(&[u8; 8], &[u8])> {
    let (word, rest) = utf8.split_first_chunk::<8>()?;
    (u64::from_ne_bytes(*word) & 0x8080_8080_8080_8080 == 0).then_some((word, rest))
}

#[inline(always)]
fn split_code_point(utf8: &[u8]) -> Option<(u32, &[u8])> {
    // Continuation bytes are 0b10xxxxxx: flipping the top bit leaves their six
    // bits of payload, and more than that for any other byte.
    let payload = |byte: u8| (byte ^ 0x80) as u32;

    let (code_point, payloads, min, rest) = match *utf8 {
        [a @ ..=0x7f, ref rest @ ..] => return Some((a as u32, rest)),
        [a @ 0xc2..=0xdf, b, ref rest @ ..] => {
            let b = payload(b);
            ((a as u32 & 0x1f) << 6 | b, b, 0x80, rest)
        }
        [a @ 0xe0..=0xef, b, c, ref rest @ ..] => {
            let (b, c) = (payload(b), payload(c));
            ((a as u32 & 0x0f) << 12 | b << 6 | c, b | c, 0x800, rest)
        }
        [a @ 0xf0..=0xf4, b, c, d, ref rest @ ..] => {
            let (b, c, d) = (payload(b), payload(c), payload(d));
            let code_point = (a as u32 & 0x07) << 18 | b << 12 | c << 6 | d;
            (code_point, b | c | d, 0x1_0000, rest)
        }
        _ => return None,
    };
    let overlong = code_point < min;
    let valid = payloads <= 0x3f && !overlong && char::from_u32(code_point).is_some();
    valid.then_some((code_point, rest))
}
