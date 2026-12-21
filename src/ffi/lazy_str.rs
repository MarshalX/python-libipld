use std::sync::atomic::{AtomicPtr, Ordering};

use pyo3::types::PyString;
use pyo3::{ffi, prelude::*, Borrowed};

/// A `str` built on first use. Half the size of a `PyOnceLock`, because racing
/// threads may each build one; the first to store it wins.
///
/// Must be dropped with the thread attached to the interpreter.
#[derive(Default)]
pub(crate) struct LazyPyStr(AtomicPtr<ffi::PyObject>);

impl LazyPyStr {
    pub(crate) fn from_str(s: Bound<'_, PyString>) -> Self {
        LazyPyStr(AtomicPtr::new(s.into_ptr()))
    }

    pub(crate) fn get_or_try_init<'a, 'py>(
        &'a self,
        py: Python<'py>,
        build: impl FnOnce() -> PyResult<Bound<'py, PyString>>,
    ) -> PyResult<Borrowed<'a, 'py, PyString>> {
        let mut stored = self.0.load(Ordering::Acquire);
        if stored.is_null() {
            let new = build()?;
            stored = match self.0.compare_exchange(
                std::ptr::null_mut(),
                new.as_ptr(),
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => new.into_ptr(),
                Err(winner) => winner,
            };
        }
        Ok(unsafe { Borrowed::from_ptr(py, stored).cast_unchecked() })
    }
}

impl Drop for LazyPyStr {
    fn drop(&mut self) {
        unsafe { ffi::Py_XDECREF(*self.0.get_mut()) };
    }
}
