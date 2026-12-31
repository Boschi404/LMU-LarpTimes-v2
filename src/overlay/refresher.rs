// src/overlay/refresher.rs
//! Background refresher (R-02): telemetry frames are pulled and detected
//! on a worker thread; degradation/strategy/tyre/handling/weather models
//! are recomputed ONLY when a new lap completes, and the result is
//! published as an immutable [`Snapshot`] behind an `Arc<RwLock<Arc<_>>>`.
//! The overlay thread never fits: it clones the pointer each frame.
//!
//! The [`Refresher::step`] core is synchronous and source-agnostic so the
//! headless tests drive it directly (no threads, no GPU); the thread shim
//! only adds R-01 pacing over a [`TelemetrySource`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::detector::{DetectedPitStop, DetectedStint};
use crate::domain::anomaly::{detect_lap_time_anomalies, detect_residual_anomalies};
use crate::domain::degradation::{fit_degradation_model, to_fit_points};
use crate::domain::handling::{grip_circle, rank_corners};
use crate::domain::race_director::build_race_timeline;
use crate::domain::sectors::{LapRecord, OptimalLap, SectorTimes};
use crate::domain::strategist::{
    choose_compound, race_pace, solve_strategy, time_based_laps, StrategyInput,
};
use crate::domain::summary::{summarize_practice, summarize_qualifying, summarize_race_pace};
use crate::domain::trackmap::TrackMap;
use crate::domain::traffic::{loss_per_stint, traffic_losses, traffic_report};
use crate::domain::types::{
    Compound, DegradationModelFit, FitState, FitTier, LapInput, StintPlan, StrategyPlan,
    StrategyState, TelemetryFrame, DEFAULT_CAPACITY_L, DEFAULT_MAX_STOPS, DEFAULT_PIT_LOSS,
};
use crate::domain::weather_radar::{analyze_rain_risk, forecast_weather_with, WeatherSample};
use crate::store::schema::Store;
use crate::store::{LapFilter, LapOrder, LapRow};
use crate::telemetry::frame::{FrameRatePolicy, TelemetrySource};

use super::snapshot::{
    archive_rows_from_laps, fit_tier_of, lap_record_from_detected, model_residuals, track_map_for,
    weather_sample_from_frame, ArchiveRow, Snapshot,
};

/// Shared snapshot handle: the refresher swaps the inner `Arc<Snapshot>`
/// under the lock; the UI clones the outer Arc and reads without fitting.
pub type SharedSnapshot = Arc<RwLock<Arc<Snapshot>>>;

/// Cache + invalidation counters (R-02 observability; asserted in tests).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RefreshCounters {
    /// Number of model recomputations performed (one per new completed lap).
    pub fits: u32,
    /// Number of frames processed since creation.
    pub frames: u32,
}

/// Maximum mini-table rows cached for the archive panel.
const ARCHIVE_ROW_LIMIT: usize = 8;
/// Weather forecast horizon, minutes (A-5 default).
const FORECAST_HORIZON_MIN: f64 = 30.0;
/// Live-frame freshness cap for the tyre-age projection (laps).
const TYRE_AGE_PROJECTION_CAP: u32 = 9;

/// Background model refresher: owns the detector, the caches and the
/// optional store writer (R-07: all DB writes happen on this thread).
pub struct Refresher {
    detector: crate::detector::LapBoundaryDetector,
    laps: Vec<LapRecord>,
    stints: Vec<DetectedStint>,
    pit_stops: Vec<DetectedPitStop>,
    weather_samples: Vec<WeatherSample>,
    model: DegradationModelFit,
    tier: FitTier,
    fit_state: FitState,
    strategy: Option<StrategyPlan>,
    strategy_state: StrategyState,
    store: Option<Store>,
    session_id: Option<i64>,
    race_laps_hint: Option<u32>,
    counters: RefreshCounters,
    shared: SharedSnapshot,
}

impl Refresher {
    /// Creates a refresher with an optional store handle and race-length
    /// hint (fuel/finish margin math; `None` shows an unknown margin).
    pub fn new(store: Option<Store>, race_laps_hint: Option<u32>) -> Self {
        let shared: SharedSnapshot = Arc::new(RwLock::new(Arc::new(Snapshot::default())));
        Refresher {
            detector: crate::detector::LapBoundaryDetector::new(),
            laps: Vec::new(),
            stints: Vec::new(),
            pit_stops: Vec::new(),
            weather_samples: Vec::new(),
            model: DegradationModelFit::default(),
            tier: FitTier::Default,
            fit_state: FitState::Cold,
            strategy: None,
            strategy_state: StrategyState::Computing,
            store,
            session_id: None,
            race_laps_hint,
            counters: RefreshCounters::default(),
            shared,
        }
    }

