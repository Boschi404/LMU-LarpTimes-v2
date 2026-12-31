// src/store/schema.rs
//! `Store`: the rusqlite connection wrapper every store submodule uses.
//!
//! Responsibilities (R-07): open/create the database file, set the WAL
//! journal (plus the durability and locking pragmas that pair with it),
//! enable foreign keys, and apply pending migrations tracked by
//! `PRAGMA user_version`. The D-11 DDL lives in migrations/0001_init.sql
//! and is embedded at compile time.

use std::path::Path;

use rusqlite::Connection;

use crate::error::{AppError, AppResult};
use crate::store::store_error;

/// Latest migration version; bump together with a new migrations/ file.
const CURRENT_SCHEMA_VERSION: i64 = 1;

/// Ordered migration list: `(user_version, embedded SQL)`. The runner
/// applies every entry newer than the stored version, each inside one
/// transaction together with its version stamp (all-or-nothing).
const MIGRATIONS: [(i64, &str); 1] = [(1, include_str!("../../migrations/0001_init.sql"))];

/// WAL pairing: NORMAL is the recommended durability point for WAL mode
/// (fully consistent, no per-commit fsync; checkpoints stay synced).
const SYNCHRONOUS_MODE: &str = "NORMAL";

/// Busy timeout (ms): wait instead of failing instantly when another
/// connection (server vs overlay) briefly holds the write lock.
const BUSY_TIMEOUT_MS: i64 = 5_000;

/// Pragma name for the tracked schema version (no magic strings, R-06).
const PRAGMA_USER_VERSION: &str = "user_version";

/// Shared SQLite handle. All writes go through `&self` methods using
/// `unchecked_transaction`; R-07 keeps every write inside this module.
pub struct Store {
    conn: Connection,
}

