// src/web/seed.rs
//! First-run demo seeding (web wave decision, documented).
//!
//! The store is seeded with a coherent three-session set built from the
//! deterministic synthetic race generator (`telemetry::synthetic`), so every
//! page has real data to render:
//!
//! - Practice  24 laps (1 pit stop, 2 laps pre-soft-deleted so the archive
//!   restore flow has something to restore),
//! - Qualifying 8 laps (no stops),
//! - Race      60 laps (2 planned stops, mixed weather drift) — the "coherent
//!   60-lap session set" the web task asks for; it is the newest session so
//!   the Overview defaults to it.
//!
//! The generator emits no sector times, so this module derives a coherent
//! 24-micro-sector split per lap (fixed weighting profile + deterministic
//! per-lap jitter, renormalised to the lap time). Sector totals are the sums
//! of those micro-sectors, so S1/S2/S3 and the micro array always agree.
//! Everything is seeded from fixed constants: same DB state on every machine.

use crate::domain::sectors::SectorTimes;
use crate::domain::types::SessionType;
use crate::error::{AppError, AppResult};
use crate::store::{LapRow, Store};
use crate::telemetry::synthetic::{
    SyntheticConfig, SyntheticRace, WeatherMode, DEFAULT_CAR, DEFAULT_START_EPOCH_MS, DEFAULT_TRACK,
};

/// Micro-sectors per lap (matches the generic track map and the Arena default).
const MICRO_SECTORS: usize = 24;
/// Micro-sector index at which sector 2 / sector 3 start.
const SECTOR_SPLITS: [usize; 2] = [8, 16];
/// Base weighting profile per micro-sector (straight-heavy Sarthe-ish shape).
const MICRO_PROFILE_BASE: f64 = 0.8;
/// Profile modulation amplitude (adds corner/straight variety, sums stable).
const MICRO_PROFILE_AMPLITUDE: f64 = 0.45;
/// Deterministic per-lap micro jitter amplitude (fraction of the weight).
const MICRO_JITTER: f64 = 0.06;
/// Practice laps soft-deleted at seed time (restore-flow demo, documented).
const PRACTICE_DELETED_LAPS: [u32; 2] = [3, 17];
/// Laps in the seeded race session (the "coherent 60-lap set").
const RACE_LAPS: u32 = 60;
/// Laps in the seeded practice session.
const PRACTICE_LAPS: u32 = 24;
/// Laps in the seeded qualifying session.
const QUALIFYING_LAPS: u32 = 8;
/// Stint length of the seeded race (60 laps / 20 => 2 stops).
const RACE_STINT_LAPS: u32 = 20;
/// Stint length of the seeded practice (1 stop).
const PRACTICE_STINT_LAPS: u32 = 12;
/// Stint length of the seeded qualifying (no stop inside 8 laps).
const QUALIFYING_STINT_LAPS: u32 = 30;
/// Hour offsets (ms) so the race is the newest session (list is newest-first).
const SESSION_GAP_MS: i64 = 3_600_000;

/// What one seed pass wrote (reported by `/api/seed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeedReport {
    /// Sessions inserted.
    pub sessions: usize,
    /// Laps inserted.
    pub laps: usize,
    /// Pit stops inserted.
    pub stops: usize,
}

/// Seeds the demo when the store is empty; `true` when it seeded now.
pub fn ensure_seeded(store: &Store) -> AppResult<bool> {
    let live = store.count_laps(&crate::store::LapFilter::default())?;
    if live > 0 {
        return Ok(false);
    }
    seed_demo(store)?;
    Ok(true)
}

