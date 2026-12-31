// src/store/laps.rs
//! D-11 `laps`: batched inserts (R-07), filtered paging queries, soft
//! delete/restore, and row mapping to the degradation fit input (D-01/D-02).
//!
//! All reads join `sessions` so the archive endpoint can filter on the
//! session-level `track`/`car` columns next to the lap-level ones. Order
//! clauses are whitelisted enum variants (never caller strings), and every
//! query is paginated server-side with LIMIT/OFFSET.

use rusqlite::types::Value;
use rusqlite::{params, params_from_iter};

use crate::domain::types::{LapInput, Wheels};
use crate::error::{AppError, AppResult};
use crate::store::{store_error, Store};

/// One `laps` row (D-11). Per-wheel vectors keep the fixed FL, FR, RL, RR
/// order (D-10). `id` is assigned by SQLite on insert and is ignored when a
/// row is passed to `insert_lap_batch`.
#[derive(Debug, Clone, PartialEq)]
pub struct LapRow {
    /// Row id assigned by SQLite (0 on to-be-inserted rows).
    pub id: i64,
    /// Owning session (FK to `sessions.id`).
    pub session_id: i64,
    /// 1-based lap number; 0 = unknown (v1 parity).
    pub lap_number: u32,
    /// Lap time in seconds; `None` mirrors the v1 missing/invalid case.
    pub lap_time_s: Option<f64>,
    /// Fuel at lap start, litres.
    pub fuel_start_l: Option<f64>,
    /// Fuel at lap end, litres.
    pub fuel_end_l: Option<f64>,
    /// Tyre age in laps since the set went on.
    pub tyre_age_laps: u32,
    /// Raw compound string as reported by the sim.
    pub compound: Option<String>,
    /// End-of-lap tread fraction per wheel, 1.0 = new.
    pub wear: Wheels,
    /// End-of-lap tyre core temperature per wheel, Celsius.
    pub temp: Wheels,
    /// Damper deflection per wheel (sim passthrough).
    pub damper: Wheels,
    /// Sector times JSON TEXT (`{s1, s2, s3, ms?, speed?}`, D-11 contract).
    pub sector_times_json: String,
    /// D-12 validity flag.
    pub valid: bool,
    /// R-07 soft-delete flag.
    pub is_deleted: bool,
}

/// Sort orders for `get_filtered_laps`; whitelisted, never caller strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LapOrder {
    /// Lap number ascending (deterministic id tiebreak).
    #[default]
    LapNumberAsc,
    /// Lap number descending.
    LapNumberDesc,
    /// Lap time ascending (NULL times sort first, SQLite default).
    LapTimeAsc,
    /// Lap time descending (NULL times sort last, SQLite default).
    LapTimeDesc,
}

impl LapOrder {
    /// Whitelisted ORDER BY fragment with a deterministic id tiebreak (R-09).
    const fn clause(self) -> &'static str {
        match self {
            LapOrder::LapNumberAsc => "l.lap_number ASC, l.id ASC",
            LapOrder::LapNumberDesc => "l.lap_number DESC, l.id DESC",
            LapOrder::LapTimeAsc => "l.lap_time_s ASC, l.id ASC",
            LapOrder::LapTimeDesc => "l.lap_time_s DESC, l.id DESC",
        }
    }
}

/// Filter set for `get_filtered_laps` / `count_laps`.
///
/// `None` fields impose no constraint, EXCEPT `is_deleted`, where `None`
/// means "exclude soft-deleted rows" (the archive default view); pass
/// `Some(true)` to list deleted rows (restore UI) or `Some(false)` to list
/// only live rows explicitly.
#[derive(Debug, Clone, PartialEq)]
pub struct LapFilter {
    /// Restrict to one session.
    pub session_id: Option<i64>,
    /// Session-level track filter.
    pub track: Option<String>,
    /// Session-level car filter.
    pub car: Option<String>,
    /// Exact compound string filter.
    pub compound: Option<String>,
    /// D-12 validity filter.
    pub valid: Option<bool>,
    /// Soft-delete filter (`None` hides deleted rows).
    pub is_deleted: Option<bool>,
    /// Sort order (whitelisted).
    pub order_by: LapOrder,
    /// Page size for server-side paging.
    pub page_size: u32,
    /// Row offset for server-side paging.
    pub offset: u32,
}

