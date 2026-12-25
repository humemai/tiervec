//! The two C files of vendor/: the page checksum VFS of HumemDB as the default VFS, and vec1 on every connection.
use bakeoff_stream::Res;
use rusqlite::ffi::{sqlite3, sqlite3_api_routines};
use std::ffi::{c_char, c_int};

type Init =
    unsafe extern "C" fn(*mut sqlite3, *mut *mut c_char, *const sqlite3_api_routines) -> c_int;

unsafe extern "C" {
    fn sqlite3_register_cksumvfs(unused: *const c_char) -> c_int;
    #[cfg(vec1_avx2)]
    fn sqlite3Vec1InitAVX2(
        db: *mut sqlite3,
        err: *mut *mut c_char,
        api: *const sqlite3_api_routines,
    ) -> c_int;
    #[cfg(not(vec1_avx2))]
    fn dbtest_vec1_init(
        db: *mut sqlite3,
        err: *mut *mut c_char,
        api: *const sqlite3_api_routines,
    ) -> c_int;
}

/// Called once, before the first connection.
pub fn register() -> Res<()> {
    #[cfg(vec1_avx2)]
    let init: Init = {
        if !(std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma"))
        {
            return Err("this program needs AVX2 and FMA".into());
        }
        sqlite3Vec1InitAVX2
    };
    #[cfg(not(vec1_avx2))]
    let init: Init = dbtest_vec1_init;
    // SAFETY: both are the entry points of the statically linked files, with the signatures SQLite documents
    unsafe {
        let rc = sqlite3_register_cksumvfs(std::ptr::null());
        if rc != rusqlite::ffi::SQLITE_OK && rc != rusqlite::ffi::SQLITE_OK_LOAD_PERMANENTLY {
            return Err(format!("cksumvfs: error {rc}").into());
        }
        let rc = rusqlite::ffi::sqlite3_auto_extension(Some(init));
        if rc != rusqlite::ffi::SQLITE_OK {
            return Err(format!("vec1: error {rc}").into());
        }
    }
    Ok(())
}
