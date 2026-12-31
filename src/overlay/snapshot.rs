// src/overlay/snapshot.rs
//! The cached snapshot the overlay thread reads (R-02): models are
//! recomputed by the background refresher ONLY on a new completed lap and
//! published atomically as an immutable `Arc<Snapshot>`; the UI path never
//! fits anything, it only clones the pointer.
//!
//! Everything here is pure data produced by the complete domain layer
//! (`crate::domain`); the panels are compact views over these values.

use crate::detector::{DetectedPitStop, DetectedStint};
use crate::domain::anomaly::{AnomalyFlag, AnomalyReport};
use crate::domain::handling::{CornerLoss, GripCircle};
use crate::domain::race_director::RaceSummary;
use crate::domain::sectors::{LapRecord, OptimalLap};
use crate::domain::summary::{PracticeSummary, QualifyingSummary, RacePaceSummary};
use crate::domain::trackmap::TrackMap;
use crate::domain::traffic::{StintTraffic, TrafficLoss, TrafficReport};
use crate::domain::types::StrategyPlan;
use crate::domain::types::{
    Compound, DegradationModelFit, FitState, FitTier, StrategyState, TelemetryFrame,
    TIER_MIN_DEFAULT, TIER_MIN_FULL,
};
use crate::domain::tyre::TyreLife;
use crate::domain::weather_radar::{RainWindow, WeatherForecast};

/// One row of the archive mini-table (compact view of the `laps` store
/// table; see the archive-table panel).
#[derive(Debug, Clone, PartialEq)]
pub struct ArchiveRow {
    /// 1-based lap number (0 = unknown).
    pub lap_number: u32,
    /// Lap time in seconds (`None` = invalid/unknown).
    pub lap_time_s: Option<f64>,
    /// Fuel burned over the lap, litres (`None` = unknown).
    pub fuel_used_l: Option<f64>,
    /// Canonical compound name (`None` = unknown).
    pub compound: Option<String>,
    /// D-12 validity flag.
    pub valid: bool,
}

/// Everything the overlay panels render, recomputed only on lap
/// completion (R-02) and swapped atomically for the UI thread.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    /// Latest telemetry frame (default frame before the first pull).
    pub frame: TelemetryFrame,
    /// False until the first frame arrived (panels show NO DATA chips).
    pub has_frame: bool,
    /// Detected laps of the current session, in order.
    pub laps: Vec<LapRecord>,
    /// Closed stints of the current session.
    pub stints: Vec<DetectedStint>,
    /// Detected pit stops of the current session.
    pub pit_stops: Vec<DetectedPitStop>,
    /// Current stint (open), if a session is live.
    pub open_stint: Option<DetectedStint>,
    /// D-01 degradation model (default model before the first fit).
    pub model: DegradationModelFit,
    /// D-02 tier the current model came from.
    pub tier: FitTier,
    /// Degradation-model freshness (cold/fitting/fresh/stale).
    pub fit_state: FitState,
    /// Cached D-08 strategist plan, when a feasible plan exists.
    pub strategy: Option<StrategyPlan>,
    /// Strategy computation state (computing/ready/invalid).
    pub strategy_state: StrategyState,
    /// Best valid lap of the session (reference pace), seconds.
    pub best_lap_s: Option<f64>,
    /// Residuals of the recorded laps against the model (lap order).
    pub residuals: Vec<f64>,
    /// Composed optimal lap over micro-sectors, when any lap carries them.
    pub optimal: Option<OptimalLap>,
    /// Corner time-loss ranking for the latest valid lap.
    pub corner_losses: Vec<CornerLoss>,
    /// Grip circle over the live wear/temp/damper vectors.
    pub circle: GripCircle,
    /// D-05/D-06 tyre life projection of the current set.
    pub tyre: TyreLife,
    /// Fuel estimator state (consumption, laps of fuel, finish margin).
    pub fuel: crate::domain::fuel::FuelState,
    /// Race length hint backing the finish-margin math (`None` = unknown).
    pub race_laps: Option<u32>,
    /// Race pace summary over stints.
    pub race_pace: RacePaceSummary,
    /// Practice summary.
    pub practice: PracticeSummary,
    /// Qualifying summary.
    pub qualifying: QualifyingSummary,
    /// Race-director timeline, when the laps support one.
    pub race_summary: Option<RaceSummary>,
    /// Weather forecast over the horizon.
    pub forecast: WeatherForecast,
    /// Rain windows from the risk analysis.
    pub rain_windows: Vec<RainWindow>,
    /// MAD anomaly scan report.
    pub anomalies: AnomalyReport,
    /// Residual anomaly flags (model outliers).
    pub anomaly_flags: Vec<AnomalyFlag>,
    /// Live traffic report (empty until a traffic source is attached).
    pub traffic: TrafficReport,
    /// Traffic-attributed lap losses from degradation residuals.
    pub traffic_losses: Vec<TrafficLoss>,
    /// Traffic loss summed per stint (model residual attribution).
    pub stint_traffic: Vec<StintTraffic>,
    /// Recent-lap mini-table rows (store page or detected-lap fallback).
    pub archive_rows: Vec<ArchiveRow>,
    /// Total stored laps visible to the archive view.
    pub archive_total: u64,
    /// Track map backing micro-sector and corner grouping.
    pub map: TrackMap,
}

