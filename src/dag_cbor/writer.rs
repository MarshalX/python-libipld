use cbor4ii::core::{major, marker};

use crate::cid::SHA256_CID_LEN;
use crate::dag_cbor::{CID_TAG, SHA256_LINK_HEAD};
use crate::io::{short::copy_short, OutputBuffer};

const MAX_HEADER_LEN: usize = 9;

// The greatest argument that fits into the first byte of a header.
const MAX_SHORT_ARGUMENT: usize = 23;

/// Write the shortest header for `argument`, as DAG-CBOR requires, and return
/// its length.
///
/// # Safety
/// `dst` must be writable for `MAX_HEADER_LEN` bytes.
#[inline(always)]
unsafe fn write_header(dst: *mut u8, major: u8, argument: u64) -> usize {
    #[inline(always)]
    unsafe fn write<const N: usize>(dst: *mut u8, first: u8, argument: [u8; N]) -> usize {
        dst.write(first);
        dst.add(1).cast::<[u8; N]>().write(argument);
        1 + N
    }

    let major = major << 5;
    match argument {
        0..=23 => write(dst, major | argument as u8, []),
        24..=0xff => write(dst, major | 24, (argument as u8).to_be_bytes()),
        0x100..=0xffff => write(dst, major | 25, (argument as u16).to_be_bytes()),
        0x1_0000..=0xffff_ffff => write(dst, major | 26, (argument as u32).to_be_bytes()),
        _ => write(dst, major | 27, argument.to_be_bytes()),
    }
}

pub(crate) struct CborWriter {
    pub(crate) out: OutputBuffer,
}

impl CborWriter {
    #[inline]
    fn header(&mut self, major: u8, argument: u64) {
        unsafe {
            self.out
                .append_with(MAX_HEADER_LEN, |end| write_header(end, major, argument));
        }
    }

    #[inline]
    fn string(&mut self, major: u8, data: &[u8]) {
        if data.len() > MAX_SHORT_ARGUMENT {
            return self.long_string(major, data);
        }
        unsafe {
            self.out.append_with(1 + data.len(), |end| {
                end.write(major << 5 | data.len() as u8);
                copy_short(data.as_ptr(), end.add(1), data.len());
                1 + data.len()
            });
        }
    }

    // Out of line to keep `string` small: it is inlined into the loops over map
    // entries and list items, which need the registers.
    #[inline(never)]
    fn long_string(&mut self, major: u8, data: &[u8]) {
        unsafe {
            self.out.append_with(MAX_HEADER_LEN + data.len(), |end| {
                let header_len = write_header(end, major, data.len() as u64);
                copy_short(data.as_ptr(), end.add(header_len), data.len());
                header_len + data.len()
            });
        }
    }

    #[inline]
    pub(crate) fn unsigned(&mut self, value: u64) {
        self.header(major::UNSIGNED, value);
    }

    /// The integer `-1 - n`.
    #[inline]
    pub(crate) fn negative(&mut self, n: u64) {
        self.header(major::NEGATIVE, n);
    }

    #[inline]
    pub(crate) fn bytes(&mut self, data: &[u8]) {
        self.string(major::BYTES, data);
    }

    /// `utf8` must be valid UTF-8.
    #[inline]
    pub(crate) fn text(&mut self, utf8: &[u8]) {
        self.string(major::STRING, utf8);
    }

    #[inline]
    pub(crate) fn array_header(&mut self, len: usize) {
        self.header(major::ARRAY, len as u64);
    }

    #[inline]
    pub(crate) fn map_header(&mut self, len: usize) {
        self.header(major::MAP, len as u64);
    }

    #[inline]
    pub(crate) fn link(&mut self, cid: &[u8]) {
        if let Ok(cid) = <&[u8; SHA256_CID_LEN]>::try_from(cid) {
            self.out.append_array(&SHA256_LINK_HEAD);
            self.out.append_array(cid);
            return;
        }
        self.header(major::TAG, CID_TAG);
        self.header(major::BYTES, 1 + cid.len() as u64);
        self.out.append_array(&[0x00]);
        self.out.append(cid);
    }

    #[inline]
    pub(crate) fn bool(&mut self, value: bool) {
        self.out
            .append_array(&[if value { marker::TRUE } else { marker::FALSE }]);
    }

    #[inline]
    pub(crate) fn null(&mut self) {
        self.out.append_array(&[marker::NULL]);
    }

    #[inline]
    pub(crate) fn float(&mut self, value: f64) {
        let mut item = [marker::F64; 9];
        item[1..].copy_from_slice(&value.to_be_bytes());
        self.out.append_array(&item);
    }
}
