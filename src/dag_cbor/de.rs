use anyhow::{anyhow, Result};
use cbor4ii::core::{
    dec::{self, Read},
    major, marker,
};
use pyo3::{ffi, prelude::*, types::*, BoundObject};

use crate::cid::{cid_error, is_canonical_cid, starts_with_sha256_cid, Cid, SHA256_CID_LEN};
use crate::dag_cbor::sort_key::SortKey;
use crate::dag_cbor::{CID_TAG, SHA256_LINK_HEAD};
use crate::error::{pending_or_value_error, recursion_error, value_error};
use crate::ffi::dict::{new_presized, set_item};
use crate::ffi::recursion::current_recursion_limit;
use crate::ffi::str_cache::{cached_key, cached_value};
use crate::io::{peek_one, SliceReader};

/// Consumes the header whose first byte, `byte`, was already peeked, and returns
/// its argument. DAG-CBOR forbids the indefinite-length and reserved ones.
#[inline]
fn decode_arg<'de, R: dec::Read<'de>>(r: &mut R, byte: u8) -> Result<u64>
where
    R::Error: Send + Sync,
{
    let low = byte & 0x1f;
    if low <= 0x17 {
        r.advance(1);
        return Ok(low as u64);
    }
    decode_long_arg(r, low)
}

#[inline(never)]
fn decode_long_arg<'de, R: dec::Read<'de>>(r: &mut R, low: u8) -> Result<u64>
where
    R::Error: Send + Sync,
{
    r.advance(1);
    Ok(match low {
        0x18 => u8::from_be_bytes(read_array(r)?) as u64,
        0x19 => u16::from_be_bytes(read_array(r)?) as u64,
        0x1a => u32::from_be_bytes(read_array(r)?) as u64,
        0x1b => u64::from_be_bytes(read_array(r)?),
        _ => return Err(anyhow!("Indefinite or reserved header argument")),
    })
}

#[inline]
fn read_array<'de, R: dec::Read<'de>, const N: usize>(r: &mut R) -> Result<[u8; N]>
where
    R::Error: Send + Sync,
{
    let Some(&bytes) = r.fill(N)?.as_ref().first_chunk::<N>() else {
        return Err(end_of_data());
    };
    r.advance(N);
    Ok(bytes)
}

#[cold]
#[inline(never)]
fn end_of_data() -> anyhow::Error {
    anyhow!("end of data")
}

#[inline]
fn decode_head<'de, R: dec::Read<'de>, const CANONICAL: bool>(r: &mut R, byte: u8) -> Result<u64>
where
    R::Error: Send + Sync,
{
    let value = decode_arg(r, byte)?;
    if CANONICAL {
        let min = match byte & 0x1f {
            0x18 => 24,
            0x19 => 1 << 8,
            0x1a => 1 << 16,
            0x1b => 1 << 32,
            _ => 0,
        };
        if value < min {
            return Err(anyhow!("Non-minimal header argument"));
        }
    }
    Ok(value)
}

// Definite-length bytes/string payload, zero-copy from the input.
#[inline]
fn decode_seg<'de, R: dec::Read<'de>, const CANONICAL: bool>(
    r: &mut R,
    byte: u8,
) -> Result<&'de [u8]>
where
    R::Error: Send + Sync,
{
    let len = usize::try_from(decode_head::<_, CANONICAL>(r, byte)?)?;
    match r.fill(len)? {
        dec::Reference::Long(s) if s.len() >= len => {
            let s = &s[..len];
            r.advance(len);
            Ok(s)
        }
        _ => Err(anyhow!("end of data")),
    }
}