impl Default for LapFilter {
    /// No constraints, hides soft-deleted rows, lap-number order, default
    /// page size.
    fn default() -> Self {
        LapFilter {
            session_id: None,
            track: None,
            car: None,
            compound: None,
            valid: None,
            is_deleted: None,
            order_by: LapOrder::default(),
            page_size: DEFAULT_PAGE_SIZE,
            offset: 0,
        }
    }
}

/// Default page size for filtered queries.
const DEFAULT_PAGE_SIZE: u32 = 100;
/// Hard upper bound for one page (protects the archive endpoint, R-01).
const MAX_PAGE_SIZE: u32 = 1_000;
/// Smallest page size the clamp allows.
const MIN_PAGE_SIZE: u32 = 1;

/// Named column indices into every lap SELECT (mapper order; keep in sync
/// with SQL_LAP_COLUMNS).
const COL_ID: usize = 0;
const COL_SESSION_ID: usize = 1;
const COL_LAP_NUMBER: usize = 2;
const COL_LAP_TIME_S: usize = 3;
const COL_FUEL_START_L: usize = 4;
const COL_FUEL_END_L: usize = 5;
const COL_TYRE_AGE: usize = 6;
const COL_COMPOUND: usize = 7;
const COL_WEAR_FL: usize = 8;
const COL_WEAR_FR: usize = 9;
const COL_WEAR_RL: usize = 10;
const COL_WEAR_RR: usize = 11;
const COL_TEMP_FL: usize = 12;
const COL_TEMP_FR: usize = 13;
const COL_TEMP_RL: usize = 14;
const COL_TEMP_RR: usize = 15;
const COL_DAMPER_FL: usize = 16;
const COL_DAMPER_FR: usize = 17;
const COL_DAMPER_RL: usize = 18;
const COL_DAMPER_RR: usize = 19;
const COL_SECTOR_TIMES: usize = 20;
const COL_VALID: usize = 21;
const COL_IS_DELETED: usize = 22;

const SQL_INSERT_LAP: &str = "INSERT INTO laps (session_id, lap_number, lap_time_s, fuel_start_l, fuel_end_l, tyre_age, compound, wear_fl, wear_fr, wear_rl, wear_rr, temp_fl, temp_fr, temp_rl, temp_rr, damper_fl, damper_fr, damper_rl, damper_rr, sector_times, valid, is_deleted) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)";
const SQL_LAP_COLUMNS: &str = "l.id, l.session_id, l.lap_number, l.lap_time_s, l.fuel_start_l, l.fuel_end_l, l.tyre_age, l.compound, l.wear_fl, l.wear_fr, l.wear_rl, l.wear_rr, l.temp_fl, l.temp_fr, l.temp_rl, l.temp_rr, l.damper_fl, l.damper_fr, l.damper_rl, l.damper_rr, l.sector_times, l.valid, l.is_deleted";
const SQL_LAP_FROM: &str = "FROM laps l JOIN sessions s ON s.id = l.session_id";
const SQL_UPDATE_DELETED: &str = "UPDATE laps SET is_deleted = ?1 WHERE id = ?2";

impl Store {
    /// Inserts a batch of laps in ONE transaction (R-07 batching); returns
    /// the generated row ids in input order. Any failing row rolls the whole
    /// batch back, so callers can flush lap + timing data atomically. The
    /// <=1 Hz flush cadence is the detector's responsibility; this method
    /// only guarantees atomicity per call.
    pub fn insert_lap_batch(&self, laps: &[LapRow]) -> AppResult<Vec<i64>> {
        let tx = self
            .conn()
            .unchecked_transaction()
            .map_err(|e| store_error("begin lap batch", e))?;
        let ids: Vec<i64> = {
            let mut stmt = tx
                .prepare(SQL_INSERT_LAP)
                .map_err(|e| store_error("prepare lap insert", e))?;
            let mut ids = Vec::with_capacity(laps.len());
            for lap in laps {
                stmt.execute(params_from_iter(lap_values(lap).iter()))
                    .map_err(|e| store_error("insert lap in batch", e))?;
                ids.push(tx.last_insert_rowid());
            }
            ids
        };
        tx.commit()
            .map_err(|e| store_error("commit lap batch", e))?;
        Ok(ids)
    }

