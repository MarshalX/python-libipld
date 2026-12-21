//! CPython-only symbols; not provided by pyo3-ffi.

use pyo3::ffi;

include!(concat!(env!("OUT_DIR"), "/extern_libpython.rs"));

extern_libpython! {
    // x86 Windows import names drop one leading `_`.
    #[cfg_attr(all(windows, target_arch = "x86"), link_name = "__PyDict_NewPresized")]
    pub(crate) fn _PyDict_NewPresized(minused: ffi::Py_ssize_t) -> *mut ffi::PyObject;

    #[cfg_attr(all(windows, target_arch = "x86"), link_name = "__PyBytes_Resize")]
    pub(crate) fn _PyBytes_Resize(
        bytes: *mut *mut ffi::PyObject,
        newsize: ffi::Py_ssize_t,
    ) -> std::ffi::c_int;
}
