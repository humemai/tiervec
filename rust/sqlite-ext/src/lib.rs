//! tiervec as a loadable SQLite extension (issue #500): `.load ./libtiervec_sqlite` or `SELECT load_extension('./libtiervec_sqlite')`
//! registers the module `tiervec`, and the module `vec1` and the functions of `vec1` when the connection has no `vec1` of its own. The
//! code is `tiervec::vtab::register`, the same that HumemDB calls in-process: this crate only gives SQLite its entry point.

use std::ffi::{c_char, c_int};

use rusqlite::Connection;
use rusqlite::ffi::{sqlite3, sqlite3_api_routines};

/// the oldest host that this extension loads into (SQLite 3.45.3, the API table of rusqlite 0.44)
const MIN_SQLITE: c_int = 3_045_003;

/// the entry point that SQLite derives from the file name `libtiervec_sqlite`... or that a caller names
///
/// # Safety
/// Called by SQLite with a connection and its API table.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sqlite3_tiervec_init(
    db: *mut sqlite3,
    pz_err_msg: *mut *mut c_char,
    p_api: *mut sqlite3_api_routines,
) -> c_int {
    // SAFETY: SQLite passes its own API table; the version is read through it before any wrapper of rusqlite runs
    let version = unsafe {
        p_api
            .as_ref()
            .and_then(|api| api.libversion_number)
            .map(|f| f())
    };
    // rusqlite's wrappers panic (and a panic cannot unwind into SQLite) when the host lacks a function that they call, so an older host is
    // refused here with a plain error code. The floor is the SQLite that rusqlite 0.44 builds its API table for.
    if version.is_none_or(|v| v < MIN_SQLITE) {
        return rusqlite::ffi::SQLITE_ERROR;
    }
    // SAFETY: SQLite passes its own connection, error slot and API table; `register` only registers functions and a module
    unsafe {
        Connection::extension_init2(db, pz_err_msg, p_api, |conn| {
            tiervec::vtab::register(&conn)?;
            // persistent: the module's code must stay mapped as long as a connection may use it
            Ok(true)
        })
    }
}

/// the entry point of an extension that is loaded with no name for it
///
/// # Safety
/// Called by SQLite with a connection and its API table.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sqlite3_extension_init(
    db: *mut sqlite3,
    pz_err_msg: *mut *mut c_char,
    p_api: *mut sqlite3_api_routines,
) -> c_int {
    // SAFETY: as above
    unsafe { sqlite3_tiervec_init(db, pz_err_msg, p_api) }
}