/// Seeds the three demo sessions. Refuses to run on a non-empty store so the
/// route can never duplicate a dataset by accident.
pub fn seed_demo(store: &Store) -> AppResult<SeedReport> {
    let live = store.count_laps(&crate::store::LapFilter::default())?;
    if live > 0 {
        return Err(AppError::store(
            "seed refused: store is not empty (demo seed only fills an empty store)",
        ));
    }

    let mut report = SeedReport {
        sessions: 0,
        laps: 0,
        stops: 0,
    };

    // Oldest first; the race is inserted last so it is the newest session.
    let practice = seed_one(
        store,
        SyntheticConfig {
            seed: 42,
            total_laps: PRACTICE_LAPS,
            stint_laps: PRACTICE_STINT_LAPS,
            weather: WeatherMode::Dry,
            ..SyntheticConfig::default()
        },
        SessionType::Practice,
        i64::try_from(DEFAULT_START_EPOCH_MS)
            .map_err(|_| AppError::store("seed epoch overflow"))?,
        true,
    )?;
    let qualifying = seed_one(
        store,
        SyntheticConfig {
            seed: 777,
            total_laps: QUALIFYING_LAPS,
            stint_laps: QUALIFYING_STINT_LAPS,
            pace_s: 210.0,
            weather: WeatherMode::Dry,
            ..SyntheticConfig::default()
        },
        SessionType::Qualifying,
        i64::try_from(DEFAULT_START_EPOCH_MS)
            .map_err(|_| AppError::store("seed epoch overflow"))?
            + SESSION_GAP_MS,
        false,
    )?;
    let race = seed_one(
        store,
        SyntheticConfig {
            seed: crate::telemetry::synthetic::DEFAULT_SEED,
            total_laps: RACE_LAPS,
            stint_laps: RACE_STINT_LAPS,
            weather: WeatherMode::Mixed,
            ..SyntheticConfig::default()
        },
        SessionType::Race,
        i64::try_from(DEFAULT_START_EPOCH_MS)
            .map_err(|_| AppError::store("seed epoch overflow"))?
            + 2 * SESSION_GAP_MS,
        false,
    )?;

    for seeded in [practice, qualifying, race] {
        report.sessions += 1;
        report.laps += seeded.lap_count;
        report.stops += seeded.stop_count;
    }
    Ok(report)
}

/// Outcome of seeding one session (private bookkeeping).
struct SeededSession {
    lap_count: usize,
    stop_count: usize,
}

/// Seeds one synthetic session (laps + pit stops + optional deleted laps).
fn seed_one(
    store: &Store,
    config: SyntheticConfig,
    session_type: SessionType,
    started_at: i64,
    with_deleted_laps: bool,
) -> AppResult<SeededSession> {
    // Track/car are copied before the config moves into the race generator.
    let track = config.track.clone();
    let car = config.car.clone();
    let total_laps = config.total_laps;

    let mut race = SyntheticRace::new(config);
    let simulated = race.take(total_laps);
    let mut total_ms: i64 = 0;
    for lap in &simulated {
        total_ms += (lap.lap_time_s * 1000.0).round() as i64;
    }

    let session = store.insert_session(
        &track,
        &car,
        session_type,
        started_at,
        Some(started_at + total_ms),
    )?;
    let session_id = session.id;

    let mut rows = Vec::with_capacity(simulated.len());
    for lap in &simulated {
        let sector_json = sector_times_json(lap.lap_time_s, lap.lap_number);
        rows.push(LapRow {
            id: 0,
            session_id,
            lap_number: lap.lap_number,
            lap_time_s: Some(lap.lap_time_s),
            fuel_start_l: Some(lap.fuel_start_l),
            fuel_end_l: Some(lap.fuel_end_l),
            tyre_age_laps: lap.tyre_age_laps,
            compound: Some(lap.compound.as_str().to_string()),
            wear: lap.wear_end,
            temp: lap.temp,
            damper: lap.damper,
            sector_times_json: sector_json,
            valid: lap.valid,
            is_deleted: false,
        });
    }
    store.insert_lap_batch(&rows)?;

    let mut stop_count = 0_usize;
    for lap in &simulated {
        if let Some(stop) = lap.pit {
            store.insert_pit_stop(session_id, stop.lap, stop.duration_s, stop.loss_s)?;
            stop_count += 1;
        }
    }

    if with_deleted_laps {
        for target in PRACTICE_DELETED_LAPS {
            let id = rows
                .iter()
                .find(|row| row.lap_number == target)
                .map(|row| row.id);
            if let Some(id) = id {
                store.soft_delete_lap(id)?;
            }
        }
    }

    Ok(SeededSession {
        lap_count: rows.len(),
        stop_count,
    })
}

/// Deterministic micro-sector weights for one lap: fixed shaped profile times
/// a per-lap jitter, renormalised so the 24 values sum to exactly the lap time.
fn micro_weights(lap_time_s: f64, lap_number: u32) -> Vec<f64> {
    let mut weights = Vec::with_capacity(MICRO_SECTORS);
    let mut sum = 0.0;
    for i in 0..MICRO_SECTORS {
        let shape = MICRO_PROFILE_BASE + MICRO_PROFILE_AMPLITUDE * ((i * 7) % 11) as f64 / 11.0;
        let jitter = 1.0
            + MICRO_JITTER * (((i64::from(lap_number) * 31 + i as i64 * 17) % 13 - 6) as f64 / 6.0);
        let weight = (shape * jitter).max(0.05);
        weights.push(weight);
        sum += weight;
    }
    if sum <= 0.0 {
        return vec![lap_time_s / MICRO_SECTORS as f64; MICRO_SECTORS];
    }
    weights.into_iter().map(|w| w / sum * lap_time_s).collect()
}