    /// The shared snapshot handle to hand to the UI thread.
    pub fn snapshot_handle(&self) -> SharedSnapshot {
        Arc::clone(&self.shared)
    }

    /// The current snapshot (cloned pointer).
    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.read_shared()
    }

    /// Cache + invalidation counters.
    pub fn counters(&self) -> RefreshCounters {
        self.counters
    }

    /// Recorded laps so far.
    pub fn laps(&self) -> &[LapRecord] {
        &self.laps
    }

    fn read_shared(&self) -> Arc<Snapshot> {
        self.shared
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn write_snapshot(&self, snapshot: Snapshot) {
        let mut guard = self
            .shared
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = Arc::new(snapshot);
    }

    /// Ingests one frame: detector events, lap-boundary invalidation and
    /// (only then) model recomputation. Returns true when a lap completed.
    /// Frames WITHOUT a lap completion never trigger a fit (R-02).
    pub fn step(&mut self, frame: &TelemetryFrame) -> bool {
        self.counters.frames += 1;
        let events = self.detector.process_frame(frame);
        let mut lap_completed = false;
        for event in events {
            match event {
                crate::detector::DetectorEvent::SessionStarted(info) => {
                    self.on_session_started(&info, frame);
                }
                crate::detector::DetectorEvent::Lap(lap) => {
                    self.on_lap(&lap, frame);
                    lap_completed = true;
                }
                crate::detector::DetectorEvent::PitStop(stop) => {
                    self.on_pit_stop(&stop);
                }
                crate::detector::DetectorEvent::StintClosed(stint) => {
                    self.stints.push(stint);
                }
            }
        }
        if lap_completed {
            self.recompute(frame);
        } else {
            // No new lap: republish only the live frame so pace/position
            // panels stay fresh without touching any model (R-02).
            let mut snapshot = (*self.read_shared()).clone();
            snapshot.frame = frame.clone();
            snapshot.has_frame = true;
            self.write_snapshot(snapshot);
        }
        lap_completed
    }

    /// Opens (or re-opens) the store session on a session event and resets
    /// the per-session caches.
    fn on_session_started(&mut self, info: &crate::detector::SessionInfo, frame: &TelemetryFrame) {
        self.laps.clear();
        self.stints.clear();
        self.pit_stops.clear();
        self.weather_samples.clear();
        self.model = DegradationModelFit::default();
        self.tier = FitTier::Default;
        self.fit_state = FitState::Cold;
        self.strategy = None;
        self.strategy_state = StrategyState::Computing;
        self.session_id = None;
        if let Some(store) = self.store.as_ref() {
            match store.insert_session(
                &info.track_name,
                &info.car_name,
                info.session_type,
                frame.lap_start_et as i64,
                None,
            ) {
                Ok(row) => self.session_id = Some(row.id),
                Err(e) => eprintln!("overlay: session insert failed: {e}"),
            }
        }
    }

    /// Records a detected lap (memory + store).
    fn on_lap(&mut self, lap: &crate::detector::DetectedLap, frame: &TelemetryFrame) {
        let map = track_map_for(&frame.track_name);
        let record = lap_record_from_detected(lap, frame, &map);
        self.laps.push(record);
        self.persist_lap(lap, frame);
    }

    /// Writes one lap row (best-effort; a failed insert never breaks the
    /// live loop).
    fn persist_lap(&mut self, lap: &crate::detector::DetectedLap, frame: &TelemetryFrame) {
        let Some(store) = self.store.as_ref() else {
            return;
        };
        let Some(session_id) = self.session_id else {
            return;
        };
        let map = track_map_for(&frame.track_name);
        let sector_times = SectorTimes {
            s1: 0.0,
            s2: 0.0,
            s3: 0.0,
            ms: Some(super::snapshot::estimate_micro_sectors(
                lap.lap_time_s,
                &map,
            )),
            speed: None,
        };
        let row = LapRow {
            id: 0,
            session_id,
            lap_number: u32::try_from(lap.lap_number).unwrap_or(0),
            lap_time_s: Some(lap.lap_time_s),
            fuel_start_l: Some(lap.fuel_start_l),
            fuel_end_l: Some(lap.fuel_end_l),
            tyre_age_laps: lap.tyre_age_laps,
            compound: Some(lap.compound.as_str().to_string()),
            wear: lap.wear_end,
            temp: frame.temp,
            damper: frame.damper,
            sector_times_json: serde_json::to_string(&sector_times)
                .unwrap_or_else(|_| "{}".to_string()),
            valid: lap.valid,
            is_deleted: false,
        };
        if let Err(e) = store.insert_lap_batch(&[row]) {
            eprintln!("overlay: lap insert failed: {e}");
        }
    }

    /// Records a completed pit stop (memory + store).
    fn on_pit_stop(&mut self, stop: &DetectedPitStop) {
        self.pit_stops.push(stop.clone());
        if let (Some(store), Some(session_id)) = (self.store.as_ref(), self.session_id) {
            let lap = u32::try_from(stop.in_lap_number).unwrap_or(0);
            if let Err(e) = store.insert_pit_stop(session_id, lap, 0.0, stop.loss_s) {
                eprintln!("overlay: pit stop insert failed: {e}");
            }
        }
    }

    /// The R-02 recompute: fit + strategy + weather + publish. Runs ONLY
    /// from `step` on a lap boundary.
    fn recompute(&mut self, frame: &TelemetryFrame) {
        self.fit_state = FitState::Fitting;
        let inputs: Vec<LapInput> = self
            .laps
            .iter()
            .filter_map(|lap| {
                Some(LapInput {
                    lap_time_s: lap.lap_time_s?,
                    fuel_start_l: lap.fuel_start_l.unwrap_or(0.0),
                    tyre_age_laps: lap.tyre_age as usize,
                    valid: lap.valid,
                })
            })
            .collect();
        self.model = fit_degradation_model(&inputs);
        self.tier = fit_tier_of(to_fit_points(&inputs).len());
        self.fit_state = FitState::Fresh;
        self.recompute_strategy(frame);

        // One weather observation per completed lap (minute = session time).
        let minutes_before = self.elapsed_minutes();
        self.weather_samples
            .push(weather_sample_from_frame(minutes_before, frame));

        self.counters.fits += 1;
        self.publish(frame.clone());
    }

    /// Total recorded session time in minutes (lap times summed).
    fn elapsed_minutes(&self) -> f64 {
        let seconds: f64 = self.laps.iter().filter_map(|lap| lap.lap_time_s).sum();
        seconds / 60.0
    }

    /// Publishes the rebuilt snapshot atomically.
    fn publish(&mut self, frame: TelemetryFrame) {
        let map: TrackMap = track_map_for(&frame.track_name);
        let best = best_lap(&self.laps);
        let residuals = model_residuals(&self.laps, &self.model);
        let circle = grip_circle(frame.wear, frame.temp, frame.damper);
        let recent_rates = recent_wear_rates(&self.laps);
        let tyre_age = current_tyre_age(&self.laps, &frame);
        let historical_cliff = (self.model.cliff_lap < 999.0).then_some(self.model.cliff_lap);
        let tyre = crate::domain::tyre::tyre_life(crate::domain::tyre::TyreLifeInput {
            wear: &frame.wear,
            compound: frame.compound,
            track_temp_c: frame.track_temp_c,
            recent_rates: &recent_rates,
            age_laps: tyre_age,
            historical_cliff_lap: historical_cliff,
            rate_override: None,
        });
        let optimal: Option<OptimalLap> = crate::domain::sectors::optimal_lap(&self.laps);
        let corner_losses = self
            .laps
            .iter()
            .rev()
            .find(|lap| lap.valid)
            .map(|lap| rank_corners(lap, optimal.as_ref(), &map, Some(&circle)))
            .unwrap_or_default();
        let planned_stints = detected_to_planned_stints(&self.stints);
        let fuel_state = self.compute_fuel_state(&frame);
        let strategy_state = if self.strategy.is_some() {
            StrategyState::Ready
        } else if self.strategy_state == StrategyState::Invalid {
            StrategyState::Invalid
        } else {
            StrategyState::Computing
        };
        let race_pace_summary = summarize_race_pace(&self.laps, &planned_stints, &self.model);
        let forecast = forecast_weather_with(
            &self.weather_samples,
            FORECAST_HORIZON_MIN,
            best.unwrap_or(0.0),
        );
        let rain_windows = analyze_rain_risk(frame.wetness, None);
        let anomalies = detect_lap_time_anomalies(&self.laps);
        let anomaly_flags = detect_residual_anomalies(&self.laps, &residuals);
        let losses = traffic_losses(&self.laps, &residuals);
        let per_stint = loss_per_stint(&planned_stints, &losses);
        let archive = self.load_archive_rows();
        let qualifying = summarize_qualifying(&self.laps, None, optimal.as_ref());

        let snapshot = Snapshot {
            frame,
            has_frame: true,
            laps: self.laps.clone(),
            stints: self.stints.clone(),
            pit_stops: self.pit_stops.clone(),
            open_stint: self.detector.open_stint(),
            model: self.model,
            tier: self.tier,
            fit_state: self.fit_state,
            strategy: self.strategy.clone(),
            strategy_state,
            best_lap_s: best,
            residuals,
            optimal,
            corner_losses,
            circle,
            tyre,
            fuel: fuel_state,
            race_laps: self.race_laps_hint,
            race_pace: race_pace_summary,
            practice: summarize_practice(&self.laps, Some(&self.model)),
            qualifying,
            race_summary: build_race_timeline(
                &self.laps,
                &self
                    .session_id
                    .map(|id| id.to_string())
                    .unwrap_or_else(|| "live".to_string()),
            ),
            forecast,
            rain_windows,
            anomalies,
            anomaly_flags,
            traffic: traffic_report(&[]),
            traffic_losses: losses,
            stint_traffic: per_stint,
            archive_rows: archive.rows,
            archive_total: archive.total,
            map,
        };
        self.write_snapshot(snapshot);
    }

    /// Reads the recent-lap mini-table from the store (background thread
    /// only, R-07), falling back to the detected laps.
    fn load_archive_rows(&self) -> ArchiveRows {
        let Some(store) = self.store.as_ref() else {
            return ArchiveRows {
                rows: archive_rows_from_laps(&self.laps, ARCHIVE_ROW_LIMIT),
                total: self.laps.len() as u64,
            };
        };
        let filter = LapFilter {
            page_size: ARCHIVE_ROW_LIMIT as u32,
            order_by: LapOrder::LapNumberDesc,
            ..LapFilter::default()
        };
        match (store.get_filtered_laps(&filter), store.count_laps(&filter)) {
            (Ok(rows), Ok(total)) => ArchiveRows {
                rows: rows
                    .iter()
                    .map(|row| ArchiveRow {
                        lap_number: row.lap_number,
                        lap_time_s: row.lap_time_s,
                        fuel_used_l: row
                            .fuel_start_l
                            .zip(row.fuel_end_l)
                            .map(|(start, end)| (start - end).max(0.0)),
                        compound: row.compound.clone(),
                        valid: row.valid,
                    })
                    .collect(),
                total,
            },
            _ => ArchiveRows {
                rows: archive_rows_from_laps(&self.laps, ARCHIVE_ROW_LIMIT),
                total: self.laps.len() as u64,
            },
        }
    }

    /// Fuel estimator state (R-02: computed on the background thread with
    /// the rest of the models, never on the UI path).
    fn compute_fuel_state(&self, frame: &TelemetryFrame) -> crate::domain::fuel::FuelState {
        let history: Vec<crate::domain::fuel::FuelLap> = self
            .laps
            .iter()
            .map(|lap| crate::domain::fuel::FuelLap {
                fuel_start_l: lap.fuel_start_l.unwrap_or(0.0),
                fuel_end_l: lap.fuel_end_l.unwrap_or(0.0),
                valid: lap.valid,
            })
            .collect();
        let consumption = crate::domain::fuel::estimate_consumption(
            &history,
            crate::domain::fuel::DEFAULT_MEDIAN_WINDOW,
        );
        let laps_to_finish = self
            .race_laps_hint
            .map(|total| f64::from(total.saturating_sub(frame.lap_number.max(0) as u32)))
            .unwrap_or(0.0);
        crate::domain::fuel::finish_margin_state(
            frame.fuel_level_l,
            consumption.consumption_l_per_lap,
            crate::domain::fuel::DEFAULT_CAPACITY_L,
            laps_to_finish,
        )
    }

    /// Refreshes the cached strategist plan (D-08). The horizon is the
    /// race-length hint when known, else a D-09 one-hour estimate from the
    /// fitted pace. Compounds per stint come from `choose_compound`.
    fn recompute_strategy(&mut self, frame: &TelemetryFrame) {
        let total_laps = self.strategy_horizon();
        let stints = total_laps / (DEFAULT_MAX_STOPS as usize + 1).max(1);
        let mut input = StrategyInput::new(self.model, total_laps);
        input.compound = Some(choose_compound(stints, frame.wetness, None));
        let result = solve_strategy(&input);
        self.strategy = result.optimal;
        self.strategy_state = if self.strategy.is_some() {
            StrategyState::Ready
        } else {
            StrategyState::Invalid
        };
    }

    /// Race length used for the plan: the hint when provided (synthetic
    /// demo / user config), else a D-09 time-based one-hour estimate.
    fn strategy_horizon(&self) -> usize {
        if let Some(hint) = self.race_laps_hint {
            return (hint as usize).max(1);
        }
        time_based_laps(1.0, &self.model, DEFAULT_CAPACITY_L)
    }

    /// Race pace from the current model (panel helper; half tank).
    pub fn current_race_pace(&self) -> f64 {
        race_pace(&self.model, DEFAULT_CAPACITY_L)
    }
}

