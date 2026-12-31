//! Micro-sector composition and optimal-lap analysis.
//!
//! Rust port of the Arena golden reference `src/lib/domain/sectors.ts`
//! (1:1 behaviour, see check A-3) plus the Wave-1 lap record shared by the
//! other analysis modules. The record mirrors the D-11 `laps` row and the v1
//! donor lap-dict keys; micro-sector arrays live inside the existing
//! `sector_times` JSON column (contract note D-11, 24 samples per lap).
//!
//! Pure functions only: no I/O, no clock, deterministic ordering.

use serde::{Deserialize, Serialize};

/// Micro-sectors per lap on the default map (trackmap.ts `DEFAULT_MICRO_SECTORS`).
pub const DEFAULT_MICRO_SECTORS: usize = 24;
/// D-12 lap validity: laps shorter than this are discarded everywhere.
pub const MIN_LAP_TIME_S: f64 = 20.0;
/// Default look-back for `recent_pace` (sectors.ts `recentPace` default `n`).
pub const RECENT_PACE_LAPS: usize = 5;

/// Sector times for one lap, JSON-ready for the D-11 `sector_times` column.
///
/// Field names and JSON shape match the Arena TS `SectorTimes` interface:
/// `{"s1":71.0,"s2":72.0,"s3":72.0,"ms":[...24 values...]}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SectorTimes {
    /// Sector 1 time in seconds (0 = unknown).
    pub s1: f64,
    /// Sector 2 time in seconds (0 = unknown).
    pub s2: f64,
    /// Sector 3 time in seconds (0 = unknown).
    pub s3: f64,
    /// Micro-sector times; length is track dependent (default 24).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ms: Option<Vec<f64>>,
    /// Optional mean speed per micro-sector, km/h, for the compare view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<Vec<f64>>,
}

impl Default for SectorTimes {
    fn default() -> Self {
        Self {
            s1: 0.0,
            s2: 0.0,
            s3: 0.0,
            ms: None,
            speed: None,
        }
    }
}

/// One archived lap: the D-11 `laps` row extended with the v1 donor lap-dict
/// keys the analysis modules need (pit flags, weather, wear history).
///
/// The sibling `types.rs` owns the telemetry-side canonical types; this is the
/// analysis-side record so modules stay decoupled from the live frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LapRecord {
    /// Owning session id (v1 donor stringified it for display).
    pub session_id: Option<i64>,
    /// Car name (v1 donor key `car`).
    pub car: String,
    /// Track name (v1 donor key `track`).
    pub track: String,
    /// 1-based lap number; 0 means "unknown" (v1 donor default).
    pub lap_number: u32,
    /// Lap time in seconds; `None` mirrors the v1 "missing/invalid time" case.
    pub lap_time_s: Option<f64>,
    /// D-11 validity flag.
    pub valid: bool,
    /// D-11 soft-delete flag.
    pub is_deleted: bool,
    /// Fuel at lap start, litres.
    pub fuel_start_l: Option<f64>,
    /// Fuel at lap end, litres.
    pub fuel_end_l: Option<f64>,
    /// Fuel burned during the lap (v1 donor key `fuel_used_l`).
    pub fuel_used_l: Option<f64>,
    /// Tyre age in laps since the set went on.
    pub tyre_age: u32,
    /// Raw compound string as reported by the sim (v1 `compound_front`).
    pub compound: Option<String>,
    /// End-of-lap tyre wear per wheel [FL, FR, RL, RR], 1.0 = new (D-10).
    pub wear: [f64; 4],
    /// End-of-lap tyre core temperature per wheel, Celsius (D-10).
    pub temp: [f64; 4],
    /// Damper deflection per wheel (D-10/D-11).
    pub damper: [f64; 4],
    /// Sector times incl. the micro-sector array (D-11 JSON column).
    pub sector_times: SectorTimes,
    /// Stint number (v1 donor key `stint_number`; `None` = unset).
    pub stint_number: Option<u32>,
    /// Lap on which the car entered the pits (v1 `is_pit_in_lap`).
    pub is_pit_in_lap: bool,
    /// Lap on which the car left the pits (v1 `is_pit_out_lap`).
    pub is_pit_out_lap: bool,
    /// Anomaly flag set by the detector (v1 `anomaly_flag`).
    pub anomaly_flag: bool,
    /// Human-readable anomaly reason (v1 `anomaly_reason`).
    pub anomaly_reason: Option<String>,
    /// Weather state string (v1 `weather_state`, e.g. "DRY"/"WET").
    pub weather_state: Option<String>,
    /// Track temperature, Celsius (v1 `track_temp`).
    pub track_temp: Option<f64>,
    /// Rain intensity 0.0-1.0 (v1 `rain_intensity`).
    pub rain_intensity: Option<f64>,
    /// Stored pit loss for a pit-in lap, seconds (v1 `pit_loss_seconds`).
    pub pit_loss_seconds: Option<f64>,
    /// Speed at pit entry, km/h (v1 practice passthrough; `None` = not sampled).
    pub pit_entry_speed_kmh: Option<f64>,
    /// Stationary time in the box, seconds (v1 practice passthrough).
    pub pit_stationary_time_s: Option<f64>,
    /// Wear at lap start, FL wheel, tread fraction (v1 `wear_pct_start_FL`).
    pub wear_start_fl: Option<f64>,
    /// Wear at lap end, FL wheel, tread fraction (v1 `wear_pct_end_FL`).
    pub wear_end_fl: Option<f64>,
}

