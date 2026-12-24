//! Counting of extended grapheme clusters (UAX #29), the unit of the
//! `maxGraphemes` and `minGraphemes` limits of AT Protocol lexicons.

use pyo3::prelude::*;
use unicode_segmentation::UnicodeSegmentation;

/// The version of Unicode that decides the cluster boundaries.
pub(crate) fn unicode_version() -> String {
    let (major, minor, update) = unicode_segmentation::UNICODE_VERSION;
    format!("{major}.{minor}.{update}")
}

#[pyfunction]
pub fn count_graphemes(text: &str) -> usize {
    if text.is_ascii() {
        return text.len() - count_crlf(text.as_bytes());
    }
    text.graphemes(true).count()
}

fn count_crlf(ascii: &[u8]) -> usize {
    ascii.windows(2).filter(|pair| pair == b"\r\n").count()
}