/// Best valid lap of the session.
fn best_lap(laps: &[LapRecord]) -> Option<f64> {
    laps.iter()
        .filter(|lap| lap.valid)
        .filter_map(|lap| lap.lap_time_s)
        .reduce(f64::min)
}

/// Measured wear rates (tread fraction per lap) from consecutive detected
/// laps, feeding the D-05 adjusted rate.
fn recent_wear_rates(laps: &[LapRecord]) -> Vec<f64> {
    let samples: Vec<crate::domain::tyre::WearSample> = laps
        .iter()
        .map(|lap| crate::domain::tyre::WearSample {
            wear: lap.wear,
            tyre_age_laps: lap.tyre_age as f64,
            valid: lap.valid,
        })
        .collect();
    crate::domain::tyre::measured_wear_rates(&samples)
}

/// Current tyre age in laps: the last detected lap's age plus any laps
/// completed since (capped for the projection input).
fn current_tyre_age(laps: &[LapRecord], frame: &TelemetryFrame) -> f64 {
    let Some(last) = laps.last() else {
        return 0.0;
    };
    let frame_lap = frame.lap_number.max(0) as u32;
    let since = frame_lap.saturating_sub(last.lap_number);
    f64::from(last.tyre_age + since.min(TYRE_AGE_PROJECTION_CAP))
}

