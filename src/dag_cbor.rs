//! DAG-CBOR codec: decode (`de`) and encode (`ser`) of the IPLD data model
//! to and from native Python objects.

pub(crate) mod de;
pub(crate) mod ser;
mod sort_key;
mod writer;

pub use de::{decode_dag_cbor, decode_dag_cbor_multi};
pub use ser::encode_dag_cbor;

const CID_TAG: u64 = 42;

/// What comes before the CID in nearly every link: the tag and a 37-byte string
/// whose first byte is the 0x00 that DAG-CBOR puts in front of a binary CID.
const SHA256_LINK_HEAD: [u8; 5] = [0xd8, CID_TAG as u8, 0x58, 37, 0x00];
