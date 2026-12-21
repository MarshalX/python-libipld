use std::cell::Cell;
use std::mem::ManuallyDrop;
#[cfg(CPython)]
use std::ptr::NonNull;

#[cfg(CPython)]
use pyo3::ffi;
use pyo3::{prelude::*, types::PyBytes};

// Retaining bigger buffers would pin worst-case memory per thread forever.
const MAX_POOLED_CAPACITY: usize = 1 << 20;

const MIN_CAPACITY: usize = 256;

thread_local! {
    static POOL: Cell<Vec<u8>> = const { Cell::new(Vec::new()) };
}

/// Growable output that ends up as a Python `bytes`.
///
/// Small outputs reuse a pooled `Vec` and are copied into an exactly sized
/// `bytes` at the end. For big ones that last copy is the expensive part, so
/// past the pool limit the output grows inside the `bytes` itself.
// `repr(C)` keeps `len` and `capacity` apart. Side by side they are loaded as a
// pair, which stalls when `len` was only just stored, as after every append.
#[repr(C)]
pub(crate) struct OutputBuffer {
    // Raw parts of the current storage: appending must not depend on its kind.
    start: *mut u8,
    len: usize,
    storage: Storage,
    capacity: usize,
}

enum Storage {
    Vec,
    #[cfg(CPython)]
    PyBytes(NonNull<ffi::PyObject>),
}

impl OutputBuffer {
    /// Takes `py` because growing and dropping touch Python objects.
    #[inline]
    pub(crate) fn new(_py: Python<'_>) -> Self {
        let mut vec = ManuallyDrop::new(POOL.take());
        OutputBuffer {
            start: vec.as_mut_ptr(),
            len: 0,
            capacity: vec.capacity(),
            storage: Storage::Vec,
        }
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub(crate) fn as_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.start, self.len) }
    }

    #[inline]
    pub(crate) fn as_mut_slice(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.start, self.len) }
    }

    #[inline]
    pub(crate) fn truncate(&mut self, len: usize) {
        self.len = self.len.min(len);
    }

    #[inline]
    pub(crate) fn append(&mut self, data: &[u8]) {
        unsafe {
            self.append_with(data.len(), |end| {
                end.copy_from_nonoverlapping(data.as_ptr(), data.len());
                data.len()
            });
        }
    }

    /// `append` for a size known at compile time, which needs no `memcpy` call.
    #[inline(always)]
    pub(crate) fn append_array<const N: usize>(&mut self, data: &[u8; N]) {
        unsafe {
            self.append_with(N, |end| {
                end.copy_from_nonoverlapping(data.as_ptr(), N);
                N
            });
        }
    }

    /// Append what `write` puts at the pointer it is given.
    ///
    /// # Safety
    /// `write` must initialize as many bytes as it returns, `max_len` at most.
    #[inline(always)]
    pub(crate) unsafe fn append_with(
        &mut self,
        max_len: usize,
        write: impl FnOnce(*mut u8) -> usize,
    ) {
        let end = self.reserve(max_len);
        self.len += write(end);
    }

    /// Returns the end of the output, writable for `additional` bytes.
    #[inline(always)]
    fn reserve(&mut self, additional: usize) -> *mut u8 {
        if self.capacity - self.len < additional {
            self.grow(additional);
        }
        unsafe { self.start.add(self.len) }
    }

    #[cold]
    #[inline(never)]
    fn grow(&mut self, additional: usize) {
        let needed = self.len.checked_add(additional).expect("capacity overflow");
        let capacity = needed.max(self.capacity * 2).max(MIN_CAPACITY);

        #[cfg(CPython)]
        if capacity > MAX_POOLED_CAPACITY {
            return unsafe { self.grow_py_bytes(capacity) };
        }
        let mut vec = ManuallyDrop::new(unsafe { self.to_vec() });
        vec.reserve_exact(capacity - self.len);
        self.start = vec.as_mut_ptr();
        self.capacity = vec.capacity();
    }

    #[cfg(CPython)]
    unsafe fn grow_py_bytes(&mut self, capacity: usize) {
        let size = capacity as ffi::Py_ssize_t;
        let bytes = match self.storage {
            Storage::PyBytes(bytes) => resize_py_bytes(bytes, size),
            Storage::Vec => ffi::PyBytes_FromStringAndSize(std::ptr::null(), size),
        };
        let Some(bytes) = NonNull::new(bytes) else {
            // Like `Vec`: appending has no way to report an error.
            std::alloc::handle_alloc_error(std::alloc::Layout::array::<u8>(capacity).unwrap());
        };
        let start = ffi::PyBytes_AsString(bytes.as_ptr()).cast::<u8>();
        if let Storage::Vec = self.storage {
            start.copy_from_nonoverlapping(self.start, self.len);
            self.return_to_pool();
        }
        self.start = start;
        self.capacity = capacity;
        self.storage = Storage::PyBytes(bytes);
    }

    /// # Safety
    /// The storage must be `Storage::Vec`, and is owned by the result.
    unsafe fn to_vec(&self) -> Vec<u8> {
        Vec::from_raw_parts(self.start, self.len, self.capacity)
    }

    /// # Safety
    /// As for `to_vec`.
    unsafe fn return_to_pool(&self) {
        let mut vec = self.to_vec();
        if vec.capacity() <= MAX_POOLED_CAPACITY {
            vec.clear();
            POOL.set(vec);
        }
    }

    #[inline]
    pub(crate) fn finish(self, py: Python<'_>) -> PyResult<Bound<'_, PyBytes>> {
        match self.storage {
            Storage::Vec => Ok(PyBytes::new(py, self.as_slice())),
            #[cfg(CPython)]
            Storage::PyBytes(bytes) => unsafe {
                let len = ManuallyDrop::new(self).len as ffi::Py_ssize_t;
                Bound::from_owned_ptr_or_err(py, resize_py_bytes(bytes, len))
                    .map(|bytes| bytes.cast_into_unchecked())
            },
        }
    }
}

/// Returns null, with the exception set and `bytes` released, on failure.
#[cfg(CPython)]
unsafe fn resize_py_bytes(
    bytes: NonNull<ffi::PyObject>,
    size: ffi::Py_ssize_t,
) -> *mut ffi::PyObject {
    let mut bytes = bytes.as_ptr();
    crate::ffi::sys::_PyBytes_Resize(&mut bytes, size);
    bytes
}

impl Drop for OutputBuffer {
    #[inline]
    fn drop(&mut self) {
        match self.storage {
            Storage::Vec => unsafe { self.return_to_pool() },
            #[cfg(CPython)]
            Storage::PyBytes(bytes) => unsafe { ffi::Py_DECREF(bytes.as_ptr()) },
        }
    }
}