impl Store {
    /// Opens or creates the database at `path`, applies pragmas and pending
    /// migrations (R-07). WAL requires a file; see `open_in_memory` for tests.
    pub fn open(path: impl AsRef<Path>) -> AppResult<Store> {
        let path = path.as_ref();
        // First run on a clean machine: the parent folder does not exist yet
        // (%LOCALAPPDATA%\lmu-larptimes), and SQLite will not create it.
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(AppError::from)?;
            }
        }
        let conn = Connection::open(path).map_err(|e| store_error("open database", e))?;
        Self::initialize(conn)
    }

    /// Opens a throwaway in-memory database (tests). SQLite silently keeps
    /// journal_mode "memory" there; WAL behaviour must be asserted on files.
    pub fn open_in_memory() -> AppResult<Store> {
        let conn =
            Connection::open_in_memory().map_err(|e| store_error("open in-memory database", e))?;
        Self::initialize(conn)
    }

    /// Journal mode in force ("wal" on file databases, "memory" in memory).
    pub fn journal_mode(&self) -> AppResult<String> {
        self.conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .map_err(|e| store_error("read journal_mode", e))
    }

    /// Stored schema version (`PRAGMA user_version`).
    pub fn schema_version(&self) -> AppResult<i64> {
        self.conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|e| store_error("read user_version", e))
    }

    /// Pragma setup first, then migrations, in that order.
    fn initialize(conn: Connection) -> AppResult<Store> {
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| store_error("set journal_mode=WAL", e))?;
        conn.pragma_update(None, "synchronous", SYNCHRONOUS_MODE)
            .map_err(|e| store_error("set synchronous", e))?;
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(|e| store_error("set foreign_keys", e))?;
        conn.pragma_update(None, "busy_timeout", BUSY_TIMEOUT_MS)
            .map_err(|e| store_error("set busy_timeout", e))?;
        let store = Store { conn };
        store.run_migrations()?;
        Ok(store)
    }

    /// Applies every migration newer than the stored `user_version`, each in
    /// its own transaction together with the version bump (all-or-nothing).
    fn run_migrations(&self) -> AppResult<()> {
        debug_assert_eq!(
            MIGRATIONS
                .iter()
                .map(|(version, _)| *version)
                .max()
                .unwrap_or(0),
            CURRENT_SCHEMA_VERSION,
            "MIGRATIONS must end at CURRENT_SCHEMA_VERSION"
        );
        let current: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|e| store_error("read user_version", e))?;
        for (version, sql) in MIGRATIONS.iter() {
            if *version <= current {
                continue; // already applied
            }
            let tx = self
                .conn
                .unchecked_transaction()
                .map_err(|e| store_error("begin migration transaction", e))?;
            tx.execute_batch(sql)
                .map_err(|e| store_error(&format!("apply migration v{version}"), e))?;
            tx.pragma_update(None, PRAGMA_USER_VERSION, *version)
                .map_err(|e| store_error(&format!("stamp migration v{version}"), e))?;
            tx.commit()
                .map_err(|e| store_error(&format!("commit migration v{version}"), e))?;
        }
        Ok(())
    }

    /// Crate-internal connection access for the store submodules.
    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::test_support::{remove_db_files, temp_db_path};

    /// Number of application tables after migration 0001.
    const D11_TABLE_COUNT: i64 = 4;
    /// Number of contract indexes after migration 0001 (PORT.md store row).
    const D11_INDEX_COUNT: usize = 4;

    /// Migration 0001 creates the four D-11 tables, the four indexes and
    /// stamps user_version = 1.
    #[test]
    fn migration_creates_d11_tables_indexes_and_version() {
        let path = temp_db_path("schema_migrate");
        let store = Store::open(&path).unwrap();
        assert_eq!(store.schema_version().unwrap(), CURRENT_SCHEMA_VERSION);

        let tables = {
            let mut stmt = store
                .conn()
                .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
                .unwrap();
            stmt.query_map([], |row| row.get::<_, String>(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        assert_eq!(
            tables,
            ["laps", "pit_stops", "sessions", "stints"],
            "D-11 tables missing or renamed"
        );

        let indexes = {
            let mut stmt = store
                .conn()
                .prepare("SELECT name FROM sqlite_master WHERE type = 'index' AND sql IS NOT NULL ORDER BY name")
                .unwrap();
            stmt.query_map([], |row| row.get::<_, String>(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        assert_eq!(indexes.len(), D11_INDEX_COUNT);
        assert!(indexes.contains(&"idx_laps_session_lap".to_string()));
        assert!(indexes.contains(&"idx_laps_lap_time".to_string()));
        assert!(indexes.contains(&"idx_laps_is_deleted".to_string()));
        assert!(indexes.contains(&"idx_laps_compound".to_string()));

        drop(store);
        remove_db_files(&path);
    }

    /// Reopening an already-migrated database runs nothing again and keeps
    /// the schema intact.
    #[test]
    fn reopen_is_idempotent() {
        let path = temp_db_path("schema_reopen");
        {
            let store = Store::open(&path).unwrap();
            assert_eq!(store.schema_version().unwrap(), CURRENT_SCHEMA_VERSION);
        }
        {
            let store = Store::open(&path).unwrap();
            assert_eq!(store.schema_version().unwrap(), CURRENT_SCHEMA_VERSION);
            let count: i64 = store
                .conn()
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(count, D11_TABLE_COUNT);
        } // second store dropped here: connection closed before cleanup
        remove_db_files(&path);
    }

    /// WAL journal mode is actually active on a file database (pragma query).
    #[test]
    fn wal_is_active_for_file_databases() {
        let path = temp_db_path("schema_wal");
        let store = Store::open(&path).unwrap();
        assert_eq!(store.journal_mode().unwrap(), "wal");
        drop(store);
        remove_db_files(&path);
    }

    /// In-memory stores keep foreign keys on (relational integrity in tests).
    #[test]
    fn in_memory_store_enables_foreign_keys() {
        let store = Store::open_in_memory().unwrap();
        let fk: i64 = store
            .conn()
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
            .unwrap();
        assert_eq!(fk, 1);
        assert_eq!(store.schema_version().unwrap(), CURRENT_SCHEMA_VERSION);
    }
}