/// The CID of the link at the reader's position, if it has the usual shape.
/// Checking that shape at once is much cheaper than field by field.
#[inline]
fn read_sha256_link<'de, R: dec::Read<'de>>(r: &mut R) -> Result<Option<&'de [u8]>>
where
    R::Error: Send + Sync,
{
    const LINK_LEN: usize = SHA256_LINK_HEAD.len() + SHA256_CID_LEN;
    let dec::Reference::Long(link) = r.fill(LINK_LEN)? else {
        return Ok(None);
    };
    let cid = link
        .strip_prefix(&SHA256_LINK_HEAD)
        .filter(|cid| starts_with_sha256_cid(cid));
    if cid.is_some() {
        r.advance(LINK_LEN);
    }
    Ok(cid)
}

#[inline]
fn decode_link<'de, R: dec::Read<'de>, const CANONICAL: bool>(
    py: Python,
    r: &mut R,
    byte: u8,
) -> Result<Py<PyAny>>
where
    R::Error: Send + Sync,
{
    if let Some(cid) = read_sha256_link(r)? {
        return Ok(Cid::from_valid(py, cid)?.into_any().unbind());
    }

    let value = decode_arg(r, byte)?;
    if value != CID_TAG {
        return Err(anyhow!("Non-42 tags are not supported"));
    }
    if CANONICAL && byte != 0xd8 {
        return Err(anyhow!("Non-minimal header argument"));
    }

    let content_byte = peek_one(r)?;
    if dec::if_major(content_byte) != major::BYTES {
        return Err(anyhow!("Invalid CID"));
    }
    let cid = decode_seg::<_, CANONICAL>(r, content_byte)?;

    // we expect CIDs to have a leading zero byte
    if cid.len() <= 1 || cid[0] != 0 {
        return Err(anyhow!("Invalid CID"));
    }

    let cid_without_prefix = &cid[1..];
    if !is_canonical_cid(cid_without_prefix) {
        return Err(anyhow!(cid_error(cid_without_prefix)));
    }

    Ok(Cid::from_valid(py, cid_without_prefix)?.into_any().unbind())
}

#[inline]
fn decode_f32<'de, R: dec::Read<'de>, const CANONICAL: bool>(
    py: Python,
    r: &mut R,
) -> Result<Py<PyAny>>
where
    R::Error: Send + Sync,
{
    r.advance(1);
    let value = f32::from_be_bytes(read_array(r)?);
    if !value.is_finite() {
        return Err(anyhow!("Number out of range for f32 (NaNs are forbidden)"));
    }
    if value == 0.0 && value.is_sign_negative() {
        return Err(anyhow!("Negative zero is forbidden for f32"));
    }
    if CANONICAL {
        return Err(anyhow!("Floats must be 64-bit"));
    }
    Ok(value.into_pyobject(py)?.into())
}

// Forced, because number-heavy payloads are measurably slower without it.
#[inline(always)]
fn decode_f64<'de, R: dec::Read<'de>>(py: Python, r: &mut R) -> Result<Py<PyAny>>
where
    R::Error: Send + Sync,
{
    r.advance(1);
    let value = f64::from_be_bytes(read_array(r)?);
    if !value.is_finite() {
        return Err(anyhow!("Number out of range for f64 (NaNs are forbidden)"));
    }
    if value == 0.0 && value.is_sign_negative() {
        return Err(anyhow!("Negative zero is forbidden for f64"));
    }
    Ok(value.into_pyobject(py)?.into())
}

