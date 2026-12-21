//! IO primitives shared by the codecs: an in-memory reader, the
//! output buffer, and the LEB128 varints of the CAR container format.

pub(crate) mod buffer;
pub(crate) mod leb128;
pub(crate) mod reader;
pub(crate) mod short;
#[cfg(CPython)]
pub(crate) mod utf8;

pub(crate) use buffer::OutputBuffer;
pub(crate) use reader::{peek_one, SliceReader};