impl Default for LapRecord {
    fn default() -> Self {
        Self {
            session_id: None,
            car: String::new(),
            track: String::new(),
            lap_number: 0,
            lap_time_s: None,
            valid: false,
            is_deleted: false,
            fuel_start_l: None,
            fuel_end_l: None,
            fuel_used_l: None,
            tyre_age: 0,
            compound: None,
            wear: [0.0; 4],
            temp: [0.0; 4],
            damper: [0.0; 4],
            sector_times: SectorTimes::default(),
            stint_number: None,
            is_pit_in_lap: false,
            is_pit_out_lap: false,
            anomaly_flag: false,
            anomaly_reason: None,
            weather_state: None,
            track_temp: None,
            rain_intensity: None,
            pit_loss_seconds: None,
            pit_entry_speed_kmh: None,
            pit_stationary_time_s: None,
            wear_start_fl: None,
            wear_end_fl: None,
        }
    }
}

/// Mean of a slice; 0.0 for an empty slice (TS `mean` parity).
fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let sum: f64 = values.iter().sum();
    sum / values.len() as f64
}

/// Median of a slice; 0.0 for an empty slice (TS `median` parity: even
/// lengths average the two middle values, deterministic ascending order).
pub(crate) fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() >> 1;
    if sorted.len() % 2 == 0 {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    } else {
        sorted[mid]
    }
}

/// Lap time accessor: `None` mirrors the TS falsy/absent case.
pub(crate) fn lap_time(lap: &LapRecord) -> Option<f64> {
    lap.lap_time_s
}

/// Best time achieved in each micro-sector index across laps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MicroSectorDelta {
    /// Micro-sector index within the lap.
    pub index: usize,
    /// This lap's time for the micro-sector, seconds.
    pub time_s: f64,
    /// Best known time for this index, seconds.
    pub best_s: f64,
    /// Loss against the best, seconds.
    pub delta_s: f64,
    /// Lap number that owns the best time, when known.
    pub source_lap: Option<u32>,
}

/// Composed optimal lap: best micro-sector per index across laps (A-3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OptimalLap {
    /// Best time per micro-sector index, seconds.
    pub best: Vec<f64>,
    /// Lap number that owns each micro-sector index (-1 = none).
    pub owners: Vec<i64>,
    /// Sum of the best micro-sector times, seconds.
    pub theoretical_best_s: f64,
    /// Number of contributing laps.
    pub laps: usize,
    /// True when the composition spans more than one lap (unattainable in one go).
    pub composed: bool,
}