// Forced, so that recursion costs one frame per level. Forcing helpers as well can
// make that frame overflow the stack in debug builds.
#[inline(always)]
fn decode_value<'de, R: dec::Read<'de>, const CANONICAL: bool>(
    py: Python,
    r: &mut R,
    byte: u8,
    depth: usize,
    max_depth: usize,
) -> Result<Py<PyAny>>
where
    R::Error: Send + Sync,
{
    Ok(match dec::if_major(byte) {
        major::UNSIGNED => decode_head::<_, CANONICAL>(r, byte)?
            .into_pyobject(py)?
            .into(),
        major::NEGATIVE => {
            let v = decode_head::<_, CANONICAL>(r, byte)?;
            // `-1 - v` fits an i64 for v < 2^63; the i128 fallback covers the
            // rest and costs a `_PyLong_FromByteArray`-style conversion.
            if v <= i64::MAX as u64 {
                (-1i64 - v as i64).into_pyobject(py)?.into()
            } else {
                (-1i128 - v as i128).into_pyobject(py)?.into()
            }
        }
        major::BYTES => PyBytes::new(py, decode_seg::<_, CANONICAL>(r, byte)?)
            .into_pyobject(py)?
            .into(),
        major::STRING => cached_value(py, decode_seg::<_, CANONICAL>(r, byte)?)?.into(),
        major::TAG => decode_link::<_, CANONICAL>(py, r, byte)?,
        major::SIMPLE => match byte {
            // FIXME(MarshalX): should be more clear for bool?
            marker::FALSE => {
                r.advance(1);
                false.into_pyobject(py)?.into_any().unbind()
            }
            marker::TRUE => {
                r.advance(1);
                true.into_pyobject(py)?.into_any().unbind()
            }
            marker::NULL => {
                r.advance(1);
                py.None()
            }
            marker::F32 => decode_f32::<_, CANONICAL>(py, r)?,
            marker::F64 => decode_f64(py, r)?,
            _ => return Err(anyhow!("Unsupported major type".to_string())),
        },
        _ => return decode_container::<_, CANONICAL>(py, r, byte, depth, max_depth),
    })
}

#[inline(never)]
fn decode_container<'de, R: dec::Read<'de>, const CANONICAL: bool>(
    py: Python,
    r: &mut R,
    byte: u8,
    depth: usize,
    max_depth: usize,
) -> Result<Py<PyAny>>
where
    R::Error: Send + Sync,
{
    if depth > max_depth {
        return Err(recursion_error(
            py,
            "RecursionError: maximum recursion depth exceeded in DAG-CBOR decoding",
        ));
    }

    Ok(match dec::if_major(byte) {
        major::ARRAY => {
            let len = usize::try_from(decode_head::<_, CANONICAL>(r, byte)?)?;
            // Every element costs at least one byte; reject a claimed length
            // beyond the remaining input before allocating for it.
            if r.fill(len)?.as_ref().len() < len {
                return Err(anyhow!("Array length exceeds remaining data"));
            }
            let len: ffi::Py_ssize_t = len.try_into()?;

            unsafe {
                let ptr = ffi::PyList_New(len);
                if ptr.is_null() {
                    return Err(anyhow!(PyErr::fetch(py)));
                }
                // Owned before filling so an error mid-fill releases the list;
                // list dealloc tolerates the remaining NULL slots.
                let list: Bound<'_, PyList> = Bound::from_owned_ptr(py, ptr).cast_into_unchecked();

                for i in 0..len {
                    let item_byte = peek_one(r)?;
                    ffi::PyList_SET_ITEM(
                        ptr,
                        i,
                        decode_value::<_, CANONICAL>(py, r, item_byte, depth + 1, max_depth)?
                            .into_ptr(),
                    );
                }

                list.into_pyobject(py)?.into()
            }
        }
        major::MAP => {
            let len = usize::try_from(decode_head::<_, CANONICAL>(r, byte)?)?;
            // Every entry costs at least two bytes (key + value); reject a
            // claimed length beyond the remaining input before presizing.
            let need = len.saturating_mul(2);
            if r.fill(need)?.as_ref().len() < need {
                return Err(anyhow!("Map length exceeds remaining data"));
            }
            // Length is known up front; presize to avoid rehashes as we fill.
            let dict = unsafe {
                let ptr = new_presized(len);
                if ptr.is_null() {
                    return Err(anyhow!(PyErr::fetch(py)));
                }
                Bound::from_owned_ptr(py, ptr).cast_into_unchecked::<PyDict>()
            };

            let mut prev_key: Option<&[u8]> = None;
            for _ in 0..len {
                let key_byte = peek_one(r)?;
                if dec::if_major(key_byte) != major::STRING {
                    return Err(anyhow!("Map keys must be strings"));
                }
                let key = decode_seg::<_, CANONICAL>(r, key_byte)?;
                if prev_key.is_some_and(|prev_key| !SortKey::is_less(prev_key, key)) {
                    return Err(anyhow!("Map keys must be sorted and unique"));
                }
                prev_key = Some(key);

                let key_py = cached_key(py, key)?;

                let value_byte = peek_one(r)?;
                let value_py =
                    decode_value::<_, CANONICAL>(py, r, value_byte, depth + 1, max_depth)?;

                unsafe { set_item(py, &dict, key_py.as_any().as_borrowed(), value_py)? };
            }

            dict.into_pyobject(py)?.into()
        }
        _ => return Err(anyhow!("Invalid major type".to_string())),
    })
}

