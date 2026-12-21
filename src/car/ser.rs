//! CAR v1 encoding.

use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::*;

use crate::car::verify_block;
use crate::cid::{parse_cid_prefix, Cid};
use crate::dag_cbor::ser::ValueEncoder;
use crate::error::{pending_or_value_error, value_error};
use crate::io::{leb128, OutputBuffer};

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
    let section = Section::begin(enc.output());
    enc.encode(py, header.as_any())
        .map_err(|e| pending_or_value_error(py, "Failed to encode CAR header", e))?;
    section.end(enc.output());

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

        let section = Section::begin(enc.output());
        enc.output().append(cid);
        let block = enc
            .encode(py, &value)
            .map_err(|e| pending_or_value_error(py, "Failed to encode CAR block", e))?;
        if verify {
            verify_block(cid, block)?;
        }

        section.end(enc.output());
    }

    enc.finish(py)
}

/// A length-prefixed part of a CAR, encoded in place: its length is only known
/// at the end, so room for the prefix is left in front.
struct Section {
    body_start: usize,
}

impl Section {
    // Fits 128 to 16383 bytes, so the body rarely has to move.
    const EXPECTED_PREFIX_LEN: usize = 2;

    fn begin(out: &mut OutputBuffer) -> Self {
        out.append_array(&[0; Self::EXPECTED_PREFIX_LEN]);
        Section {
            body_start: out.len(),
        }
    }

    fn end(self, out: &mut OutputBuffer) {
        let body = self.body_start..out.len();
        let start = body.start - Self::EXPECTED_PREFIX_LEN;
        let (prefix, prefix_len) = leb128::encode_u64(body.len() as u64);

        if prefix_len == Self::EXPECTED_PREFIX_LEN {
            out.as_mut_slice()[start..body.start]
                .copy_from_slice(&prefix[..Self::EXPECTED_PREFIX_LEN]);
            return;
        }
        let moved = start + prefix_len..start + prefix_len + body.len();
        // Room for the longest move; what it leaves over is cut off again.
        out.append_array(&prefix);
        out.as_mut_slice().copy_within(body, moved.start);
        out.as_mut_slice()[start..moved.start].copy_from_slice(&prefix[..prefix_len]);
        out.truncate(moved.end);
    }
}