/// Builds the D-11 `sector_times` JSON for one simulated lap. S1/S2/S3 are
/// the sums of the micro-sector ranges, so table and micro view always agree.
fn sector_times_json(lap_time_s: f64, lap_number: u32) -> String {
    let ms = micro_weights(lap_time_s, lap_number);
    let s1: f64 = ms[..SECTOR_SPLITS[0]].iter().sum();
    let s2: f64 = ms[SECTOR_SPLITS[0]..SECTOR_SPLITS[1]].iter().sum();
    let s3: f64 = ms[SECTOR_SPLITS[1]..].iter().sum();
    // Plausible straight/corner speed profile in km/h (inversely shaped).
    let speed: Vec<f64> = ms
        .iter()
        .map(|t| {
            let slow = (t / (lap_time_s / MICRO_SECTORS as f64) - 1.0).clamp(0.0, 1.0);
            340.0 - slow * 190.0
        })
        .collect();
    let sectors = SectorTimes {
        s1: (s1 * 1000.0).round() / 1000.0,
        s2: (s2 * 1000.0).round() / 1000.0,
        s3: (s3 * 1000.0).round() / 1000.0,
        ms: Some(ms.iter().map(|t| (t * 1000.0).round() / 1000.0).collect()),
        speed: Some(speed.iter().map(|v| (v * 10.0).round() / 10.0).collect()),
    };
    serde_json::to_string(&sectors).unwrap_or_else(|_| {
        // The type serialises infallibly in practice; keep a valid JSON body
        // so the column contract holds even in the impossible branch.
        format!("{{\"s1\":{s1:.3},\"s2\":{s2:.3},\"s3\":{s3:.3}}}")
    })
}

/// Track/car names used by the demo seed (re-exported for docs/tests).
pub const DEMO_TRACK: &str = DEFAULT_TRACK;
pub const DEMO_CAR: &str = DEFAULT_CAR;

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::test_support::{remove_db_files, temp_db_path};

    /// The seeded lap sector JSON parses and the three sectors sum to the
    /// micro-sector total (coherence contract of this module).
    #[test]
    fn sector_json_is_coherent_with_micro_sectors() {
        let json = sector_times_json(95.5, 7);
        let parsed: SectorTimes = serde_json::from_str(&json).unwrap();
        let ms = parsed.ms.as_ref().unwrap();
        assert_eq!(ms.len(), MICRO_SECTORS);
        let micro_total: f64 = ms.iter().sum();
        let sector_total = parsed.s1 + parsed.s2 + parsed.s3;
        assert!(
            (micro_total - sector_total).abs() < 0.02,
            "s1+s2+s3 {sector_total} vs micro {micro_total}"
        );
        assert!((micro_total - 95.5).abs() < 0.02);
        assert!(parsed
            .speed
            .as_ref()
            .is_some_and(|s| s.len() == MICRO_SECTORS));
    }

    /// Seed on an empty store fills three sessions; a second pass refuses;
    /// ensure_seeded on a filled store is a no-op returning false.
    #[test]
    fn seed_fills_empty_store_then_refuses() {
        let path = temp_db_path("web_seed");
        let store = Store::open(&path).unwrap();
        assert!(ensure_seeded(&store).unwrap(), "first seed must run");
        let sessions = store.list_sessions(10).unwrap();
        assert_eq!(sessions.len(), 3);
        // Newest first: the race (60 laps) must be at the front.
        assert_eq!(sessions[0].session_type, SessionType::Race);
        assert!(!ensure_seeded(&store).unwrap(), "second seed must no-op");
        assert!(
            seed_demo(&store).is_err(),
            "explicit seed on filled store refuses"
        );
        let race_laps = crate::web::state::live_laps(&store, sessions[0].id).unwrap();
        assert_eq!(race_laps.len(), RACE_LAPS as usize);
        let stops = store.list_pit_stops(sessions[0].id).unwrap();
        assert!(!stops.is_empty(), "race seed must contain pit stops");
        drop(store);
        remove_db_files(&path);
    }
}