/// Number of micro-sectors per lap, taken from the first lap that carries an
/// array; 0 when no lap carries micro-sector data (TS `microSectorCount`).
pub fn micro_sector_count(laps: &[LapRecord]) -> usize {
    for lap in laps {
        if let Some(ms) = lap.sector_times.ms.as_ref() {
            if !ms.is_empty() {
                return ms.len();
            }
        }
    }
    0
}

/// Compose the optimal lap from the best micro-sector of every index across
/// laps (A-3). Only valid laps with micro-sector data and a lap time of at
/// least `MIN_LAP_TIME_S` contribute; `None` when no usable lap exists.
pub fn optimal_lap(laps: &[LapRecord]) -> Option<OptimalLap> {
    let usable: Vec<&LapRecord> = laps
        .iter()
        .filter(|l| {
            l.valid
                && l.sector_times
                    .ms
                    .as_ref()
                    .is_some_and(|ms| !ms.is_empty())
                && lap_time(l).is_some_and(|t| t >= MIN_LAP_TIME_S)
        })
        .collect();
    let first = usable.first()?;
    let count = first
        .sector_times
        .ms
        .as_ref()
        .map_or(DEFAULT_MICRO_SECTORS, |ms| ms.len());

    let mut best: Vec<f64> = vec![f64::INFINITY; count];
    let mut owners: Vec<i64> = vec![-1; count];
    for lap in &usable {
        if let Some(ms) = lap.sector_times.ms.as_ref() {
            if ms.len() != count {
                continue;
            }
            for (i, &t) in ms.iter().enumerate() {
                if t < best[i] {
                    best[i] = t;
                    owners[i] = lap.lap_number as i64;
                }
            }
        }
    }
    let theoretical_best_s: f64 = best.iter().sum();
    let distinct: Vec<i64> = {
        let mut seen: Vec<i64> = owners.iter().copied().filter(|o| *o >= 0).collect();
        seen.sort_unstable();
        seen.dedup();
        seen
    };
    Some(OptimalLap {
        best,
        owners,
        theoretical_best_s,
        laps: usable.len(),
        composed: distinct.len() > 1,
    })
}

/// Per-index deltas of one lap against a composed optimal lap
/// (TS `microSectorDeltas`).
pub fn micro_sector_deltas(lap: &LapRecord, optimal: &OptimalLap) -> Vec<MicroSectorDelta> {
    let empty: Vec<f64> = Vec::new();
    let ms = lap.sector_times.ms.as_ref().unwrap_or(&empty);
    ms.iter()
        .enumerate()
        .map(|(index, &time_s)| {
            let best_s = optimal.best.get(index).copied().unwrap_or(time_s);
            MicroSectorDelta {
                index,
                time_s,
                best_s,
                delta_s: time_s - best_s,
                source_lap: match optimal.owners.get(index) {
                    Some(o) if *o >= 0 => Some(*o as u32),
                    _ => None,
                },
            }
        })
        .collect()
}

/// Classic three-sector summary (TS `SectorSummary`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SectorSummary {
    /// Sector 1 time, seconds.
    pub s1: f64,
    /// Sector 2 time, seconds.
    pub s2: f64,
    /// Sector 3 time, seconds.
    pub s3: f64,
    /// True when the sectors were reconstructed from micro-sectors because
    /// explicit sector times were missing.
    pub derived: bool,
}

/// Sector summary using the default micro-sector fallback count.
pub fn sector_summary(lap: &LapRecord) -> SectorSummary {
    sector_summary_with(lap, DEFAULT_MICRO_SECTORS)
}

