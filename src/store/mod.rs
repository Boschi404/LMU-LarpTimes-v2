// src/store/mod.rs
//! SQLite store layer (R-07): the only module that writes to the database.
//!
//! - `schema`: the `Store` handle, pragma setup (WAL, foreign keys) and
//!   migrations tracked by `PRAGMA user_version`.
//! - `sessions`: D-11 `sessions` (UUID ids, newest-first list).
//! - `laps`: D-11 `laps` (one-transaction batched inserts, filtered paging
//!   queries, soft delete/restore, mapping to the D-01 fit input).
//! - `pit_stops`: D-11 `pit_stops` (insert, per-session list, latest).
//!
//! Schema contract: D-11 plus the PORT.md store row (WAL pragma; indexes on
//! `(session_id, lap_number)`, `(lap_time_s)`, `(is_deleted)`, `(compound)`).
//! `stints` lives in the same DDL; its writer lands with the detector wave
//! and must go through this module too (R-07).

pub mod laps;
pub mod pit_stops;
pub mod schema;
pub mod sessions;

pub use laps::{lap_input_from_row, lap_inputs, LapFilter, LapOrder, LapRow};
pub use pit_stops::PitStopRow;
pub use schema::Store;
pub use sessions::SessionRow;

use crate::error::AppError;

/// Wraps a rusqlite failure into `AppError::Store` with an ASCII context
/// prefix ("what failed: source") (R-04, R-05).
pub(crate) fn store_error(context: &str, source: rusqlite::Error) -> AppError {
    AppError::store(format!("{context}: {source}"))
}

// ---------------------------------------------------------------------------
// Test support (unique temp databases; no new crates per task contract)
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod test_support {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    /// Monotonic suffix component so parallel test threads never collide.
    static TEMP_DB_SEQ: AtomicU64 = AtomicU64::new(0);

    /// Unique temp-database path: temp_dir + tag + pid + seq + time nanos.
    pub(crate) fn temp_db_path(tag: &str) -> PathBuf {
        let seq = TEMP_DB_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mut path = std::env::temp_dir();
        path.push(format!(
            "lmu_larptimes_{tag}_{}_{}_{nanos:x}.db",
            std::process::id(),
            seq
        ));
        path
    }

    /// Best-effort removal of a database file plus its WAL/SHM sidecars.
    /// Errors are ignored on purpose: a locked leftover must not fail a test.
    pub(crate) fn remove_db_files(path: &Path) {
        for suffix in ["", "-wal", "-shm"] {
            let mut file = path.as_os_str().to_os_string();
            file.push(suffix);
            let _ = std::fs::remove_file(file);
        }
    }
}
