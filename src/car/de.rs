//! CAR v1 decoding.

use cbor4ii::core::dec::Read;
use pyo3::prelude::*;
use pyo3::types::*;

use crate::car::verify_block;
use crate::cid::{cid_error, is_canonical_cid, parse_cid_prefix, Cid};
use crate::dag_cbor::de::to_pyobject;
use crate::error::value_error;
use crate::ffi::recursion::current_recursion_limit;
use crate::io::leb128::read_u64;
use crate::io::SliceReader;

#[pyfunction]
#[pyo3(signature = (data, *, verify = false))]
pub fn decode_car<'py>(
    py: Python<'py>,
    data: &[u8],
    verify: bool,
) -> PyResult<(Py<PyAny>, Bound<'py, PyDict>)> {
    let buf = &mut SliceReader::new(data);
    let max_depth = current_recursion_limit();

    let header_raw =
        read_section(buf).map_err(|e| value_error("Failed to read CAR header", e.to_string()))?;
    let header_buf = &mut SliceReader::new(header_raw);
    let Ok(header_obj) = to_pyobject::<_, false>(py, header_buf, max_depth) else {
        return Err(value_error(
            "Failed to read CAR header",
            "Invalid DAG-CBOR".to_string(),
        ));
    };
    if !header_buf.buf.is_empty() {
        return Err(value_error(
            "Failed to read CAR header",
            "Trailing bytes after the header".to_string(),
        ));
    }

    let Ok(header) = header_obj.cast_bound::<PyDict>(py) else {
        return Err(value_error(
            "Failed to read CAR header",
            "Header must be a map".to_string(),
        ));
    };

    let Some(version) = header.get_item("version")? else {
        return Err(value_error(
            "Failed to read CAR header",
            "Version is None".to_string(),
        ));
    };
    // A non-int or out-of-range version is as unsupported as a wrong one.
    if version.extract::<u64>().ok() != Some(1) {
        return Err(value_error(
            "Failed to read CAR header",
            "Unsupported version. Version must be 1".to_string(),
        ));
    }

    let Some(roots) = header.get_item("roots")? else {
        return Err(value_error(
            "Failed to read CAR header",
            "Roots is None".to_string(),
        ));
    };
    let Ok(roots) = roots.cast::<PyList>() else {
        return Err(value_error(
            "Failed to read CAR header",
            "Roots must be a list".to_string(),
        ));
    };
    if roots.is_empty() {
        return Err(value_error(
            "Failed to read CAR header",
            "Roots is empty. Must be at least one".to_string(),
        ));
    }

    // FIXME (MarshalX): we are not verifying if the roots are valid CIDs

    let parsed_blocks = PyDict::new(py);

    while !buf.buf.is_empty() {
        let section = read_section(buf)
            .map_err(|e| value_error("Failed to read CAR block", e.to_string()))?;

        let Some((consumed, codec)) = parse_cid_prefix(section) else {
            return Err(value_error(
                "Failed to read CID of block",
                "Invalid CID".to_string(),
            ));
        };
        let (cid_raw, block_raw) = section.split_at(consumed);
        if !is_canonical_cid(cid_raw) {
            return Err(value_error(
                "Failed to read CID of block",
                cid_error(cid_raw).to_string(),
            ));
        }

        if codec != 0x71 {
            return Err(value_error(
                "Failed to read CAR block",
                "Unsupported codec. For now we support only DAG-CBOR (0x71)".to_string(),
            ));
        }

        if verify {
            verify_block(cid_raw, block_raw)?;
        }

        let block_buf = &mut SliceReader::new(block_raw);
        let block = match to_pyobject::<_, false>(py, block_buf, max_depth) {
            Ok(block) => block,
            Err(e) => return Err(value_error("Failed to read CAR block", e.to_string())),
        };
        if !block_buf.buf.is_empty() {
            return Err(value_error(
                "Failed to read CAR block",
                "Trailing bytes after the block".to_string(),
            ));
        }

        parsed_blocks.set_item(Cid::from_valid(py, cid_raw)?, block)?;
    }

    Ok((header_obj, parsed_blocks))
}

/// Read a section of a CAR: a varint length and that many bytes.
fn read_section<'a>(buf: &mut SliceReader<'a>) -> Result<&'a [u8], &'static str> {
    let len = read_u64(buf).map_err(|_| "Invalid uvarint")?;
    let section = usize::try_from(len)
        .ok()
        .and_then(|len| buf.buf.get(..len))
        .ok_or("Length exceeds the data")?;
    buf.advance(section.len());
    Ok(section)
}
