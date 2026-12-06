//! Low-level SQLite 3 C FFI bindings, RAII statement wrapper, and LE f32 vector BLOB codecs.

use std::ffi::{c_char, c_int, c_void};
use std::path::PathBuf;

pub(crate) const SQLITE_OK: c_int = 0;
pub(crate) const SQLITE_ROW: c_int = 100;
pub(crate) const SQLITE_DONE: c_int = 101;
pub(crate) const SQLITE_OPEN_READWRITE: c_int = 0x0000_0002;
pub(crate) const SQLITE_OPEN_CREATE: c_int = 0x0000_0004;
pub(crate) const SQLITE_OPEN_FULLMUTEX: c_int = 0x0001_0000;

/// SQLITE_TRANSIENT tells SQLite to copy bound string/blob bytes immediately.
pub(crate) fn sqlite_transient() -> Option<unsafe extern "C" fn(*mut c_void)> {
    // SAFETY: SQLite defines SQLITE_TRANSIENT as ((sqlite3_destructor_type)-1).
    unsafe { std::mem::transmute::<isize, Option<unsafe extern "C" fn(*mut c_void)>>(-1) }
}

#[repr(C)]
pub(crate) struct Sqlite3Raw {
    _private: [u8; 0],
}

#[repr(C)]
pub(crate) struct Sqlite3StmtRaw {
    _private: [u8; 0],
}

#[link(name = "sqlite3")]
unsafe extern "C" {
    pub(crate) fn sqlite3_open_v2(
        filename: *const c_char,
        pp_db: *mut *mut Sqlite3Raw,
        flags: c_int,
        z_vfs: *const c_char,
    ) -> c_int;
    pub(crate) fn sqlite3_close_v2(db: *mut Sqlite3Raw) -> c_int;
    pub(crate) fn sqlite3_errmsg(db: *mut Sqlite3Raw) -> *const c_char;
    pub(crate) fn sqlite3_exec(
        db: *mut Sqlite3Raw,
        sql: *const c_char,
        callback: Option<unsafe extern "C" fn(*mut c_void, c_int, *mut *mut c_char, *mut *mut c_char) -> c_int>,
        arg: *mut c_void,
        errmsg: *mut *mut c_char,
    ) -> c_int;
    pub(crate) fn sqlite3_free(ptr: *mut c_void);
    pub(crate) fn sqlite3_prepare_v2(
        db: *mut Sqlite3Raw,
        z_sql: *const c_char,
        n_byte: c_int,
        pp_stmt: *mut *mut Sqlite3StmtRaw,
        pz_tail: *mut *const c_char,
    ) -> c_int;
    pub(crate) fn sqlite3_step(stmt: *mut Sqlite3StmtRaw) -> c_int;
    pub(crate) fn sqlite3_finalize(stmt: *mut Sqlite3StmtRaw) -> c_int;
    pub(crate) fn sqlite3_changes(db: *mut Sqlite3Raw) -> c_int;
    pub(crate) fn sqlite3_bind_text(
        stmt: *mut Sqlite3StmtRaw,
        idx: c_int,
        val: *const c_char,
        n_bytes: c_int,
        destructor: Option<unsafe extern "C" fn(*mut c_void)>,
    ) -> c_int;
    pub(crate) fn sqlite3_bind_blob(
        stmt: *mut Sqlite3StmtRaw,
        idx: c_int,
        val: *const c_void,
        n_bytes: c_int,
        destructor: Option<unsafe extern "C" fn(*mut c_void)>,
    ) -> c_int;
    pub(crate) fn sqlite3_bind_int64(stmt: *mut Sqlite3StmtRaw, idx: c_int, val: i64) -> c_int;
    pub(crate) fn sqlite3_column_text(stmt: *mut Sqlite3StmtRaw, col: c_int) -> *const u8;
    pub(crate) fn sqlite3_column_bytes(stmt: *mut Sqlite3StmtRaw, col: c_int) -> c_int;
    pub(crate) fn sqlite3_column_blob(stmt: *mut Sqlite3StmtRaw, col: c_int) -> *const c_void;
    pub(crate) fn sqlite3_column_int64(stmt: *mut Sqlite3StmtRaw, col: c_int) -> i64;
}