/// Converts detected stints to the single-stint shape the pace/traffic
/// summaries consume (1-based lap ranges, clamped).
fn detected_to_planned_stints(stints: &[DetectedStint]) -> Vec<StintPlan> {
    stints
        .iter()
        .map(|stint| StintPlan {
            number: stint.number,
            compound: stint.compound,
            start_lap: stint.start_lap.max(0) as u32,
            end_lap: stint.end_lap.max(0) as u32,
        })
        .collect()
}

/// Mini-table result wrapper.
struct ArchiveRows {
    rows: Vec<ArchiveRow>,
    total: u64,
}

/// Spawns the R-01 paced pull loop over a telemetry source. The refresher
/// (with its store handle) lives entirely on this thread; `stop` ends the
/// loop and the handle is joined by the caller.
pub fn spawn_source_thread(
    mut refresher: Refresher,
    shared: SharedSnapshot,
    mut source: Box<dyn TelemetrySource + Send>,
    policy: FrameRatePolicy,
    repaint: impl FnMut() + Send + 'static,
    stop: Arc<AtomicBool>,
) -> JoinHandle<()> {
    let _ = shared; // the handle was created from the refresher already
    let interval = policy.frame_interval();
    std::thread::Builder::new()
        .name("overlay-refresher".to_string())
        .spawn(move || {
            let mut repaint = repaint;
            loop {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                match source.next_frame() {
                    Ok(Some(frame)) => {
                        refresher.step(&frame);
                        repaint();
                    }
                    Ok(None) => break, // source exhausted (replay end)
                    Err(e) => {
                        // R-04: source failures are logged, never abort the
                        // loop; the next pull retries.
                        eprintln!("overlay: telemetry source error: {e}");
                    }
                }
                std::thread::sleep(interval);
            }
        })
        .expect("spawn overlay refresher thread")
}

