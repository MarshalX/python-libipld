//! CAR (Content Addressable aRchive) v1 container: decode (`de`) and encode
//! (`ser`) of DAG-CBOR blocks.

pub(crate) mod de;
pub(crate) mod ser;

pub use de::decode_car;
pub use ser::encode_car;

use pyo3::PyErr;
use sha2::{Digest, Sha256};

use crate::cid::multihash_of;
use crate::error::value_error;

const SHA2_256: u64 = 0x12;

/// Check that `block` hashes to the multihash of `cid`, a valid binary CID.
pub(crate) fn verify_block(cid: &[u8], block: &[u8]) -> Result<(), PyErr> {
    let detail = match multihash_of(cid) {
        Some((SHA2_256, digest)) if digest == Sha256::digest(block).as_slice() => return Ok(()),
        Some((SHA2_256, _)) => "does not match its CID",
        _ => "has an unsupported multihash. For now we verify only sha2-256 (0x12)",
    };
    let cid = ::cid::Cid::try_from(cid).map_or_else(|_| "?".to_string(), |cid| cid.to_string());
    Err(value_error(
        "Failed to verify CAR block",
        format!("Block {cid} {detail}"),
    ))
}
