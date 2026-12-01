//! M0 acceptance: link libghostty, init it, print its version.
use std::ffi::{CString, c_char};

fn main() {
    let arg0 = CString::new("flaude").unwrap();
    let mut argv: [*mut c_char; 2] = [arg0.as_ptr() as *mut c_char, std::ptr::null_mut()];
    // SAFETY: argv is a NUL-terminated array of valid C strings that outlives the call.
    let rc = unsafe { ghostty_sys::ghostty_init(1, argv.as_mut_ptr()) };
    assert_eq!(rc, 0, "ghostty_init failed: {rc}");

    // SAFETY: ghostty_info returns a static string slice owned by libghostty.
    let info = unsafe { ghostty_sys::ghostty_info() };
    let bytes =
        unsafe { std::slice::from_raw_parts(info.version as *const u8, info.version_len as usize) };
    println!("libghostty {}", String::from_utf8_lossy(bytes));
}