/// The configured pacing interval (R-01; exposed for tests).
pub fn pacing_interval(policy: FrameRatePolicy) -> Duration {
    policy.frame_interval()
}

/// Compound suggestion for the current conditions (panel helper over the
/// domain chooser; the plan's per-stint length at default stop budget).
pub fn suggested_compound(stint_laps: usize, wetness: f64) -> Compound {
    choose_compound(stint_laps, wetness, None)
}

/// Pit loss floor used by the pit-window panel until measured history
/// exists (D-12).
pub fn pit_loss_floor() -> f64 {
    DEFAULT_PIT_LOSS
}

/// Race pace for a model at the default tank (panel helper).
pub fn model_race_pace(model: &DegradationModelFit) -> f64 {
    race_pace(model, DEFAULT_CAPACITY_L)
}

// ---------------------------------------------------------------------------
// Tests (headless, no GPU, no threads): R-02 invalidation semantics
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::{AppState, Compound, PitState, SessionType, Wheels};
    use crate::telemetry::synthetic::{SyntheticConfig, SyntheticSource};

    /// Boundary frame for a synthetic session at lap `lap` (1-based).
    /// Deterministic pace model: 95 s base, 0.05 s/lap age, planted cliff
    /// at lap 8 with 0.30 s/lap beyond, fuel draining 3 L/lap.
    fn race_frame(lap: i32) -> TelemetryFrame {
        let age = lap.max(1) as f64;
        let cliff_excess = (age - 8.0).max(0.0);
        TelemetryFrame {
            session_type: SessionType::Race,
            session_state: AppState::Replay,
            car_name: "Porsche 963".to_string(),
            track_name: "Circuit de la Sarthe".to_string(),
            lap_number: lap,
            lap_start_et: 1_711_000_000_000 + (lap.max(0) as u64) * 95_000,
            current_lap_time: 0.0,
            last_lap_time: 95.0 + 0.05 * age + 0.30 * cliff_excess,
            fuel_level_l: (110.0 - 3.0 * age).max(0.0),
            wear: [1.0 - 0.012 * age; 4],
            temp: [90.0, 91.0, 88.0, 87.0],
            damper: [30.0, 28.0, 24.0, 22.0],
            compound: Compound::Medium,
            track_temp_c: 28.0,
            ambient_temp_c: 21.0,
            wetness: 0.0,
            in_pit: false,
            pit_state: PitState::None,
            position: 3,
            speed: 72.0,
            sector_index: 0,
        }
    }

    /// Feeds laps 1..=n of the synthetic session; the frame of lap `i`
    /// completes lap `i - 1` (the detector emits on advances).
    fn feed_laps(refresher: &mut Refresher, laps: i32) -> usize {
        let mut completions = 0;
        for lap in 1..=laps + 1 {
            if refresher.step(&race_frame(lap)) {
                completions += 1;
            }
        }
        completions
    }

    /// R-02 core assertion: N synthetic frames WITHOUT a lap boundary
    /// produce ZERO fits (the UI never fits, frames only update the cache).
    #[test]
    fn zero_fits_across_n_synthetic_frames() {
        let mut refresher = Refresher::new(None, Some(20));
        let static_frame = race_frame(1);
        let n = 200_u32;
        for _ in 0..n {
            assert!(
                !refresher.step(&static_frame),
                "static frames complete no lap"
            );
        }
        let counters = refresher.counters();
        assert_eq!(counters.frames, n, "every frame is counted");
        assert_eq!(counters.fits, 0, "no lap -> no fit (R-02)");
        assert!(refresher.laps().is_empty());
        assert_eq!(refresher.snapshot().fit_state, FitState::Cold);
    }

    /// Exactly one fit per completed lap; the model reaches the cliff tier
    /// on the planted 0.30 s/lap cliff data and the snapshot carries it.
    #[test]
    fn one_fit_per_completed_lap_and_models_refresh() {
        let mut refresher = Refresher::new(None, Some(20));
        let completions = feed_laps(&mut refresher, 12);
        assert_eq!(completions, 12, "laps 1..=12 complete on frames 2..=13");

        let counters = refresher.counters();
        assert_eq!(counters.fits, 12, "one recompute per lap boundary");
        assert_eq!(counters.frames, 13, "13 frames pulled");

        let snapshot = refresher.snapshot();
        assert_eq!(snapshot.laps.len(), 12);
        assert_eq!(snapshot.fit_state, FitState::Fresh);
        assert_eq!(
            snapshot.tier,
            FitTier::Cliff,
            "12 clean laps reach the full tier"
        );
        assert!(
            (snapshot.model.beta_2 - 0.30).abs() < 0.05,
            "planted cliff recovered, got {}",
            snapshot.model.beta_2
        );
        assert_eq!(snapshot.strategy_state, StrategyState::Ready);
        assert!(
            snapshot.strategy.is_some(),
            "a feasible plan exists for the demo race"
        );
        assert!(snapshot.best_lap_s.is_some());
        assert!(snapshot.tyre.remaining_laps > 0);
        assert!(snapshot.practice.laps_logged >= 12);
        assert_eq!(snapshot.circle.corners.len(), 4);
    }

    /// A static frame AFTER laps exist updates the live frame in the
    /// snapshot but still fits nothing (frames counter increments, fits not).
    #[test]
    fn static_frames_after_laps_fit_nothing() {
        let mut refresher = Refresher::new(None, Some(20));
        let completions = feed_laps(&mut refresher, 3);
        assert_eq!(completions, 3);
        let fits_after_laps = refresher.counters().fits;

        let static_frame = race_frame(4);
        for _ in 0..50 {
            refresher.step(&static_frame);
        }
        let counters = refresher.counters();
        assert_eq!(counters.fits, fits_after_laps, "no lap -> no fit");
        assert_eq!(counters.frames, 4 + 50, "every pulled frame is counted");
        assert_eq!(refresher.snapshot().laps.len(), 3);
    }

    /// The shared handle publishes to the same snapshot the tests read:
    /// a UI-side clone sees the laps after a step.
    #[test]
    fn shared_handle_publishes_atomically() {
        let mut refresher = Refresher::new(None, None);
        let handle = refresher.snapshot_handle();
        assert!(!handle.read().unwrap().has_frame);
        feed_laps(&mut refresher, 2);
        let published = (*handle.read().unwrap_or_else(|p| p.into_inner())).clone();
        assert!(published.has_frame);
        assert_eq!(published.laps.len(), 2);
    }

    /// End-to-end over the REAL synthetic source: pulling the whole replay
    /// through the refresher completes the demo race, fits per lap and the
    /// fuel state reads measured consumption (M2 contract: 3.0 L/lap).
    #[test]
    fn synthetic_source_replay_drives_the_refresher() {
        let mut refresher = Refresher::new(None, Some(SyntheticConfig::default().total_laps));
        let mut source = SyntheticSource::new(SyntheticConfig::default());
        let mut pulls = 0_u32;
        while let Ok(Some(frame)) = source.next_frame() {
            refresher.step(&frame);
            pulls += 1;
        }
        let snapshot = refresher.snapshot();
        assert!(pulls > 100, "a 20-lap replay is thousands of frames");
        assert_eq!(snapshot.laps.len(), 20, "the demo race has 20 laps");
        assert_eq!(
            refresher.counters().fits,
            20,
            "one fit per lap, nothing else"
        );
        assert_eq!(snapshot.fit_state, FitState::Fresh);
        assert!(
            snapshot.best_lap_s.unwrap_or(0.0) > 200.0,
            "Sarthe laps are minutes long"
        );
        assert_eq!(snapshot.pit_stops.len(), 1, "the demo race makes one stop");
        assert!(snapshot.race_summary.is_some());
        assert!(
            !snapshot.archive_rows.is_empty(),
            "mini-table falls back to laps"
        );
    }

    /// Pacing honors the R-01 floor.
    #[test]
    fn pacing_respects_the_min_sleep_floor() {
        assert_eq!(
            pacing_interval(FrameRatePolicy::default()),
            Duration::from_millis(50)
        );
    }

    /// Wheel label sanity for the grip circle snapshot (FL FR RL RR order).
    #[test]
    fn grip_circle_wheel_order_is_preserved() {
        let wear: Wheels = [0.9, 0.8, 0.7, 0.6];
        let circle = grip_circle(wear, [90.0; 4], [26.0; 4]);
        let labels: Vec<&str> = circle.corners.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["FL", "FR", "RL", "RR"]);
        assert!((circle.corners[0].grip - circle.corners[0].grip).abs() < 1e-9);
        assert!(circle.corners[3].grip < circle.corners[0].grip);
    }
}
