// src/web/state.rs
//! Shared web state and the store-access seam.
//!
//! The dashboard opens one SQLite connection per request inside
//! `spawn_blocking` (rusqlite is synchronous and `!Sync`, so a single shared
//! connection would need a mutex held across blocking work; a per-request
//! connection is simpler and WAL makes concurrent readers cheap). The first
//! access in a process seeds the synthetic demo when the store is empty
//! (decision D-W1 in `docs/DECISIONS-ARENA.md`, web seed row).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::error::{AppError, AppResult};
use crate::store::{LapFilter, LapRow, Store};

/// State shared by every handler.
#[derive(Clone)]
pub struct AppState {
    /// SQLite database file backing every page.
    pub db_path: Arc<PathBuf>,
    /// Guarantees the first-run seed check happens exactly once per process.
    seed_check: Arc<Mutex<bool>>,
}

impl AppState {
    /// Builds the state for a database path.
    pub fn new(db_path: PathBuf) -> AppState {
        AppState {
            db_path: Arc::new(db_path),
            seed_check: Arc::new(Mutex::new(false)),
        }
    }

    /// Runs `f` against a freshly opened store on the blocking thread pool,
    /// performing the one-time demo seed first (no-op on a non-empty store).
    pub async fn with_store<T, F>(&self, f: F) -> AppResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&Store) -> AppResult<T> + Send + 'static,
    {
        let db_path = Arc::clone(&self.db_path);
        let seed_check = Arc::clone(&self.seed_check);
        let joined = tokio::task::spawn_blocking(move || {
            let store = Store::open(&*db_path)?;
            {
                let mut checked = seed_check
                    .lock()
                    .map_err(|_| AppError::store("seed flag poisoned"))?;
                if !*checked {
                    crate::web::seed::ensure_seeded(&store)?;
                    *checked = true;
                }
            }
            f(&store)
        })
        .await;
        match joined {
            Ok(result) => result,
            Err(join_error) => Err(AppError::store(format!("store task failed: {join_error}"))),
        }
    }
}

/// Lap rows of one session (live rows only, lap-number order) as records.
pub fn live_laps(store: &Store, session_id: i64) -> AppResult<Vec<LapRow>> {
    store.get_filtered_laps(&LapFilter {
        session_id: Some(session_id),
        ..LapFilter::default()
    })
}

/// Total live lap count of the whole store (archive headline number).
pub fn total_live_laps(store: &Store) -> AppResult<u64> {
    store.count_laps(&LapFilter::default())
}