    /// Filtered lap query with server-side paging (LIMIT/OFFSET). See
    /// `LapFilter` for the filter semantics (in particular `is_deleted`).
    pub fn get_filtered_laps(&self, filter: &LapFilter) -> AppResult<Vec<LapRow>> {
        let (where_sql, mut values) = build_where(filter);
        let page_size = filter.page_size.clamp(MIN_PAGE_SIZE, MAX_PAGE_SIZE);
        let sql = format!(
            "SELECT {SQL_LAP_COLUMNS} {SQL_LAP_FROM} WHERE {where_sql} ORDER BY {} LIMIT ? OFFSET ?",
            filter.order_by.clause()
        );
        values.push(Value::Integer(i64::from(page_size)));
        values.push(Value::Integer(i64::from(filter.offset)));
        let mut stmt = self
            .conn()
            .prepare(&sql)
            .map_err(|e| store_error("prepare lap query", e))?;
        let rows = stmt
            .query_map(params_from_iter(values.iter()), row_to_lap)
            .map_err(|e| store_error("run lap query", e))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| store_error("collect lap rows", e))
    }

    /// Row count for the same WHERE as `get_filtered_laps` (paging total,
    /// independent of page size/offset).
    pub fn count_laps(&self, filter: &LapFilter) -> AppResult<u64> {
        let (where_sql, values) = build_where(filter);
        let sql = format!("SELECT COUNT(*) {SQL_LAP_FROM} WHERE {where_sql}");
        let count: i64 = self
            .conn()
            .query_row(&sql, params_from_iter(values.iter()), |row| row.get(0))
            .map_err(|e| store_error("count laps", e))?;
        u64::try_from(count).map_err(|_| AppError::store("negative lap count"))
    }

    /// Soft delete (R-07): hides the lap from default queries without losing
    /// it. `true` when a row changed, `false` for an unknown id.
    pub fn soft_delete_lap(&self, id: i64) -> AppResult<bool> {
        self.set_lap_deleted(id, true)
    }

    /// Restores a soft-deleted lap. `true` when a row changed.
    pub fn restore_lap(&self, id: i64) -> AppResult<bool> {
        self.set_lap_deleted(id, false)
    }

    /// Shared UPDATE behind soft_delete_lap/restore_lap.
    fn set_lap_deleted(&self, id: i64, deleted: bool) -> AppResult<bool> {
        let changed = self
            .conn()
            .execute(SQL_UPDATE_DELETED, params![i64::from(deleted), id])
            .map_err(|e| store_error("update is_deleted", e))?;
        Ok(changed > 0)
    }
}

/// Builds the WHERE fragment and bound values for a filter. The fragment is
/// never empty: `is_deleted` always contributes a predicate.
fn build_where(filter: &LapFilter) -> (String, Vec<Value>) {
    let mut conds: Vec<&'static str> = Vec::new();
    let mut values: Vec<Value> = Vec::new();
    if let Some(session_id) = filter.session_id {
        conds.push("l.session_id = ?");
        values.push(Value::Integer(session_id));
    }
    if let Some(track) = &filter.track {
        conds.push("s.track = ?");
        values.push(Value::Text(track.clone()));
    }
    if let Some(car) = &filter.car {
        conds.push("s.car = ?");
        values.push(Value::Text(car.clone()));
    }
    if let Some(compound) = &filter.compound {
        conds.push("l.compound = ?");
        values.push(Value::Text(compound.clone()));
    }
    if let Some(valid) = filter.valid {
        conds.push("l.valid = ?");
        values.push(Value::Integer(i64::from(valid)));
    }
    match filter.is_deleted {
        Some(deleted) => {
            conds.push("l.is_deleted = ?");
            values.push(Value::Integer(i64::from(deleted)));
        }
        // Archive default view: hide soft-deleted rows (R-07).
        None => conds.push("l.is_deleted = 0"),
    }
    (conds.join(" AND "), values)
}