impl Default for Snapshot {
    fn default() -> Self {
        Snapshot {
            frame: TelemetryFrame::default(),
            has_frame: false,
            laps: Vec::new(),
            stints: Vec::new(),
            pit_stops: Vec::new(),
            open_stint: None,
            model: DegradationModelFit::default(),
            tier: FitTier::Default,
            fit_state: FitState::Cold,
            strategy: None,
            strategy_state: StrategyState::Computing,
            best_lap_s: None,
            residuals: Vec::new(),
            optimal: None,
            corner_losses: Vec::new(),
            circle: crate::domain::handling::grip_circle([1.0; 4], [90.0; 4], [26.0; 4]),
            tyre: crate::domain::tyre::tyre_life(crate::domain::tyre::TyreLifeInput::new(
                &[1.0; 4],
                Compound::Medium,
                28.0,
                0.0,
            )),
            fuel: crate::domain::fuel::finish_margin_state(0.0, 3.2, 110.0, 0.0),
            race_laps: None,
            race_pace: crate::domain::summary::summarize_race_pace(
                &[],
                &[],
                &DegradationModelFit::default(),
            ),
            practice: crate::domain::summary::summarize_practice(&[], None),
            qualifying: crate::domain::summary::summarize_qualifying(&[], None, None),
            race_summary: None,
            forecast: crate::domain::weather_radar::forecast_weather(&[]),
            rain_windows: Vec::new(),
            anomalies: crate::domain::anomaly::detect_lap_time_anomalies(&[]),
            anomaly_flags: Vec::new(),
            traffic: crate::domain::traffic::traffic_report(&[]),
            traffic_losses: Vec::new(),
            stint_traffic: Vec::new(),
            archive_rows: Vec::new(),
            archive_total: 0,
            map: crate::domain::trackmap::generic(),
        }
    }
}

/// The D-02 tier for a clean-lap count (same constants as the fitter).
pub fn fit_tier_of(clean_laps: usize) -> FitTier {
    if clean_laps < TIER_MIN_DEFAULT {
        FitTier::Default
    } else if clean_laps < TIER_MIN_FULL {
        FitTier::Linear
    } else {
        FitTier::Cliff
    }
}

/// The track map for a session (the golden Le Sarthe map for the demo
/// track, a generic fallback everywhere else).
pub fn track_map_for(track_name: &str) -> TrackMap {
    if track_name.eq_ignore_ascii_case("Circuit de la Sarthe") {
        crate::domain::trackmap::le_sarthe()
    } else {
        crate::domain::trackmap::generic_with_track(track_name)
    }
}