/// Sector summary with an explicit fallback micro-sector count
/// (TS `sectorSummary(lap, microCount)`; the fallback only applies when the
/// lap carries no micro-sector array, in which case the result is zeros).
pub fn sector_summary_with(lap: &LapRecord, micro_count: usize) -> SectorSummary {
    let st = &lap.sector_times;
    if st.s1 > 0.0 && st.s2 > 0.0 && st.s3 > 0.0 {
        return SectorSummary {
            s1: st.s1,
            s2: st.s2,
            s3: st.s3,
            derived: false,
        };
    }
    let empty: Vec<f64> = Vec::new();
    let ms = st.ms.as_ref().unwrap_or(&empty);
    if ms.is_empty() {
        return SectorSummary {
            s1: 0.0,
            s2: 0.0,
            s3: 0.0,
            derived: false,
        };
    }
    // TS parity: Math.ceil(ms.length / 3) — the `microCount` fallback in the
    // golden reference is only reachable for empty arrays (handled above).
    let _ = micro_count;
    let third = ms.len().div_ceil(3);
    let sum_range = |from: usize, to: usize| -> f64 {
        ms[from.min(ms.len())..to.min(ms.len())].iter().sum()
    };
    SectorSummary {
        s1: sum_range(0, third),
        s2: sum_range(third, third * 2),
        s3: sum_range(third * 2, ms.len()),
        derived: true,
    }
}

/// Result of comparing two laps (TS `LapComparison`; the records are kept by
/// reference to avoid cloning whole laps).
#[derive(Debug, Clone, PartialEq)]
pub struct LapComparison<'a> {
    /// First lap (the reference point of the caller).
    pub a: &'a LapRecord,
    /// Second lap.
    pub b: &'a LapRecord,
    /// `a.lap_time_s - b.lap_time_s` when both times exist, else 0.0.
    pub delta_s: f64,
    /// Per-sector deltas [s1, s2, s3].
    pub sector_deltas: [f64; 3],
    /// Per-micro-sector deltas, only when both laps carry equal-length arrays.
    pub micro_deltas: Vec<f64>,
    /// Speed-trace deltas when both laps carry equal-length speed samples.
    pub speed_delta: Vec<f64>,
}

/// Compare two laps: total, sector and micro-sector deltas plus speed-trace
/// deltas (TS `compareLaps`).
pub fn compare_laps<'a>(a: &'a LapRecord, b: &'a LapRecord) -> LapComparison<'a> {
    let sa = sector_summary(a);
    let sb = sector_summary(b);
    let mut micro_deltas: Vec<f64> = Vec::new();
    if let (Some(msa), Some(msb)) = (a.sector_times.ms.as_ref(), b.sector_times.ms.as_ref()) {
        if msa.len() == msb.len() {
            micro_deltas = msa
                .iter()
                .zip(msb.iter())
                .map(|(x, y)| x - y)
                .collect();
        }
    }
    let mut speed_delta: Vec<f64> = Vec::new();
    if let (Some(sa_), Some(sb_)) = (a.sector_times.speed.as_ref(), b.sector_times.speed.as_ref()) {
        if sa_.len() == sb_.len() {
            speed_delta = sa_.iter().zip(sb_.iter()).map(|(x, y)| x - y).collect();
        }
    }
    LapComparison {
        a,
        b,
        delta_s: match (lap_time(a), lap_time(b)) {
            (Some(ta), Some(tb)) => ta - tb,
            _ => 0.0,
        },
        sector_deltas: [sa.s1 - sb.s1, sa.s2 - sb.s2, sa.s3 - sb.s3],
        micro_deltas,
        speed_delta,
    }
}

/// Mean pace of the last `n` valid laps, used by traffic and race-pace
/// estimators (TS `recentPace`); 0.0 when nothing qualifies.
pub fn recent_pace(laps: &[LapRecord]) -> f64 {
    recent_pace_n(laps, RECENT_PACE_LAPS)
}

