//! Przykładowy plugin native dla ZLOM Plugin API 2.0.
//! Budowanie: rustc --crate-type cdylib -O lib.rs -o libwitaj_native.so
//! UWAGA: kod działa w procesie powłoki, bez izolacji. Host wymaga
//! native_trust = true w manifeście i flagi --trust-native.
use std::ffi::{c_char, c_int};

#[no_mangle]
pub extern "C" fn zlom_plugin_api() -> *const c_char {
    b"2.0\0".as_ptr() as *const c_char
}

/// request: JSON {"api":"2.0","args":[...]}; wynik zapisujemy
/// jako tekst do bufora out (NUL-terminated), zwracamy status.
#[no_mangle]
pub extern "C" fn zlom_plugin_run(
    _request: *const c_char,
    out: *mut c_char,
    cap: usize,
) -> c_int {
    let text = b"witaj z pluginu native!";
    if out.is_null() || cap == 0 {
        return 1;
    }
    let n = text.len().min(cap - 1);
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr(), out as *mut u8, n);
        *out.add(n) = 0;
    }
    0
}