pub(crate) fn to_pyobject<'de, R: dec::Read<'de>, const CANONICAL: bool>(
    py: Python,
    r: &mut R,
    max_depth: usize,
) -> Result<Py<PyAny>>
where
    R::Error: Send + Sync,
{
    let byte = peek_one(r)?;
    decode_value::<_, CANONICAL>(py, r, byte, 0, max_depth)
}

fn decode_error(py: Python, e: anyhow::Error) -> PyErr {
    pending_or_value_error(py, "Failed to decode DAG-CBOR", e)
}

fn decode_multi<'py, const CANONICAL: bool>(
    py: Python<'py>,
    data: &[u8],
) -> PyResult<Bound<'py, PyList>> {
    let mut reader = SliceReader::new(data);
    let decoded_parts = PyList::empty(py);
    let max_depth = current_recursion_limit();

    while !reader.fill(1)?.as_ref().is_empty() {
        match to_pyobject::<_, CANONICAL>(py, &mut reader, max_depth) {
            Ok(py_object) => decoded_parts.append(py_object)?,
            Err(e) => return Err(decode_error(py, e)),
        }
    }

    Ok(decoded_parts)
}

fn decode_one<const CANONICAL: bool>(py: Python, data: &[u8]) -> PyResult<Py<PyAny>> {
    let mut reader = SliceReader::new(data);
    let max_depth = current_recursion_limit();
    match to_pyobject::<_, CANONICAL>(py, &mut reader, max_depth) {
        Ok(py_object) => {
            // check for any remaining data in the reader
            if reader.fill(1)?.as_ref().is_empty() {
                Ok(py_object)
            } else {
                Err(value_error(
                    "Failed to decode DAG-CBOR",
                    "Invalid DAG-CBOR: contains multiple objects (CBOR sequence)".to_string(),
                ))
            }
        }
        Err(e) => Err(decode_error(py, e)),
    }
}

#[inline(never)]
fn decode_multi_canonical<'py>(py: Python<'py>, data: &[u8]) -> PyResult<Bound<'py, PyList>> {
    decode_multi::<true>(py, data)
}

#[inline(never)]
fn decode_one_canonical(py: Python, data: &[u8]) -> PyResult<Py<PyAny>> {
    decode_one::<true>(py, data)
}

#[pyfunction]
#[pyo3(signature = (data, *, canonical=false))]
pub fn decode_dag_cbor_multi<'py>(
    py: Python<'py>,
    data: &[u8],
    canonical: bool,
) -> PyResult<Bound<'py, PyList>> {
    if canonical {
        return decode_multi_canonical(py, data);
    }
    decode_multi::<false>(py, data)
}

#[pyfunction]
#[pyo3(signature = (data, *, canonical=false))]
pub fn decode_dag_cbor(py: Python, data: &[u8], canonical: bool) -> PyResult<Py<PyAny>> {
    if canonical {
        return decode_one_canonical(py, data);
    }
    decode_one::<false>(py, data)
}
