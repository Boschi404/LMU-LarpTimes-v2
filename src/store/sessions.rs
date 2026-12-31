// src/store/sessions.rs
//! D-11 `sessions`: insert (UUID id), fetch by UUID, newest-first list.
//!
//! UUID scheme (no new crates, per task contract): a process-monotonic
//! 64-bit counter, rotated and XOR-ed with the wall-clock nanos, is expanded
//! through SplitMix64 into two 64-bit halves; the v4 version nibble and the
//! RFC-4122 variant bits are stamped in afterwards. Uniqueness within a
//! process is guaranteed by the counter folded into the seed; across
//! processes it rests on wall-clock entropy. This is a uniqueness token,
//! NOT a cryptographic identifier.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, OptionalExtension};

use crate::domain::types::SessionType;
use crate::error::AppResult;
use crate::store::{store_error, Store};

/// One `sessions` row (D-11). `started_at`/`ended_at` are epoch milliseconds.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionRow {
    /// Row id assigned by SQLite.
    pub id: i64,
    /// UUIDv4-shaped identifier (see the module docs for the scheme).
    pub uuid: String,
    /// Track display name.
    pub track: String,
    /// Car display name.
    pub car: String,
    /// Session kind (v1 wire strings "practice"/"qualifying"/"race").
    pub session_type: SessionType,
    /// Session start, epoch milliseconds.
    pub started_at: i64,
    /// Session end, epoch milliseconds; `None` while the session is open.
    pub ended_at: Option<i64>,
}

/// Named column indices into every `sessions` SELECT (mapper order).
const COL_ID: usize = 0;
const COL_UUID: usize = 1;
const COL_TRACK: usize = 2;
const COL_CAR: usize = 3;
const COL_TYPE: usize = 4;
const COL_STARTED_AT: usize = 5;
const COL_ENDED_AT: usize = 6;

/// SplitMix64 finalizer: golden-ratio increment (no external crates, R-06).
const SPLITMIX_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;
/// SplitMix64 first multiplier.
const SPLITMIX_MUL_A: u64 = 0xBF58_476D_1CE4_E5B9;
/// SplitMix64 second multiplier.
const SPLITMIX_MUL_B: u64 = 0x94D0_49BB_1331_11EB;
/// UUID v4 version nibble (0100), stamped at bits 48..52 of the first half.
const UUID_V4_VERSION_SET: u64 = 0x0000_0000_0000_4000;
/// Mask clearing the version nibble before stamping it.
const UUID_V4_VERSION_CLEAR: u64 = 0xFFFF_FFFF_FFFF_0FFF;
/// RFC-4122 variant (10), stamped at the top two bits of the second half.
const UUID_V4_VARIANT_SET: u64 = 0x8000_0000_0000_0000;
/// Mask clearing the variant bits before stamping them.
const UUID_V4_VARIANT_CLEAR: u64 = 0x3FFF_FFFF_FFFF_FFFF;

/// Process-monotonic counter mixed into every generated UUID seed.
static UUID_COUNTER: AtomicU64 = AtomicU64::new(0);

const SQL_INSERT_SESSION: &str = "INSERT INTO sessions (uuid, track, car, type, started_at, ended_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)";
const SQL_GET_SESSION_BY_UUID: &str =
    "SELECT id, uuid, track, car, type, started_at, ended_at FROM sessions WHERE uuid = ?1";
const SQL_LIST_SESSIONS: &str = "SELECT id, uuid, track, car, type, started_at, ended_at FROM sessions ORDER BY started_at DESC, id DESC LIMIT ?1";

impl Store {
    /// Inserts one session with a freshly generated UUID and returns the row.
    pub fn insert_session(
        &self,
        track: &str,
        car: &str,
        session_type: SessionType,
        started_at: i64,
        ended_at: Option<i64>,
    ) -> AppResult<SessionRow> {
        let uuid = new_session_uuid();
        self.conn()
            .execute(
                SQL_INSERT_SESSION,
                params![
                    uuid,
                    track,
                    car,
                    session_type.as_str(),
                    started_at,
                    ended_at
                ],
            )
            .map_err(|e| store_error("insert session", e))?;
        Ok(SessionRow {
            id: self.conn().last_insert_rowid(),
            uuid,
            track: track.to_string(),
            car: car.to_string(),
            session_type,
            started_at,
            ended_at,
        })
    }

    /// Fetches one session by its UUID; `None` when the id is unknown.
    pub fn get_session_by_uuid(&self, uuid: &str) -> AppResult<Option<SessionRow>> {
        self.conn()
            .query_row(SQL_GET_SESSION_BY_UUID, params![uuid], row_to_session)
            .optional()
            .map_err(|e| store_error("get session by uuid", e))
    }

    /// Newest sessions first (started_at DESC, id tiebreak), capped at
    /// `limit` rows.
    pub fn list_sessions(&self, limit: u32) -> AppResult<Vec<SessionRow>> {
        let mut stmt = self
            .conn()
            .prepare(SQL_LIST_SESSIONS)
            .map_err(|e| store_error("prepare session list", e))?;
        let rows = stmt
            .query_map(params![limit], row_to_session)
            .map_err(|e| store_error("list sessions", e))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| store_error("collect session rows", e))
    }
}

/// Parses the stored wire string; unknown values fall back to Practice
/// (v1 parity; the DDL CHECK keeps the stored set to the three wire values).
fn parse_session_type(raw: &str) -> SessionType {
    match raw {
        "practice" => SessionType::Practice,
        "qualifying" => SessionType::Qualifying,
        "race" => SessionType::Race,
        _ => SessionType::Practice,
    }
}

