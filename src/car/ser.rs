//! CAR v1 encoding.

use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::*;

use crate::car::verify_block;
use crate::cid::{parse_cid_prefix, Cid};
use crate::dag_cbor::ser::ValueEncoder;
use crate::error::{pending_or_value_error, value_error};
use crate::io::leb128::write_u64;

#[pyfunction]
#[pyo3(signature = (roots, blocks, *, verify = false))]
pub fn encode_car<'py>(
    py: Python<'py>,
    roots: &Bound<'py, PyAny>,
    blocks: &Bound<'py, PyDict>,
    verify: bool,
) -> PyResult<Bound<'py, PyBytes>> {
    let header_roots = PyList::empty(py);
    for root in roots.try_iter()? {
        let root = root?;
        if !root.is_instance_of::<Cid>() {
            return Err(PyTypeError::new_err("CAR roots must be CID"));
        }
        header_roots.append(root)?;
    }
    if header_roots.is_empty() {
        return Err(value_error(
            "Failed to encode CAR header",
            "Roots is empty. Must be at least one".to_string(),
        ));
    }
    let header = PyDict::new(py);
    header.set_item("roots", header_roots)?;
    header.set_item("version", 1)?;

    let mut enc = ValueEncoder::new(py);
    let mut out = Vec::new();
    let header = enc
        .encode(py, header.as_any())
        .map_err(|e| pending_or_value_error(py, "Failed to encode CAR header", e))?;
    write_u64(&mut out, header.len() as u64);
    out.extend_from_slice(header);

    for (key, value) in blocks.iter() {
        let Ok(cid) = key.cast::<Cid>() else {
            return Err(PyTypeError::new_err("CAR block keys must be CID"));
        };
        let cid = cid.get().as_bytes();
        if parse_cid_prefix(cid).map(|(_, codec)| codec) != Some(0x71) {
            return Err(value_error(
                "Failed to encode CAR block",
                "Unsupported codec. For now we support only DAG-CBOR (0x71)".to_string(),
            ));
        }

        let block = enc
            .encode(py, &value)
            .map_err(|e| pending_or_value_error(py, "Failed to encode CAR block", e))?;
        if verify {
            verify_block(cid, block)?;
        }

        write_u64(&mut out, (cid.len() + block.len()) as u64);
        out.extend_from_slice(cid);
        out.extend_from_slice(block);
    }

    Ok(PyBytes::new(py, &out))
}