/// `recent_pace` with an explicit look-back window.
pub fn recent_pace_n(laps: &[LapRecord], n: usize) -> f64 {
    let valid: Vec<f64> = laps
        .iter()
        .filter(|l| l.valid && lap_time(l).is_some_and(|t| t >= MIN_LAP_TIME_S))
        .filter_map(|l| lap_time(l))
        .collect();
    let start = valid.len().saturating_sub(n);
    mean(&valid[start..])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One clean lap at `t` seconds carrying `ms` micro-sectors.
    fn lap(n: u32, t: f64, ms: Option<Vec<f64>>) -> LapRecord {
        LapRecord {
            lap_number: n,
            lap_time_s: Some(t),
            valid: true,
            sector_times: SectorTimes {
                ms,
                ..SectorTimes::default()
            },
            ..LapRecord::default()
        }
    }

    /// Arena check A-3 fixture: two laps of 24 micro-sectors at 9 s each,
    /// lap 1 with an 8.0 s first sector, lap 2 with an 8.5 s second one.
    fn a3_laps() -> Vec<LapRecord> {
        let ms_a: Vec<f64> = (0..24).map(|i| if i == 0 { 8.0 } else { 9.0 }).collect();
        let ms_b: Vec<f64> = (0..24).map(|i| if i == 1 { 8.5 } else { 9.0 }).collect();
        vec![lap(1, 215.0, Some(ms_a)), lap(2, 215.5, Some(ms_b))]
    }

    #[test]
    fn a3_optimal_lap_composes_214_500() {
        let optimal = optimal_lap(&a3_laps()).expect("fixture laps are usable");
        assert!((optimal.best[0] - 8.0).abs() < 1e-9);
        assert!((optimal.best[1] - 8.5).abs() < 1e-9);
        assert!(
            (optimal.theoretical_best_s - 214.5).abs() < 1e-9,
            "theoretical best = {}",
            optimal.theoretical_best_s
        );
        assert!(optimal.composed);
        assert_eq!(optimal.laps, 2);
        assert_eq!(optimal.owners[0], 1);
        assert_eq!(optimal.owners[1], 2);
        assert!(optimal.theoretical_best_s < 215.0);
    }

    #[test]
    fn micro_sector_count_picks_first_non_empty() {
        assert_eq!(micro_sector_count(&a3_laps()), 24);
        let no_ms = vec![lap(1, 215.0, None)];
        assert_eq!(micro_sector_count(&no_ms), 0);
    }

    #[test]
    fn optimal_lap_rejects_short_and_invalid_laps() {
        let mut laps = a3_laps();
        laps.push(lap(3, 15.0, Some(vec![1.0; 24]))); // below MIN_LAP_TIME_S
        let mut invalid = lap(4, 210.0, Some(vec![1.0; 24]));
        invalid.valid = false;
        laps.push(invalid);
        let optimal = optimal_lap(&laps).expect("still usable");
        assert_eq!(optimal.laps, 2);
        assert_eq!(optimal.best[0], 8.0); // the 1.0 s junk laps never contribute
    }

    #[test]
    fn optimal_lap_none_without_usable_laps() {
        assert!(optimal_lap(&[]).is_none());
        assert!(optimal_lap(&[lap(1, 10.0, Some(vec![5.0; 24]))]).is_none());
    }

    #[test]
    fn micro_sector_deltas_reference_owners() {
        let optimal = optimal_lap(&a3_laps()).expect("fixture laps are usable");
        let deltas = micro_sector_deltas(&a3_laps()[1], &optimal);
        assert_eq!(deltas.len(), 24);
        assert!((deltas[0].delta_s - 0.5).abs() < 1e-9);
        assert_eq!(deltas[0].source_lap, Some(1));
        assert!((deltas[1].delta_s).abs() < 1e-9);
        assert_eq!(deltas[1].source_lap, Some(2));
    }

    #[test]
    fn sector_summary_derives_from_micro_sectors() {
        let lap = lap(1, 214.5, Some(vec![9.0; 24]));
        let s = sector_summary(&lap);
        assert!(s.derived);
        assert!((s.s1 - 72.0).abs() < 1e-9); // first 8 of 24 micro-sectors
        assert!((s.s2 - 72.0).abs() < 1e-9); // middle 8
        assert!((s.s3 - 72.0).abs() < 1e-9); // last 8
    }

    #[test]
    fn sector_summary_prefers_explicit_times() {
        let mut lap = lap(1, 214.5, Some(vec![9.0; 24]));
        lap.sector_times.s1 = 71.0;
        lap.sector_times.s2 = 72.0;
        lap.sector_times.s3 = 71.5;
        let s = sector_summary(&lap);
        assert!(!s.derived);
        assert!((s.s1 - 71.0).abs() < 1e-9);
    }

    #[test]
    fn sector_summary_zeros_without_data() {
        let s = sector_summary(&lap(1, 210.0, None));
        assert!(!s.derived);
        assert_eq!(s.s1, 0.0);
        assert_eq!(s.s2, 0.0);
        assert_eq!(s.s3, 0.0);
    }

    /// Arena check A-4 fixture: lap 3 is 1 s quicker than lap 4, both with
    /// explicit sector times, flat micro-sectors and a two-sample speed trace.
    #[test]
    fn compare_laps_aggregates_sector_and_micro_deltas() {
        let mut a = lap(3, 214.0, Some(vec![9.0; 24]));
        a.sector_times.s1 = 70.0;
        a.sector_times.s2 = 71.0;
        a.sector_times.s3 = 73.0;
        a.sector_times.speed = Some(vec![280.0, 281.0]);
        let mut b = lap(4, 215.0, Some(vec![9.1; 24]));
        b.sector_times.s1 = 71.0;
        b.sector_times.s2 = 71.0;
        b.sector_times.s3 = 73.0;
        b.sector_times.speed = Some(vec![278.0, 279.0]);
        let cmp = compare_laps(&a, &b);
        assert!((cmp.delta_s - (-1.0)).abs() < 1e-9);
        assert!((cmp.sector_deltas[0] - (-1.0)).abs() < 1e-9);
        assert_eq!(cmp.micro_deltas.len(), 24);
        assert!((cmp.micro_deltas[0] - (-0.1)).abs() < 1e-9);
        assert_eq!(cmp.speed_delta.len(), 2);
        assert!((cmp.speed_delta[0] - 2.0).abs() < 1e-9);
    }

    #[test]
    fn recent_pace_uses_last_n_valid_laps() {
        let mut laps: Vec<LapRecord> = (1..=8).map(|i| lap(i, 210.0 + i as f64, None)).collect();
        laps.push(lap(9, 5.0, None)); // filtered: below the validity floor
        let mut invalid = lap(10, 205.0, None);
        invalid.valid = false;
        laps.push(invalid);
        // Last 5 qualifying laps are laps 4..8: 214, 215, 216, 217, 218.
        assert!((recent_pace(&laps) - 216.0).abs() < 1e-9);
        assert!((recent_pace_n(&laps, 2) - 217.5).abs() < 1e-9);
        assert_eq!(recent_pace(&[]), 0.0);
    }

    /// D-11 contract note: micro-sector arrays live inside the existing
    /// sector_times JSON column — the payload must round-trip untouched.
    #[test]
    fn sector_times_json_round_trip_preserves_micro_sectors() {
        let st = SectorTimes {
            s1: 71.0,
            s2: 72.0,
            s3: 71.5,
            ms: Some((0..24).map(|i| 8.5 + i as f64 * 0.1).collect()),
            speed: None,
        };
        let json = serde_json::to_string(&st).expect("serialize");
        assert!(json.contains("\"ms\""));
        assert!(!json.contains("\"speed\"")); // None is skipped, column stays lean
        let back: SectorTimes = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, st);

        // Missing "ms" deserializes to None (archive laps store s1/s2/s3 only).
        let plain: SectorTimes =
            serde_json::from_str(r#"{"s1":71.0,"s2":72.0,"s3":71.5}"#).expect("deserialize");
        assert_eq!(plain.ms, None);
        assert_eq!(plain.s1, 71.0);
    }

    #[test]
    fn lap_record_json_round_trip() {
        let mut lap = lap(7, 215.25, Some(vec![9.0; 24]));
        lap.car = "Porsche 963".into();
        lap.track = "Circuit de la Sarthe".into();
        lap.compound = Some("Medium".into());
        lap.is_pit_in_lap = true;
        let json = serde_json::to_string(&lap).expect("serialize");
        let back: LapRecord = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, lap);
    }
}
