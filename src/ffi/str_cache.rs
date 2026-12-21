//! Reuse of short `str` objects between decodes. atproto-shape payloads repeat a
//! small vocabulary of map keys (`$type`, `did`, `cid`) and values
//! (`app.bsky.feed.post`, `en`).

// Without the GIL the caches would need locking that costs more than it saves.
#[cfg(all(CPython, not(Py_GIL_DISABLED)))]
mod cached {
    use std::cell::UnsafeCell;

    use pyo3::types::PyString;
    use pyo3::{ffi, prelude::*};

    use crate::ffi::string::{ascii_bytes, ascii_bytes_unchecked, from_bytes};
    use crate::io::short::eq_short;

    const SETS: usize = 1024;
    const MAX_KEY_LEN: usize = 64;
    // Longer values are mostly unique: URIs, CIDs, prose.
    const MAX_VALUE_LEN: usize = 32;

    static KEYS: GilProtected<StrCache> = GilProtected::new(StrCache::EMPTY);
    static VALUES: GilProtected<ValueCache> = GilProtected::new(ValueCache {
        strings: StrCache::EMPTY,
        last_missed: [0; SETS],
    });

    #[inline]
    pub(crate) fn cached_key<'py>(py: Python<'py>, bytes: &[u8]) -> PyResult<Bound<'py, PyString>> {
        if bytes.len() > MAX_KEY_LEN {
            return from_bytes(py, bytes);
        }
        let hash = hash(bytes);
        if let Some(key) = unsafe { &*KEYS.get(py) }.get(py, hash, bytes) {
            return Ok(key);
        }
        add_key(py, hash, bytes)
    }

    // Out of line, like `add_value`, to keep the common path of a hit lean.
    #[inline(never)]
    fn add_key<'py>(py: Python<'py>, hash: u64, bytes: &[u8]) -> PyResult<Bound<'py, PyString>> {
        let key = from_bytes(py, bytes)?;
        // Stored inside the `str`, sparing every later dict insert the hashing.
        key.hash()?;
        unsafe { &mut *KEYS.get(py) }.insert(hash, &key);
        Ok(key)
    }

    // Kept out of the recursive decoder, whose stack frame it would enlarge.
    #[inline(never)]
    pub(crate) fn cached_value<'py>(
        py: Python<'py>,
        bytes: &[u8],
    ) -> PyResult<Bound<'py, PyString>> {
        if bytes.len() > MAX_VALUE_LEN {
            return from_bytes(py, bytes);
        }
        let hash = hash(bytes);
        if let Some(value) = unsafe { &*VALUES.get(py) }.strings.get(py, hash, bytes) {
            return Ok(value);
        }
        add_value(py, hash, bytes)
    }

    #[inline(never)]
    fn add_value<'py>(py: Python<'py>, hash: u64, bytes: &[u8]) -> PyResult<Bound<'py, PyString>> {
        let value = from_bytes(py, bytes)?;
        let cache = unsafe { &mut *VALUES.get(py) };
        if cache.missed_before(hash) {
            cache.strings.insert(hash, &value);
        }
        Ok(value)
    }

    struct ValueCache {
        strings: StrCache,
        last_missed: [u64; SETS],
    }

    impl ValueCache {
        /// Caching a value only on its second miss keeps unique ones, such as
        /// timestamps, from evicting everything else.
        #[inline]
        fn missed_before(&mut self, hash: u64) -> bool {
            std::mem::replace(&mut self.last_missed[set_index(hash)], hash) == hash
        }
    }

    /// Two-way set-associative, so that two hot strings sharing a set don't keep
    /// evicting each other.
    struct StrCache {
        sets: [[Entry; 2]; SETS],
    }

    #[derive(Clone, Copy)]
    struct Entry {
        hash: u64,
        // Owned compact ASCII `str`, or null.
        string: *mut ffi::PyObject,
    }

    impl StrCache {
        const EMPTY: StrCache = StrCache {
            sets: [[Entry {
                hash: 0,
                string: std::ptr::null_mut(),
            }; 2]; SETS],
        };

        #[inline(always)]
        fn get<'py>(
            &self,
            py: Python<'py>,
            hash: u64,
            bytes: &[u8],
        ) -> Option<Bound<'py, PyString>> {
            for entry in &self.sets[set_index(hash)] {
                if entry.hash == hash && !entry.string.is_null() {
                    unsafe {
                        if eq_short(ascii_bytes_unchecked(entry.string), bytes) {
                            let string = Bound::from_borrowed_ptr(py, entry.string);
                            return Some(string.cast_into_unchecked());
                        }
                    }
                }
            }
            None
        }

        /// Non-ASCII strings are not cached: `get` could not compare them cheaply.
        #[inline]
        fn insert(&mut self, hash: u64, string: &Bound<'_, PyString>) {
            if unsafe { ascii_bytes(string.as_ptr()) }.is_none() {
                return;
            }
            let [newest, oldest] = &mut self.sets[set_index(hash)];
            let evicted = std::mem::replace(oldest, *newest);
            *newest = Entry {
                hash,
                string: string.clone().into_ptr(),
            };
            unsafe { ffi::Py_XDECREF(evicted.string) };
        }
    }

    #[inline]
    fn set_index(hash: u64) -> usize {
        // The multiplications in `hash` mix the high bits best.
        (hash >> (64 - SETS.trailing_zeros())) as usize
    }

    /// Reads at most three words however long the string is. Strings that differ
    /// only outside of them collide, which costs a comparison but is harmless.
    #[inline]
    fn hash(bytes: &[u8]) -> u64 {
        const K: u64 = 0x9e37_79b9_7f4a_7c15;
        let word = |chunk: &[u8; 8]| u64::from_le_bytes(*chunk);
        let half = |chunk: &[u8; 4]| u32::from_le_bytes(*chunk) as u64;

        let (head, tail) = if let Some(head) = bytes.first_chunk::<8>() {
            (word(head), bytes.last_chunk().map_or(0, word))
        } else if let Some(head) = bytes.first_chunk::<4>() {
            (half(head), bytes.last_chunk().map_or(0, half))
        } else {
            (bytes.iter().fold(0, |acc, &b| acc << 8 | b as u64), 0)
        };
        // Timestamps share their head and tail and differ in between.
        let middle = if bytes.len() > 16 {
            bytes[bytes.len() / 2 - 4..].first_chunk().map_or(0, word)
        } else {
            0
        };

        let seed = (bytes.len() as u64).wrapping_mul(K);
        let tail = tail ^ middle.wrapping_mul(K).rotate_left(32);
        ((head ^ seed).wrapping_mul(K) ^ tail).wrapping_mul(K)
    }

    struct GilProtected<T>(UnsafeCell<T>);

    // Only reachable through `get`, which takes proof that the GIL is held.
    unsafe impl<T> Sync for GilProtected<T> {}

    impl<T> GilProtected<T> {
        const fn new(value: T) -> Self {
            GilProtected(UnsafeCell::new(value))
        }

        /// References made from the result must not outlive a call that can run
        /// Python code and thereby re-enter the cache.
        #[inline]
        fn get(&self, _py: Python<'_>) -> *mut T {
            self.0.get()
        }
    }
}

#[cfg(all(CPython, not(Py_GIL_DISABLED)))]
pub(crate) use cached::{cached_key, cached_value};

#[cfg(not(all(CPython, not(Py_GIL_DISABLED))))]
pub(crate) use crate::ffi::string::{from_bytes as cached_key, from_bytes as cached_value};
