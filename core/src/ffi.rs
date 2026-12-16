//! Layer 3. JSON-over-FFI. Callers pass envelopes and receive envelopes.
//! This boundary does not grant capabilities and does not complete a job.

use crate::kernel::{Kernel, DEMO_SEED};
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_uchar};
use std::ptr;

#[no_mangle]
pub extern "C" fn kernel_boot(seed: *const c_uchar, seed_len: usize) -> *mut Kernel {
    let bytes = if seed.is_null() || seed_len == 0 {
        DEMO_SEED.to_vec()
    } else {
        unsafe { std::slice::from_raw_parts(seed, seed_len).to_vec() }
    };
    Box::into_raw(Box::new(Kernel::boot(&bytes)))
}

#[no_mangle]
pub extern "C" fn kernel_dispatch(kernel: *mut Kernel, envelope: *const c_char) -> *mut c_char {
    if kernel.is_null() || envelope.is_null() {
        return ptr::null_mut();
    }
    let kernel = unsafe { &mut *kernel };
    let text = unsafe { CStr::from_ptr(envelope) }.to_string_lossy();
    match CString::new(kernel.dispatch_json(&text)) {
        Ok(owned) => owned.into_raw(),
        Err(_) => ptr::null_mut(),
    }
}

#[no_mangle]
pub extern "C" fn kernel_state_hash(kernel: *const Kernel) -> *mut c_char {
    if kernel.is_null() {
        return ptr::null_mut();
    }
    let kernel = unsafe { &*kernel };
    match CString::new(kernel.state_hash()) {
        Ok(owned) => owned.into_raw(),
        Err(_) => ptr::null_mut(),
    }
}

#[no_mangle]
pub extern "C" fn kernel_string_free(ptr_value: *mut c_char) {
    if !ptr_value.is_null() {
        unsafe { drop(CString::from_raw(ptr_value)) };
    }
}

#[no_mangle]
pub extern "C" fn kernel_free(kernel: *mut Kernel) {
    if !kernel.is_null() {
        unsafe { drop(Box::from_raw(kernel)) };
    }
}