/// Builds the analysis-side `LapRecord` from a detected lap plus the
/// boundary frame context (temps/dampers/weather live on the frame; the
/// D-11 row mirrors them at the boundary).
///
/// Micro-sector arrays are ESTIMATED (see `estimate_micro_sectors`): the
/// D-10 frame does not carry sector streams yet, so the composed optimal
/// lap is an estimate chip until the SHM adapter lands.
pub fn lap_record_from_detected(
    detected: &crate::detector::DetectedLap,
    frame: &TelemetryFrame,
    map: &TrackMap,
) -> LapRecord {
    let mut record = LapRecord {
        session_id: None,
        car: frame.car_name.clone(),
        track: frame.track_name.clone(),
        lap_number: u32::try_from(detected.lap_number).unwrap_or(0),
        lap_time_s: Some(detected.lap_time_s),
        valid: detected.valid,
        is_deleted: false,
        fuel_start_l: Some(detected.fuel_start_l),
        fuel_end_l: Some(detected.fuel_end_l),
        fuel_used_l: Some(detected.fuel_used_l),
        tyre_age: detected.tyre_age_laps,
        compound: Some(detected.compound.as_str().to_string()),
        wear: detected.wear_end,
        temp: frame.temp,
        damper: frame.damper,
        sector_times: crate::domain::sectors::SectorTimes {
            s1: 0.0,
            s2: 0.0,
            s3: 0.0,
            ms: Some(estimate_micro_sectors(detected.lap_time_s, map)),
            speed: None,
        },
        stint_number: None,
        is_pit_in_lap: detected.is_pit_in,
        is_pit_out_lap: detected.is_pit_out,
        anomaly_flag: false,
        anomaly_reason: None,
        weather_state: Some(if frame.wetness > 0.25 { "WET" } else { "DRY" }.to_string()),
        track_temp: Some(frame.track_temp_c),
        rain_intensity: Some(frame.wetness),
        pit_loss_seconds: None,
        pit_entry_speed_kmh: None,
        pit_stationary_time_s: None,
        wear_start_fl: detected.wear_start.first().copied(),
        wear_end_fl: detected.wear_end.first().copied(),
    };
    record.wear = detected.wear_end;
    record
}

/// Splits one lap time across the map's micro-sectors with a fixed,
/// corner-weighted shape (corner ranges are slower). Deterministic, no
/// RNG. ESTIMATED data: real per-sector streams arrive with the SHM
/// adapter; this estimate keeps the sectors/corner panels meaningful.
pub fn estimate_micro_sectors(lap_time_s: f64, map: &TrackMap) -> Vec<f64> {
    let count = map.micro_sectors.max(1);
    let mut weights = vec![1.0_f64; count];
    for corner in &map.corners {
        let to = corner.to_ms.min(count - 1);
        for index in corner.from_ms..=to {
            weights[index] = 1.6; // corners are slower than straights
        }
    }
    let total_weight: f64 = weights.iter().sum();
    weights
        .into_iter()
        .map(|w| lap_time_s * w / total_weight)
        .collect()
}

/// Residual of each recorded lap against the model prediction at the lap's
/// own tyre age and fuel (positive = slower than the model).
pub fn model_residuals(laps: &[LapRecord], model: &DegradationModelFit) -> Vec<f64> {
    laps.iter()
        .map(|lap| {
            let time = match lap.lap_time_s {
                Some(t) => t,
                None => return 0.0,
            };
            let fuel = lap.fuel_start_l.unwrap_or(0.0);
            let age = lap.tyre_age as f64;
            time - model.predict(age, fuel)
        })
        .collect()
}

/// Root-mean-square of the residuals (0.0 when empty).
pub fn residual_rms(residuals: &[f64]) -> f64 {
    if residuals.is_empty() {
        return 0.0;
    }
    let sum_squares: f64 = residuals.iter().map(|r| r * r).sum();
    (sum_squares / residuals.len() as f64).sqrt()
}

/// Builds the recent-lap mini-table from detected laps (last `max_rows`,
/// newest first) when the store is unavailable.
pub fn archive_rows_from_laps(laps: &[LapRecord], max_rows: usize) -> Vec<ArchiveRow> {
    laps.iter()
        .rev()
        .take(max_rows)
        .map(|lap| ArchiveRow {
            lap_number: lap.lap_number,
            lap_time_s: lap.lap_time_s,
            fuel_used_l: lap.fuel_used_l,
            compound: lap.compound.clone(),
            valid: lap.valid,
        })
        .collect()
}