/// Flattens one row into bound INSERT values (column order = SQL_INSERT_LAP).
fn lap_values(lap: &LapRow) -> Vec<Value> {
    let mut v = vec![
        Value::Integer(lap.session_id),
        Value::Integer(i64::from(lap.lap_number)),
        opt_f64(lap.lap_time_s),
        opt_f64(lap.fuel_start_l),
        opt_f64(lap.fuel_end_l),
        Value::Integer(i64::from(lap.tyre_age_laps)),
        opt_text(&lap.compound),
    ];
    v.extend(lap.wear.iter().map(|&w| Value::Real(w)));
    v.extend(lap.temp.iter().map(|&t| Value::Real(t)));
    v.extend(lap.damper.iter().map(|&d| Value::Real(d)));
    v.push(Value::Text(lap.sector_times_json.clone()));
    v.push(Value::Integer(i64::from(lap.valid)));
    v.push(Value::Integer(i64::from(lap.is_deleted)));
    v
}

/// `Option<f64>` -> REAL/NULL bound value.
fn opt_f64(value: Option<f64>) -> Value {
    value.map_or(Value::Null, Value::Real)
}

/// `Option<String>` -> TEXT/NULL bound value.
fn opt_text(value: &Option<String>) -> Value {
    match value {
        Some(text) => Value::Text(text.clone()),
        None => Value::Null,
    }
}

/// Row mapper using the named `COL_*` indices. The DDL CHECKs keep
/// lap_number/tyre_age >= 0, so the casts are total under that invariant.
fn row_to_lap(row: &rusqlite::Row<'_>) -> rusqlite::Result<LapRow> {
    Ok(LapRow {
        id: row.get(COL_ID)?,
        session_id: row.get(COL_SESSION_ID)?,
        lap_number: row.get::<_, i64>(COL_LAP_NUMBER)? as u32,
        lap_time_s: row.get(COL_LAP_TIME_S)?,
        fuel_start_l: row.get(COL_FUEL_START_L)?,
        fuel_end_l: row.get(COL_FUEL_END_L)?,
        tyre_age_laps: row.get::<_, i64>(COL_TYRE_AGE)? as u32,
        compound: row.get(COL_COMPOUND)?,
        wear: [
            row.get(COL_WEAR_FL)?,
            row.get(COL_WEAR_FR)?,
            row.get(COL_WEAR_RL)?,
            row.get(COL_WEAR_RR)?,
        ],
        temp: [
            row.get(COL_TEMP_FL)?,
            row.get(COL_TEMP_FR)?,
            row.get(COL_TEMP_RL)?,
            row.get(COL_TEMP_RR)?,
        ],
        damper: [
            row.get(COL_DAMPER_FL)?,
            row.get(COL_DAMPER_FR)?,
            row.get(COL_DAMPER_RL)?,
            row.get(COL_DAMPER_RR)?,
        ],
        sector_times_json: row.get(COL_SECTOR_TIMES)?,
        valid: row.get(COL_VALID)?,
        is_deleted: row.get(COL_IS_DELETED)?,
    })
}

/// D-11 row -> D-01/D-02 fit input. Missing time/fuel map to 0.0; the
/// detector never marks such laps valid (D-12), so the fit filters upstream.
pub fn lap_input_from_row(row: &LapRow) -> LapInput {
    LapInput {
        lap_time_s: row.lap_time_s.unwrap_or(0.0),
        fuel_start_l: row.fuel_start_l.unwrap_or(0.0),
        tyre_age_laps: row.tyre_age_laps as usize,
        valid: row.valid,
    }
}

