// src/store/pit_stops.rs
//! D-11 `pit_stops`: one row per completed stop. The detector writes a stop
//! in the same flush window as its lap (R-07 batching happens upstream);
//! each insert here is a single statement.

use rusqlite::{params, OptionalExtension};

use crate::error::AppResult;
use crate::store::{store_error, Store};

/// One `pit_stops` row (D-11).
#[derive(Debug, Clone, PartialEq)]
pub struct PitStopRow {
    /// Row id assigned by SQLite.
    pub id: i64,
    /// Owning session (FK to `sessions.id`).
    pub session_id: i64,
    /// 1-based lap number carrying the stop.
    pub lap: u32,
    /// Stationary time in the box, seconds.
    pub duration_s: f64,
    /// Total lap-time loss vs a clean lap, seconds (D-12 floor upstream).
    pub loss_s: f64,
}

/// Named column indices into every `pit_stops` SELECT (mapper order).
const COL_ID: usize = 0;
const COL_SESSION_ID: usize = 1;
const COL_LAP: usize = 2;
const COL_DURATION_S: usize = 3;
const COL_LOSS_S: usize = 4;

const SQL_INSERT_PIT_STOP: &str =
    "INSERT INTO pit_stops (session_id, lap, duration_s, loss_s) VALUES (?1, ?2, ?3, ?4)";
const SQL_LIST_BY_SESSION: &str = "SELECT id, session_id, lap, duration_s, loss_s FROM pit_stops WHERE session_id = ?1 ORDER BY lap ASC, id ASC";
const SQL_LATEST: &str = "SELECT id, session_id, lap, duration_s, loss_s FROM pit_stops WHERE session_id = ?1 ORDER BY lap DESC, id DESC LIMIT 1";

impl Store {
    /// Inserts one pit stop and returns the stored row.
    pub fn insert_pit_stop(
        &self,
        session_id: i64,
        lap: u32,
        duration_s: f64,
        loss_s: f64,
    ) -> AppResult<PitStopRow> {
        self.conn()
            .execute(
                SQL_INSERT_PIT_STOP,
                params![session_id, i64::from(lap), duration_s, loss_s],
            )
            .map_err(|e| store_error("insert pit stop", e))?;
        Ok(PitStopRow {
            id: self.conn().last_insert_rowid(),
            session_id,
            lap,
            duration_s,
            loss_s,
        })
    }

    /// All stops of one session in lap order (id tiebreak, R-09).
    pub fn list_pit_stops(&self, session_id: i64) -> AppResult<Vec<PitStopRow>> {
        let mut stmt = self
            .conn()
            .prepare(SQL_LIST_BY_SESSION)
            .map_err(|e| store_error("prepare pit stop list", e))?;
        let rows = stmt
            .query_map(params![session_id], row_to_pit_stop)
            .map_err(|e| store_error("list pit stops", e))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| store_error("collect pit stop rows", e))
    }

    /// The most recent stop of one session (highest lap); `None` when the
    /// session has no stops yet.
    pub fn latest_pit_stop(&self, session_id: i64) -> AppResult<Option<PitStopRow>> {
        self.conn()
            .query_row(SQL_LATEST, params![session_id], row_to_pit_stop)
            .optional()
            .map_err(|e| store_error("latest pit stop", e))
    }
}

/// Row mapper using the named `COL_*` indices. The DDL CHECK keeps lap >= 1,
/// so the cast is total under that invariant.
fn row_to_pit_stop(row: &rusqlite::Row<'_>) -> rusqlite::Result<PitStopRow> {
    Ok(PitStopRow {
        id: row.get(COL_ID)?,
        session_id: row.get(COL_SESSION_ID)?,
        lap: row.get::<_, i64>(COL_LAP)? as u32,
        duration_s: row.get(COL_DURATION_S)?,
        loss_s: row.get(COL_LOSS_S)?,
    })
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::SessionType;
    use crate::store::test_support::{remove_db_files, temp_db_path};

    /// Insert, ordered per-session list and latest lookup; sessions without
    /// stops return empty/None.
    #[test]
    fn pit_stop_insert_list_and_latest() {
        let path = temp_db_path("pit_stops");
        let store = Store::open(&path).unwrap();
        let with_stops = store
            .insert_session("Sebring", "Porsche 963", SessionType::Race, 1_000, None)
            .unwrap();
        let without = store
            .insert_session("Spa", "Ferrari 499P", SessionType::Practice, 2_000, None)
            .unwrap();

        let stop1 = store
            .insert_pit_stop(with_stops.id, 12, 24.5, 31.0)
            .unwrap();
        let stop2 = store
            .insert_pit_stop(with_stops.id, 30, 20.0, 28.5)
            .unwrap();
        assert_eq!(stop1.lap, 12);
        assert_eq!(stop1.duration_s, 24.5);
        assert_eq!(stop1.loss_s, 31.0);
        assert_eq!(stop2.session_id, with_stops.id);

        let list = store.list_pit_stops(with_stops.id).unwrap();
        assert_eq!(list, [stop1.clone(), stop2.clone()], "ordered by lap ASC");

        let latest = store
            .latest_pit_stop(with_stops.id)
            .unwrap()
            .expect("a stop exists");
        assert_eq!(latest, stop2);

        assert!(store.list_pit_stops(without.id).unwrap().is_empty());
        assert!(store.latest_pit_stop(without.id).unwrap().is_none());

        drop(store);
        remove_db_files(&path);
    }
}