/// Weather sample for one completed lap (minute = elapsed session time).
pub fn weather_sample_from_frame(
    minute: f64,
    frame: &TelemetryFrame,
) -> crate::domain::weather_radar::WeatherSample {
    crate::domain::weather_radar::WeatherSample {
        minute,
        track_temp_c: frame.track_temp_c,
        ambient_temp_c: frame.ambient_temp_c,
        wetness: frame.wetness,
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detector::DetectedLap;
    use crate::telemetry::SyntheticSource;

    /// The default snapshot is fully populated with empty/default domain
    /// outputs so panels can render NO DATA states without optionals.
    #[test]
    fn default_snapshot_is_renderable() {
        let snap = Snapshot::default();
        assert!(!snap.has_frame);
        assert_eq!(snap.laps.len(), 0);
        assert_eq!(snap.tier, FitTier::Default);
        assert_eq!(snap.fit_state, FitState::Cold);
        assert_eq!(snap.circle.corners.len(), 4);
        assert!(
            (snap.circle.total - 1.0).abs() < 1e-9,
            "fresh tyres are full grip"
        );
        assert!(!snap.forecast.available);
        assert_eq!(snap.anomalies.flags.len(), 0);
    }

    /// Micro-sector estimation splits a lap across the map deterministically
    /// and sums back to the lap time; corner sectors are slower.
    #[test]
    fn estimated_micro_sectors_sum_to_the_lap_time() {
        let map = crate::domain::trackmap::le_sarthe();
        let est = estimate_micro_sectors(214.5, &map);
        assert_eq!(est.len(), map.micro_sectors);
        let sum: f64 = est.iter().sum();
        assert!((sum - 214.5).abs() < 1e-9);

        let corner_index = map.corners[0].from_ms;
        let straight_index = map.micro_sectors.checked_sub(1).unwrap_or(corner_index);
        assert!(
            est[corner_index] > est[straight_index],
            "corner sectors must be slower than the last straight"
        );

        // Deterministic: same input, same output.
        let again = estimate_micro_sectors(214.5, &map);
        assert_eq!(est, again);
    }

    /// Lap records build from detector output with the boundary frame
    /// context; the D-12 flags carry through.
    #[test]
    fn lap_record_from_detected_carries_flags() {
        let map = crate::domain::trackmap::generic();
        let mut source = SyntheticSource::new(crate::telemetry::SyntheticConfig::default());
        let frame = {
            use crate::telemetry::TelemetrySource as _;
            source.next_frame().unwrap().expect("first frame")
        };
        let detected = DetectedLap {
            lap_number: frame.lap_number,
            lap_time_s: frame.last_lap_time.max(96.0),
            fuel_start_l: frame.fuel_level_l + 3.0,
            fuel_end_l: frame.fuel_level_l,
            fuel_used_l: 3.0,
            tyre_age_laps: 1,
            compound: frame.compound,
            wear_start: frame.wear,
            wear_end: frame.wear,
            valid: true,
            is_pit_in: false,
            is_pit_out: false,
        };
        let record = lap_record_from_detected(&detected, &frame, &map);
        assert!(record.valid);
        assert_eq!(record.lap_number, frame.lap_number.max(0) as u32);
        assert!(record.sector_times.ms.is_some());
        assert_eq!(record.temp, frame.temp);
        assert_eq!(record.weather_state.as_deref(), Some("DRY"));
    }

    /// Residuals and tier selection follow the D-02 constants.
    #[test]
    fn residuals_and_tiers() {
        let model = DegradationModelFit::default();
        let mut lap = LapRecord::default();
        lap.lap_time_s = Some(model.predict(3.0, 40.0));
        lap.fuel_start_l = Some(40.0);
        lap.tyre_age = 3;
        let residuals = model_residuals(&[lap.clone()], &model);
        assert!(
            (residuals[0]).abs() < 1e-9,
            "exact prediction has zero residual"
        );
        assert_eq!(residual_rms(&residuals), 0.0);
        assert_eq!(residual_rms(&[]), 0.0);

        assert_eq!(fit_tier_of(0), FitTier::Default);
        assert_eq!(fit_tier_of(4), FitTier::Default);
        assert_eq!(fit_tier_of(5), FitTier::Linear);
        assert_eq!(fit_tier_of(9), FitTier::Linear);
        assert_eq!(fit_tier_of(10), FitTier::Cliff);
    }

    /// The archive fallback mirrors the newest laps newest-first.
    #[test]
    fn archive_rows_newest_first() {
        let mut laps: Vec<LapRecord> = (1..=5)
            .map(|n| {
                let mut lap = LapRecord::default();
                lap.lap_number = n;
                lap.lap_time_s = Some(95.0 + f64::from(n));
                lap.valid = true;
                lap
            })
            .collect();
        let rows = archive_rows_from_laps(&laps, 3);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].lap_number, 5);
        assert_eq!(rows[2].lap_number, 3);
        laps.clear();
        assert!(archive_rows_from_laps(&laps, 3).is_empty());
    }
}