/// Row mapper using the named `COL_*` indices.
fn row_to_session(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionRow> {
    Ok(SessionRow {
        id: row.get(COL_ID)?,
        uuid: row.get(COL_UUID)?,
        track: row.get(COL_TRACK)?,
        car: row.get(COL_CAR)?,
        session_type: parse_session_type(&row.get::<_, String>(COL_TYPE)?),
        started_at: row.get(COL_STARTED_AT)?,
        ended_at: row.get(COL_ENDED_AT)?,
    })
}

/// Generates a UUIDv4-shaped identifier (see the module docs for the scheme).
fn new_session_uuid() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let counter = UUID_COUNTER.fetch_add(1, Ordering::Relaxed).rotate_left(32);
    let mut state = nanos ^ counter;
    let hi = splitmix64(&mut state);
    let lo = splitmix64(&mut state);
    let hi = (hi & UUID_V4_VERSION_CLEAR) | UUID_V4_VERSION_SET;
    let lo = (lo & UUID_V4_VARIANT_CLEAR) | UUID_V4_VARIANT_SET;
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        hi >> 32,
        (hi >> 16) & 0xFFFF,
        hi & 0xFFFF,
        lo >> 48,
        lo & 0xF_FFFF_FFFF
    )
}

/// SplitMix64 finalizer: mixes one 64-bit state word forward.
fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(SPLITMIX_GAMMA);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(SPLITMIX_MUL_A);
    z = (z ^ (z >> 27)).wrapping_mul(SPLITMIX_MUL_B);
    z ^ (z >> 31)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::test_support::{remove_db_files, temp_db_path};

    /// Canonical string form of a UUID is 36 chars long.
    const UUID_LEN: usize = 36;
    /// Hyphen positions in the canonical 8-4-4-4-12 layout.
    const UUID_HYPHEN_POSITIONS: [usize; 4] = [8, 13, 18, 23];
    /// Index of the version nibble in the canonical string.
    const UUID_VERSION_INDEX: usize = 14;
    /// Index of the variant nibble in the canonical string.
    const UUID_VARIANT_INDEX: usize = 19;
    /// Valid RFC-4122 variant characters at the variant index.
    const UUID_VARIANT_CHARS: &str = "89ab";

    /// Asserts the canonical v4 shape: layout, lowercase hex, version,
    /// variant.
    fn assert_v4_shaped(uuid: &str) {
        assert_eq!(uuid.len(), UUID_LEN);
        let chars: Vec<char> = uuid.chars().collect();
        for (i, c) in chars.iter().enumerate() {
            if UUID_HYPHEN_POSITIONS.contains(&i) {
                assert_eq!(*c, '-', "expected hyphen at index {i}");
            } else {
                assert!(c.is_ascii_hexdigit(), "non-hex at index {i}: {c}");
                assert!(!c.is_uppercase(), "uppercase hex at index {i}: {c}");
            }
        }
        assert_eq!(chars[UUID_VERSION_INDEX], '4', "version nibble must be 4");
        assert!(
            UUID_VARIANT_CHARS.contains(chars[UUID_VARIANT_INDEX]),
            "variant nibble must be one of {UUID_VARIANT_CHARS}"
        );
    }

    /// Every generated UUID has the v4 shape and the counter makes them
    /// distinct even within the same nanosecond.
    #[test]
    fn generated_uuids_are_v4_shaped_and_distinct() {
        let a = new_session_uuid();
        let b = new_session_uuid();
        let c = new_session_uuid();
        assert_v4_shaped(&a);
        assert_v4_shaped(&b);
        assert_v4_shaped(&c);
        assert_ne!(a, b);
        assert_ne!(b, c);
    }

    /// Insert -> fetch by UUID round-trips every field; unknown UUIDs give
    /// `None` (no panic, no error).
    #[test]
    fn insert_get_roundtrip_and_missing_uuid_is_none() {
        let path = temp_db_path("sessions_roundtrip");
        let store = Store::open(&path).unwrap();
        let inserted = store
            .insert_session(
                "Sebring",
                "Porsche 963",
                SessionType::Race,
                1_700_000_000_000,
                Some(1_700_003_600_000),
            )
            .unwrap();
        assert_v4_shaped(&inserted.uuid);

        let fetched = store
            .get_session_by_uuid(&inserted.uuid)
            .unwrap()
            .expect("inserted row must exist");
        assert_eq!(fetched, inserted);
        assert!(store.get_session_by_uuid("no-such-uuid").unwrap().is_none());

        drop(store);
        remove_db_files(&path);
    }

    /// Three sessions list newest-first; the limit caps the result; limit 0
    /// yields nothing.
    #[test]
    fn list_sessions_orders_newest_first_and_limits() {
        let path = temp_db_path("sessions_list");
        let store = Store::open(&path).unwrap();
        let s1 = store
            .insert_session("Sebring", "Porsche 963", SessionType::Practice, 1_000, None)
            .unwrap();
        let s2 = store
            .insert_session("Spa", "Ferrari 499P", SessionType::Qualifying, 2_000, None)
            .unwrap();
        let s3 = store
            .insert_session("Le Mans", "Cadillac V-LMDh", SessionType::Race, 3_000, None)
            .unwrap();

        let all = store.list_sessions(10).unwrap();
        assert_eq!(
            all,
            [s3.clone(), s2.clone(), s1.clone()],
            "must be ordered by started_at DESC"
        );
        let limited = store.list_sessions(2).unwrap();
        assert_eq!(limited, [s3, s2]);
        assert!(store.list_sessions(0).unwrap().is_empty());

        drop(store);
        remove_db_files(&path);
    }
}
