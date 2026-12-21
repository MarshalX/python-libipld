//! Cheaper allocation and deallocation for a `#[pyclass]` that programs hold in
//! large numbers. The slots pyo3 generates zero the memory, move the value
//! twice, and take a global lock for every object freed.
//!
//! Only sound for a final class without a base, `__dict__`, weak references or
//! GC support.

#[cfg(CPython)]
mod direct {
    use pyo3::{exceptions::PyImportError, ffi, prelude::*, PyClass};

    pub(crate) fn install_dealloc<T: PyClass>(py: Python<'_>) -> PyResult<()> {
        unsafe {
            let tp = T::type_object_raw(py);
            // `value_ptr` assumes a layout that pyo3 does not promise.
            if (*tp).tp_basicsize as usize != size_of::<ffi::PyObject>() + size_of::<T>() {
                return Err(PyImportError::new_err("Unexpected class layout"));
            }
            (*tp).tp_dealloc = Some(dealloc::<T>);
        }
        Ok(())
    }

    /// # Safety
    /// `install_dealloc::<T>` must have succeeded: it checks the class layout.
    #[inline(always)]
    pub(crate) unsafe fn new_instance<T: PyClass>(
        py: Python<'_>,
        value: T,
    ) -> PyResult<Bound<'_, T>> {
        let obj = ffi::PyObject_New::<ffi::PyObject>(T::type_object_raw(py));
        if obj.is_null() {
            return Err(PyErr::fetch(py));
        }
        value_ptr::<T>(obj).write(value);
        Ok(Bound::from_owned_ptr(py, obj).cast_into_unchecked())
    }

    unsafe extern "C" fn dealloc<T: PyClass>(obj: *mut ffi::PyObject) {
        let tp = ffi::Py_TYPE(obj);
        value_ptr::<T>(obj).drop_in_place();
        ffi::PyObject_Free(obj.cast());
        // Every instance owns a reference to its heap type.
        ffi::Py_DECREF(tp.cast());
    }

    #[inline(always)]
    unsafe fn value_ptr<T: PyClass>(obj: *mut ffi::PyObject) -> *mut T {
        const { assert!(align_of::<T>() <= align_of::<ffi::PyObject>()) };
        obj.add(1).cast()
    }
}

#[cfg(not(CPython))]
mod generated {
    use pyo3::{prelude::*, PyClass};

    pub(crate) fn install_dealloc<T: PyClass>(_py: Python<'_>) -> PyResult<()> {
        Ok(())
    }

    pub(crate) unsafe fn new_instance<T: PyClass + Into<PyClassInitializer<T>>>(
        py: Python<'_>,
        value: T,
    ) -> PyResult<Bound<'_, T>> {
        Bound::new(py, value)
    }
}

#[cfg(CPython)]
pub(crate) use direct::{install_dealloc, new_instance};
#[cfg(not(CPython))]
pub(crate) use generated::{install_dealloc, new_instance};