/// RAII wrapper around a SQLite 3 database connection (opened with `FULLMUTEX` + `WAL`).
pub struct SqliteDb {
    pub(crate) raw: *mut Sqlite3Raw,
    pub(crate) path: PathBuf,
}

// SQLite opened with SQLITE_OPEN_FULLMUTEX is serialized and safe to move across threads
// when guarded by a Rust `Mutex`.
unsafe impl Send for SqliteDb {}

impl Drop for SqliteDb {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                sqlite3_close_v2(self.raw);
            }
            self.raw = std::ptr::null_mut();
        }
    }
}

pub(crate) struct SqliteStmt<'db> {
    pub(crate) raw: *mut Sqlite3StmtRaw,
    pub(crate) _db: &'db SqliteDb,
}

impl Drop for SqliteStmt<'_> {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                sqlite3_finalize(self.raw);
            }
        }
    }
}

impl<'db> SqliteStmt<'db> {
    pub(crate) fn bind_text(&mut self, idx: c_int, val: &str) -> Result<(), String> {
        let rc = unsafe {
            sqlite3_bind_text(
                self.raw,
                idx,
                val.as_ptr() as *const c_char,
                val.len() as c_int,
                sqlite_transient(),
            )
        };
        self._db.check(rc)
    }

    pub(crate) fn bind_blob(&mut self, idx: c_int, bytes: &[u8]) -> Result<(), String> {
        let ptr = if bytes.is_empty() {
            std::ptr::null()
        } else {
            bytes.as_ptr() as *const c_void
        };
        let rc = unsafe {
            sqlite3_bind_blob(self.raw, idx, ptr, bytes.len() as c_int, sqlite_transient())
        };
        self._db.check(rc)
    }

    pub(crate) fn bind_i64(&mut self, idx: c_int, val: i64) -> Result<(), String> {
        let rc = unsafe { sqlite3_bind_int64(self.raw, idx, val) };
        self._db.check(rc)
    }

    pub(crate) fn step_row(&mut self) -> Result<bool, String> {
        let rc = unsafe { sqlite3_step(self.raw) };
        match rc {
            SQLITE_ROW => Ok(true),
            SQLITE_DONE => Ok(false),
            other => Err(self._db.err_msg(other)),
        }
    }

    pub(crate) fn step_done(&mut self) -> Result<(), String> {
        let rc = unsafe { sqlite3_step(self.raw) };
        if rc == SQLITE_DONE || rc == SQLITE_ROW {
            Ok(())
        } else {
            Err(self._db.err_msg(rc))
        }
    }

    pub(crate) fn col_text(&self, col: c_int) -> String {
        unsafe {
            let ptr = sqlite3_column_text(self.raw, col);
            let len = sqlite3_column_bytes(self.raw, col);
            if ptr.is_null() || len <= 0 {
                return String::new();
            }
            let slice = std::slice::from_raw_parts(ptr, len as usize);
            String::from_utf8_lossy(slice).into_owned()
        }
    }

    pub(crate) fn col_blob(&self, col: c_int) -> Vec<u8> {
        unsafe {
            let ptr = sqlite3_column_blob(self.raw, col);
            let len = sqlite3_column_bytes(self.raw, col);
            if ptr.is_null() || len <= 0 {
                return Vec::new();
            }
            std::slice::from_raw_parts(ptr as *const u8, len as usize).to_vec()
        }
    }

    pub(crate) fn col_i64(&self, col: c_int) -> i64 {
        unsafe { sqlite3_column_int64(self.raw, col) }
    }
}


pub fn encode_f32_vec(vec: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vec.len() * 4);
    for &v in vec {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

pub fn decode_f32_vec(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&chunk| f32::from_le_bytes(chunk))
        .collect()
}
