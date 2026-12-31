// src/web/pages/mod.rs
//! Dashboard pages (server-rendered). One module per route; shared session
//! data assembly lives here so every page sees the same LapRecord mapping.

pub mod archive;
pub mod compare;
pub mod handling;
pub mod overview;
pub mod sessions;
pub mod settings;
pub mod strategy;
pub mod weather;

use std::collections::HashMap;

use crate::domain::sectors::LapRecord;
use crate::domain::types::SessionType;
use crate::error::{AppError, AppResult};
use crate::store::{LapRow, PitStopRow, SessionRow, Store};

/// Everything a page needs about the selected session.
pub(crate) struct SessionCtx {
    /// The selected (or newest) session.
    pub session: SessionRow,
    /// All sessions, newest first (for the picker).
    pub sessions: Vec<SessionRow>,
    /// Live laps of the selected session in lap order, mapped to records.
    pub laps: Vec<LapRecord>,
    /// Pit stops recorded for the session.
    pub stops: Vec<PitStopRow>,
}

/// Parses a `?session=<uuid>` override; falls back to the newest session.
pub(crate) fn load_session_ctx(store: &Store, uuid: Option<&str>) -> AppResult<SessionCtx> {
    let sessions = store.list_sessions(u32::MAX)?;
    let session = match uuid {
        Some(uuid) => store
            .get_session_by_uuid(uuid)?
            .ok_or_else(|| AppError::store(format!("unknown session uuid: {uuid}")))?,
        None => sessions
            .first()
            .cloned()
            .ok_or_else(|| AppError::store("store has no sessions yet"))?,
    };

    let rows = crate::web::state::live_laps(store, session.id)?;
    let stops = store.list_pit_stops(session.id)?;
    let laps = rows_to_records(&session, &rows, &stops);

    Ok(SessionCtx {
        session,
        sessions,
        laps,
        stops,
    })
}

/// Maps store rows to the analysis-side `LapRecord` (car/track from the
/// session, pit flags and stint numbers derived from the recorded stops).
pub(crate) fn rows_to_records(
    session: &SessionRow,
    rows: &[LapRow],
    stops: &[PitStopRow],
) -> Vec<LapRecord> {
    let mut stint: u32 = 1;
    let mut prev_was_pit_in = false;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let stop_at_lap = stops.iter().find(|s| s.lap == row.lap_number);
        let is_pit_in = stop_at_lap.is_some();
        let is_pit_out = prev_was_pit_in;
        if is_pit_in {
            stint += 1;
        }
        prev_was_pit_in = is_pit_in;
        let sector_times: crate::domain::sectors::SectorTimes =
            serde_json::from_str(&row.sector_times_json).unwrap_or_default();

        out.push(LapRecord {
            session_id: Some(session.id),
            car: session.car.clone(),
            track: session.track.clone(),
            lap_number: row.lap_number,
            lap_time_s: row.lap_time_s,
            valid: row.valid,
            is_deleted: row.is_deleted,
            fuel_start_l: row.fuel_start_l,
            fuel_end_l: row.fuel_end_l,
            fuel_used_l: match (row.fuel_start_l, row.fuel_end_l) {
                (Some(a), Some(b)) => Some(a - b),
                _ => None,
            },
            tyre_age: row.tyre_age_laps,
            compound: row.compound.clone(),
            wear: row.wear,
            temp: row.temp,
            damper: row.damper,
            sector_times,
            stint_number: Some(stint),
            is_pit_in_lap: is_pit_in,
            is_pit_out_lap: is_pit_out,
            anomaly_flag: false,
            anomaly_reason: None,
            weather_state: None,
            track_temp: None,
            rain_intensity: None,
            pit_loss_seconds: stop_at_lap.map(|s| s.loss_s),
            pit_entry_speed_kmh: None,
            pit_stationary_time_s: stop_at_lap.map(|s| s.duration_s),
            wear_start_fl: None,
            wear_end_fl: None,
        });
    }
    out
}

/// Query-string helpers (pages take `Query<HashMap<String, String>>`).
pub(crate) fn query_str(query: &HashMap<String, String>, key: &str) -> Option<String> {
    query.get(key).filter(|v| !v.is_empty()).cloned()
}

/// Parses a paging size, clamped to the archive bounds (R-01 guard).
pub(crate) fn page_size_from(query: &HashMap<String, String>) -> u32 {
    query_str(query, "page_size")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(DEFAULT_PAGE_SIZE)
        .clamp(1, MAX_PAGE_SIZE)
}

/// Default archive page size.
pub(crate) const DEFAULT_PAGE_SIZE: u32 = 25;
/// Hard page cap for one request.
pub(crate) const MAX_PAGE_SIZE: u32 = 100;

/// Parses a zero-based page number, defaulting to 0.
pub(crate) fn page_from(query: &HashMap<String, String>) -> u32 {
    query_str(query, "page")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(0)
}

/// Session `<option>` markup for the pickers (uuid labels kept short).
pub(crate) fn session_options(ctx: &SessionCtx) -> String {
    let mut out = String::new();
    for session in &ctx.sessions {
        let selected = if session.id == ctx.session.id {
            " selected"
        } else {
            ""
        };
        let label = format!(
            "{} · {} · {}",
            crate::web::render::session_type_label(session.session_type),
            session.track,
            crate::web::render::fmt_dt(session.started_at)
        );
        out.push_str(&format!(
            "<option value=\"{}\"{selected}>{}</option>",
            crate::web::render::esc(&session.uuid),
            crate::web::render::esc(&label),
        ));
    }
    out
}

/// Session-type StateChip-ish label chip.
pub(crate) fn session_chip(session_type: SessionType) -> String {
    crate::web::render::label_chip(
        crate::web::render::session_type_label(session_type),
        crate::web::render::session_type_class(session_type),
    )
}

/// Mean fuel consumption (L/lap) over laps carrying both fuel samples.
pub(crate) fn mean_consumption(laps: &[LapRecord]) -> f64 {
    let mut burn: Vec<f64> = Vec::new();
    for lap in laps {
        if let (Some(a), Some(b)) = (lap.fuel_start_l, lap.fuel_end_l) {
            if a > b {
                burn.push(a - b);
            }
        }
    }
    if burn.is_empty() {
        crate::domain::types::DEFAULT_CONSUMPTION_L_PER_LAP
    } else {
        burn.iter().sum::<f64>() / burn.len() as f64
    }
}

/// D-01 fit inputs derived from stored lap records (same fallbacks as
/// `store::lap_input_from_row`).
pub(crate) fn fit_inputs(laps: &[LapRecord]) -> Vec<crate::domain::types::LapInput> {
    laps.iter()
        .map(|lap| crate::domain::types::LapInput {
            lap_time_s: lap.lap_time_s.unwrap_or(0.0),
            fuel_start_l: lap.fuel_start_l.unwrap_or(0.0),
            tyre_age_laps: lap.tyre_age as usize,
            valid: lap.valid,
        })
        .collect()
}