/// Bulk variant of `lap_input_from_row`.
pub fn lap_inputs(rows: &[LapRow]) -> Vec<LapInput> {
    rows.iter().map(lap_input_from_row).collect()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::sectors::SectorTimes;
    use crate::domain::types::SessionType;
    use crate::store::test_support::{remove_db_files, temp_db_path};

    /// Laps seeded in session A by `seeded_store`.
    const SEED_LAPS_A: usize = 4;
    /// Laps seeded in session B by `seeded_store`.
    const SEED_LAPS_B: usize = 1;
    /// Micro-sector sample count in fixture JSON (contract note D-11).
    const FIXTURE_MICRO_SECTORS: usize = 24;
    /// Session id used to trigger an FK violation (never inserted).
    const MISSING_SESSION_ID: i64 = 999_999;
    /// Lap id used to probe delete/restore on a missing row.
    const MISSING_LAP_ID: i64 = 4_242_424;
    /// Page size used in the paging assertions.
    const PAGE_SIZE: u32 = 2;

    /// Fixture lap whose sector_times JSON is serialized from the real
    /// `SectorTimes` type (contract: JSON TEXT column, D-11).
    fn fixture_lap(
        session_id: i64,
        lap_number: u32,
        lap_time_s: f64,
        compound: &str,
        valid: bool,
    ) -> LapRow {
        let sectors = SectorTimes {
            s1: 30.0 + f64::from(lap_number),
            s2: 31.0,
            s3: 32.0,
            ms: Some(vec![8.5; FIXTURE_MICRO_SECTORS]),
            speed: None,
        };
        LapRow {
            id: 0, // ignored on insert
            session_id,
            lap_number,
            lap_time_s: Some(lap_time_s),
            fuel_start_l: Some(50.0),
            fuel_end_l: Some(47.0),
            tyre_age_laps: lap_number,
            compound: Some(compound.to_string()),
            wear: [1.0, 0.99, 0.98, 0.97],
            temp: [90.0, 91.0, 92.0, 93.0],
            damper: [1.0, 1.1, 1.2, 1.3],
            sector_times_json: serde_json::to_string(&sectors).unwrap(),
            valid,
            is_deleted: false,
        }
    }

    /// Two sessions (A: Sebring / Porsche 963; B: Spa / Ferrari 499P) plus
    /// 4 laps in A and 1 in B. Returns (store, path, session ids).
    fn seeded_store() -> (Store, std::path::PathBuf, i64, i64) {
        let path = temp_db_path("laps_seeded");
        let store = Store::open(&path).unwrap();
        let session_a = store
            .insert_session("Sebring", "Porsche 963", SessionType::Practice, 1_000, None)
            .unwrap()
            .id;
        let session_b = store
            .insert_session("Spa", "Ferrari 499P", SessionType::Qualifying, 2_000, None)
            .unwrap()
            .id;
        let batch = vec![
            fixture_lap(session_a, 1, 95.0, "Medium", true),
            fixture_lap(session_a, 2, 93.5, "Soft", true),
            fixture_lap(session_a, 3, 88.0, "Medium", false),
            fixture_lap(session_a, 4, 101.0, "Wet", true),
            fixture_lap(session_b, 1, 96.0, "Medium", true),
        ];
        store.insert_lap_batch(&batch).unwrap();
        (store, path, session_a, session_b)
    }

    /// Ends a test: closes the connection and removes db + sidecar files.
    fn shutdown(store: Store, path: &std::path::Path) {
        drop(store);
        remove_db_files(path);
    }

    /// Batched insert returns one id per row and persists exactly that
    /// rowcount; one bad row (FK violation) rolls the WHOLE transaction
    /// back, so the good row ahead of it never leaks through.
    #[test]
    fn lap_batch_is_one_transaction_and_rolls_back_atomically() {
        let path = temp_db_path("laps_batch");
        let store = Store::open(&path).unwrap();
        let session = store
            .insert_session("Sebring", "Porsche 963", SessionType::Race, 1_000, None)
            .unwrap()
            .id;

        let batch = vec![
            fixture_lap(session, 1, 95.0, "Medium", true),
            fixture_lap(session, 2, 94.0, "Medium", true),
            fixture_lap(session, 3, 93.0, "Soft", true),
        ];
        let ids = store.insert_lap_batch(&batch).unwrap();
        assert_eq!(ids.len(), batch.len(), "one id per inserted row");
        let filter = LapFilter {
            session_id: Some(session),
            ..LapFilter::default()
        };
        assert_eq!(store.count_laps(&filter).unwrap(), batch.len() as u64);
        let stored = store.get_filtered_laps(&filter).unwrap();
        assert_eq!(stored.len(), batch.len());
        assert_eq!(stored.iter().map(|l| l.id).collect::<Vec<_>>(), ids);

        // Atomicity: [good, FK-bad] must leave the batch count untouched.
        let mixed = vec![
            fixture_lap(session, 4, 92.0, "Soft", true),
            fixture_lap(MISSING_SESSION_ID, 5, 91.0, "Soft", true),
        ];
        assert!(
            store.insert_lap_batch(&mixed).is_err(),
            "FK violation must fail the batch"
        );
        assert_eq!(store.count_laps(&filter).unwrap(), batch.len() as u64);

        shutdown(store, &path);
    }

    /// Every filter axis (session/track/car/compound/valid), both sort
    /// orders and paging return exactly the requested subsets.
    #[test]
    fn filtered_queries_return_requested_subsets() {
        let (store, path, session_a, _session_b) = seeded_store();

        // By session.
        let by_session = LapFilter {
            session_id: Some(session_a),
            ..LapFilter::default()
        };
        assert_eq!(store.count_laps(&by_session).unwrap(), SEED_LAPS_A as u64);
        assert_eq!(
            store.get_filtered_laps(&by_session).unwrap().len(),
            SEED_LAPS_A
        );

        // Session-level car filter.
        let by_ferrari = LapFilter {
            car: Some("Ferrari 499P".to_string()),
            ..LapFilter::default()
        };
        assert_eq!(
            store.get_filtered_laps(&by_ferrari).unwrap().len(),
            SEED_LAPS_B
        );

        // Lap-level compound filter spans sessions.
        let by_compound = LapFilter {
            compound: Some("Medium".to_string()),
            ..LapFilter::default()
        };
        let medium = store.get_filtered_laps(&by_compound).unwrap();
        assert_eq!(medium.len(), 3);
        assert!(medium
            .iter()
            .all(|l| l.compound.as_deref() == Some("Medium")));

        // Validity filter: only the flagged-invalid fixture lap.
        let by_invalid = LapFilter {
            valid: Some(false),
            ..LapFilter::default()
        };
        let invalid = store.get_filtered_laps(&by_invalid).unwrap();
        assert_eq!(invalid.len(), 1);
        assert!(!invalid[0].valid);
        assert_eq!(invalid[0].lap_number, 3);

        // Combined filters intersect: session A has exactly one Medium valid
        // lap (lap 3 is Medium but invalid, lap 4 is Wet).
        let combined = LapFilter {
            session_id: Some(session_a),
            compound: Some("Medium".to_string()),
            valid: Some(true),
            ..LapFilter::default()
        };
        assert_eq!(store.get_filtered_laps(&combined).unwrap().len(), 1);

        // Track filter hits the session track.
        let by_track = LapFilter {
            track: Some("Spa".to_string()),
            ..LapFilter::default()
        };
        assert_eq!(
            store.get_filtered_laps(&by_track).unwrap().len(),
            SEED_LAPS_B
        );

        // Order by lap time ascending: 88.0, 93.5, 95.0, 96.0, 101.0.
        let by_time = LapFilter {
            order_by: LapOrder::LapTimeAsc,
            ..LapFilter::default()
        };
        let times: Vec<f64> = store
            .get_filtered_laps(&by_time)
            .unwrap()
            .into_iter()
            .map(|l| l.lap_time_s.unwrap_or(0.0))
            .collect();
        assert_eq!(times, [88.0, 93.5, 95.0, 96.0, 101.0]);

        // Order by lap number descending puts lap 4 first.
        let by_number_desc = LapFilter {
            order_by: LapOrder::LapNumberDesc,
            ..LapFilter::default()
        };
        let numbered = store.get_filtered_laps(&by_number_desc).unwrap();
        assert_eq!(numbered[0].lap_number, 4);

        // Paging: fixed window over the whole archive, total stays 5.
        let page_one = LapFilter {
            page_size: PAGE_SIZE,
            offset: 0,
            ..LapFilter::default()
        };
        let page_two = LapFilter {
            page_size: PAGE_SIZE,
            offset: PAGE_SIZE,
            ..LapFilter::default()
        };
        let total = store.count_laps(&page_one).unwrap();
        assert_eq!(total, (SEED_LAPS_A + SEED_LAPS_B) as u64);
        let first = store.get_filtered_laps(&page_one).unwrap();
        let second = store.get_filtered_laps(&page_two).unwrap();
        assert_eq!(first.len(), PAGE_SIZE as usize);
        assert_eq!(second.len(), PAGE_SIZE as usize);
        assert!(
            first[0].id != second[0].id && first[1].id != second[1].id,
            "pages must not overlap"
        );

        shutdown(store, &path);
    }

    /// Soft delete hides a lap from the default (is_deleted = None) query,
    /// lists it under Some(true), and restore brings it back. Unknown ids
    /// report `false`.
    #[test]
    fn soft_delete_hides_and_restore_brings_back() {
        let path = temp_db_path("laps_soft_delete");
        let store = Store::open(&path).unwrap();
        let session = store
            .insert_session("Sebring", "Porsche 963", SessionType::Race, 1_000, None)
            .unwrap()
            .id;
        let batch = vec![
            fixture_lap(session, 1, 95.0, "Medium", true),
            fixture_lap(session, 2, 94.0, "Soft", true),
        ];
        let ids = store.insert_lap_batch(&batch).unwrap();

        let default_filter = LapFilter::default();
        assert_eq!(store.count_laps(&default_filter).unwrap(), 2);

        assert!(store.soft_delete_lap(ids[0]).unwrap());
        assert_eq!(
            store.count_laps(&default_filter).unwrap(),
            1,
            "deleted lap must hide from the default query"
        );

        let deleted_only = LapFilter {
            is_deleted: Some(true),
            ..LapFilter::default()
        };
        let deleted = store.get_filtered_laps(&deleted_only).unwrap();
        assert_eq!(deleted.len(), 1);
        assert_eq!(deleted[0].id, ids[0]);
        assert!(deleted[0].is_deleted);

        // Explicit Some(false) behaves like the default view.
        let live_only = LapFilter {
            is_deleted: Some(false),
            ..LapFilter::default()
        };
        assert_eq!(store.count_laps(&live_only).unwrap(), 1);

        // Restore puts the row back into the default view, flag cleared.
        assert!(store.restore_lap(ids[0]).unwrap());
        let restored = store.get_filtered_laps(&default_filter).unwrap();
        assert_eq!(restored.len(), 2);
        assert!(restored.iter().all(|l| !l.is_deleted));

        // Unknown ids change nothing.
        assert!(!store.soft_delete_lap(MISSING_LAP_ID).unwrap());
        assert!(!store.restore_lap(MISSING_LAP_ID).unwrap());

        shutdown(store, &path);
    }

    /// Rows map to the D-01 fit input with the documented fallbacks, and the
    /// sector_times JSON round-trips untouched through the TEXT column.
    #[test]
    fn lap_rows_map_to_fit_inputs_with_json_roundtrip() {
        let path = temp_db_path("laps_mapping");
        let store = Store::open(&path).unwrap();
        let session = store
            .insert_session("Sebring", "Porsche 963", SessionType::Practice, 1_000, None)
            .unwrap()
            .id;

        let mut row = fixture_lap(session, 7, 96.5, "Medium", true);
        row.lap_time_s = None; // missing time maps to 0.0 in the fit input
        row.fuel_start_l = Some(42.5);
        let ids = store.insert_lap_batch(&[row]).unwrap();
        assert_eq!(ids.len(), 1);

        let stored = store
            .get_filtered_laps(&LapFilter {
                session_id: Some(session),
                ..LapFilter::default()
            })
            .unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].id, ids[0]);
        assert_eq!(stored[0].lap_number, 7);
        assert_eq!(stored[0].wear, [1.0, 0.99, 0.98, 0.97]);
        assert_eq!(stored[0].temp, [90.0, 91.0, 92.0, 93.0]);
        assert_eq!(stored[0].damper, [1.0, 1.1, 1.2, 1.3]);

        let input = lap_input_from_row(&stored[0]);
        assert_eq!(input.lap_time_s, 0.0);
        assert_eq!(input.fuel_start_l, 42.5);
        assert_eq!(input.tyre_age_laps, 7);
        assert!(input.valid);
        assert_eq!(lap_inputs(&stored).len(), 1);

        // D-11 contract note: micro-sector arrays survive the JSON column.
        let sectors: SectorTimes = serde_json::from_str(&stored[0].sector_times_json).unwrap();
        assert_eq!(
            sectors.ms.as_ref().map(Vec::len),
            Some(FIXTURE_MICRO_SECTORS)
        );
        assert_eq!(sectors.s1, 37.0); // 30.0 + lap_number 7

        shutdown(store, &path);
    }
}
