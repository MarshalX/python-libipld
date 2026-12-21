use pyo3::types::PyString;
use pyo3::{ffi, prelude::*};

/// Same result as `PyUnicode_DecodeUTF8`, which decodes into a growing buffer
/// even when the final size is known, as it is for ASCII.
#[cfg(CPython)]
#[inline]
pub(crate) fn from_bytes<'py>(py: Python<'py>, bytes: &[u8]) -> PyResult<Bound<'py, PyString>> {
    use crate::io::short::{copy_short, is_ascii};

    if !is_ascii(bytes) {
        return non_ascii_from_bytes(py, bytes);
    }
    unsafe {
        let string = new_uninit(py, bytes.len(), 0x7f)?;
        let data = string.as_ptr().cast::<ffi::PyASCIIObject>().add(1);
        copy_short(bytes.as_ptr(), data.cast(), bytes.len());
        Ok(string)
    }
}

#[cfg(not(CPython))]
#[inline]
pub(crate) fn from_bytes<'py>(py: Python<'py>, bytes: &[u8]) -> PyResult<Bound<'py, PyString>> {
    PyString::from_bytes(py, bytes)
}

#[cfg(CPython)]
#[inline(never)]
fn non_ascii_from_bytes<'py>(py: Python<'py>, bytes: &[u8]) -> PyResult<Bound<'py, PyString>> {
    use crate::io::utf8::{CodePoints, EMPTY_BUFFER};

    let mut buffer = EMPTY_BUFFER;
    let Some(CodePoints { chars, bits_used }) = CodePoints::decode(bytes, &mut buffer) else {
        // Too long, or invalid and in need of a `UnicodeDecodeError`.
        return PyString::from_bytes(py, bytes);
    };

    unsafe fn write<T>(data: *mut T, chars: &[u32], narrow: impl Fn(u32) -> T) {
        for (i, &c) in chars.iter().enumerate() {
            data.add(i).write(narrow(c));
        }
    }
    // CPython requires the narrowest storage that fits the widest character.
    let max_char = match bits_used {
        0..=0xff => 0xff,
        0x100..=0xffff => 0xffff,
        _ => 0x10_ffff,
    };
    unsafe {
        let string = new_uninit(py, chars.len(), max_char)?;
        let data = string.as_ptr().cast::<ffi::PyCompactUnicodeObject>().add(1);
        match max_char {
            0xff => write(data.cast::<u8>(), chars, |c| c as u8),
            0xffff => write(data.cast::<u16>(), chars, |c| c as u16),
            _ => write(data.cast::<u32>(), chars, |c| c),
        }
        Ok(string)
    }
}

/// # Safety
/// The caller must write all `len` characters before anything reads the string.
#[cfg(CPython)]
#[inline]
unsafe fn new_uninit(py: Python<'_>, len: usize, max_char: u32) -> PyResult<Bound<'_, PyString>> {
    let string = ffi::PyUnicode_New(len as ffi::Py_ssize_t, max_char);
    Bound::from_owned_ptr_or_err(py, string).map(|s| s.cast_into_unchecked())
}

/// # Safety
/// `string` must be a `str`, or an instance of a subclass, that outlives `'a`.
#[inline(always)]
pub(crate) unsafe fn utf8_bytes<'a>(
    py: Python<'_>,
    string: *mut ffi::PyObject,
) -> PyResult<&'a [u8]> {
    #[cfg(all(CPython, not(Py_GIL_DISABLED)))]
    if let Some(ascii) = ascii_bytes(string) {
        return Ok(ascii);
    }
    let mut len: ffi::Py_ssize_t = 0;
    let data = ffi::PyUnicode_AsUTF8AndSize(string, &mut len);
    if data.is_null() {
        return Err(PyErr::fetch(py));
    }
    Ok(std::slice::from_raw_parts(data.cast(), len as usize))
}

/// The contents of a `str` in CPython's compact ASCII form, read without a call.
///
/// # Safety
/// As for `utf8_bytes`.
#[cfg(all(CPython, not(Py_GIL_DISABLED)))]
#[inline(always)]
pub(crate) unsafe fn ascii_bytes<'a>(string: *mut ffi::PyObject) -> Option<&'a [u8]> {
    // pyo3 has no accessors for these bits on 3.14+. From the lowest one up:
    // interned:2, kind:3, compact:1, ascii:1.
    const COMPACT_ASCII: u32 = 0b11 << 5;

    let ascii = string.cast::<ffi::PyASCIIObject>();
    let bits_are_reversed = cfg!(target_endian = "big");
    if bits_are_reversed || (*ascii).state & COMPACT_ASCII != COMPACT_ASCII {
        return None;
    }
    Some(ascii_bytes_unchecked(string))
}

/// # Safety
/// As for `utf8_bytes`, and `ascii_bytes` must not return `None`.
#[cfg(all(CPython, not(Py_GIL_DISABLED)))]
#[inline(always)]
pub(crate) unsafe fn ascii_bytes_unchecked<'a>(string: *mut ffi::PyObject) -> &'a [u8] {
    let ascii = string.cast::<ffi::PyASCIIObject>();
    std::slice::from_raw_parts(ascii.add(1).cast(), (*ascii).length as usize)
}
