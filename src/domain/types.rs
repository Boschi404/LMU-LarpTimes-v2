// src/domain/types.rs
//! Frozen domain core: types, enums and every D-rule constant (PART C).
//!
//! Pure module: no I/O, no UI, fully deterministic (R-09). All D-rule
//! constants live here and nowhere else (R-06). Values are SI-ish per
//! R-03: seconds, litres, Celsius, 0.0-1.0 fractions, m/s. The only place
//! unit conversion happens is `crate::units`.

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Wheel vectors: fixed order everywhere (FL, FR, RL, RR)
// ---------------------------------------------------------------------------

/// Per-wheel `[f64; 4]` vector; the order is always FL, FR, RL, RR.
pub type Wheels = [f64; 4];

/// Number of entries in every per-wheel vector.
pub const WHEEL_COUNT: usize = 4;
/// Human labels for the fixed wheel order (FL, FR, RL, RR).
pub const WHEEL_LABELS: [&str; WHEEL_COUNT] = ["FL", "FR", "RL", "RR"];
/// Front-left index in a per-wheel vector.
pub const WHEEL_FL: usize = 0;
/// Front-right index in a per-wheel vector.
pub const WHEEL_FR: usize = 1;
/// Rear-left index in a per-wheel vector.
pub const WHEEL_RL: usize = 2;
/// Rear-right index in a per-wheel vector.
pub const WHEEL_RR: usize = 3;

// ---------------------------------------------------------------------------
// D-03: tyre wear rates (tread fraction per lap, per compound)
// ---------------------------------------------------------------------------

/// D-03 Soft wear rate: tread fraction lost per lap.
pub const WEAR_RATE_SOFT: f64 = 0.10;
/// D-03 Medium wear rate: tread fraction lost per lap.
pub const WEAR_RATE_MEDIUM: f64 = 0.065;
/// D-03 Hard wear rate: tread fraction lost per lap.
pub const WEAR_RATE_HARD: f64 = 0.04;
/// D-03 Wet wear rate: tread fraction lost per lap.
pub const WEAR_RATE_WET: f64 = 0.08;
/// D-03 Intermediate wear rate: tread fraction lost per lap.
pub const WEAR_RATE_INTERMEDIATE: f64 = 0.07;

// ---------------------------------------------------------------------------
// D-07: tyre temperature status windows (laps of tyre age)
// ---------------------------------------------------------------------------

/// D-07 Soft optimal temperature window `(low, high)`, in laps.
pub const TEMP_WINDOW_SOFT: (i32, i32) = (2, 3);
/// D-07 Medium optimal temperature window `(low, high)`, in laps.
pub const TEMP_WINDOW_MEDIUM: (i32, i32) = (2, 4);
/// D-07 Hard optimal temperature window `(low, high)`, in laps.
pub const TEMP_WINDOW_HARD: (i32, i32) = (2, 5);
/// D-07 Wet optimal temperature window `(low, high)`, in laps.
pub const TEMP_WINDOW_WET: (i32, i32) = (2, 3);
/// D-07 Intermediate optimal temperature window `(low, high)`, in laps.
pub const TEMP_WINDOW_INTERMEDIATE: (i32, i32) = (2, 3);
/// D-07: the "hot" band extends this many laps beyond the window high end.
pub const TEMP_HOT_MARGIN_LAPS: i32 = 2;

// ---------------------------------------------------------------------------
// D-04: track temperature factors applied to wear rates
// ---------------------------------------------------------------------------

/// D-04 threshold: track temperature above this (Celsius) counts as very hot.
pub const TEMP_THRESHOLD_VERY_HOT_C: f64 = 40.0;
/// D-04 wear factor above the very-hot threshold.
pub const TEMP_FACTOR_VERY_HOT: f64 = 1.30;
/// D-04 threshold: track temperature above this (Celsius) counts as hot.
pub const TEMP_THRESHOLD_HOT_C: f64 = 35.0;
/// D-04 wear factor above the hot threshold.
pub const TEMP_FACTOR_HOT: f64 = 1.15;
/// D-04 threshold: track temperature below this (Celsius) counts as cool.
pub const TEMP_THRESHOLD_COOL_C: f64 = 15.0;
/// D-04 wear factor below the cool threshold.
pub const TEMP_FACTOR_COOL: f64 = 0.85;
/// D-04 threshold: track temperature below this (Celsius) counts as very cool.
pub const TEMP_THRESHOLD_VERY_COOL_C: f64 = 10.0;
/// D-04 wear factor below the very-cool threshold.
pub const TEMP_FACTOR_VERY_COOL: f64 = 0.75;
/// D-04 wear factor in the neutral band (between the hot and cool bands).
pub const TEMP_FACTOR_NEUTRAL: f64 = 1.0;

// ---------------------------------------------------------------------------
// D-01/D-02: degradation model and robust fit tuning
// ---------------------------------------------------------------------------

/// D-02 default fuel effect (n < 5 laps): seconds per litre.
pub const DEFAULT_ALPHA: f64 = 0.04;
/// D-02 default tyre-age effect (n < 5 laps): seconds per lap of age.
pub const DEFAULT_BETA1: f64 = 0.05;
/// D-02 default cliff effect (n < 5 laps): seconds per lap, disabled.
pub const DEFAULT_BETA2: f64 = 0.0;
/// D-02 default cliff lap: sentinel meaning "no cliff within any stint".
pub const DEFAULT_CLIFF: f64 = 999.0;
/// D-02/v1 default base lap time (seconds) used before any fit exists.
pub const DEFAULT_MODEL_BASE_TIME: f64 = 95.0;
/// D-02 tier boundary: at least this many laps enable the linear fit.
pub const TIER_MIN_DEFAULT: usize = 5;
/// D-02 tier boundary: at least this many laps enable the full cliff fit.
pub const TIER_MIN_FULL: usize = 10;
/// D-02 Huber loss transition point between quadratic and linear regions.
pub const HUBER_DELTA: f64 = 1.35;
/// D-02 IRLS convergence tolerance on the parameter update.
pub const IRLS_TOL: f64 = 1e-6;
/// D-02 IRLS hard iteration cap (guarantees deterministic termination).
pub const IRLS_MAX_ITER: u32 = 100;

// ---------------------------------------------------------------------------
// D-05/D-06: cliff threshold and recent-rate window
// ---------------------------------------------------------------------------

/// D-05 remaining tread fraction at or below which the cliff is reached.
pub const CLIFF_THRESHOLD: f64 = 0.30;
/// D-05 window (in laps) for the recent mean wear rate.
pub const RECENT_LAPS_WINDOW: usize = 3;

// ---------------------------------------------------------------------------
// D-08/D-09: strategist and time-based races
// ---------------------------------------------------------------------------

/// D-08 default pit-stop budget for the strategy dynamic program.
pub const DEFAULT_MAX_STOPS: u32 = 3;
/// D-09 pace fallback (seconds per lap) when no model exists yet.
pub const FALLBACK_PACE_S: f64 = 100.0;
/// D-09: race pace is predicted at this fraction of tank capacity.
pub const HALF_TANK_FRACTION: f64 = 0.5;

// ---------------------------------------------------------------------------
// D-12: lap validity, pit loss floor, fuel/anomaly fallbacks
// ---------------------------------------------------------------------------

/// D-12 laps shorter than this (seconds) are discarded as invalid.
pub const MIN_LAP_TIME: f64 = 20.0;
/// D-12 pit-loss floor (seconds) when no clean pit history exists.
pub const DEFAULT_PIT_LOSS: f64 = 30.0;
/// Fuel consumption fallback (litres per lap) when no history exists.
pub const DEFAULT_CONSUMPTION_L_PER_LAP: f64 = 3.2;
/// Fuel tank capacity fallback (litres).
pub const DEFAULT_CAPACITY_L: f64 = 110.0;
/// Anomaly detection (MAD): modified z-score cutoff for outlier laps.
pub const MAD_THRESHOLD: f64 = 3.5;

// ---------------------------------------------------------------------------
// Compound
// ---------------------------------------------------------------------------

/// All compounds in canonical (v1) order.
pub const COMPOUNDS: [Compound; 5] = [
    Compound::Soft,
    Compound::Medium,
    Compound::Hard,
    Compound::Wet,
    Compound::Intermediate,
];

/// D-03 wear-rate table, one entry per compound (tread fraction per lap).
pub const COMPOUND_WEAR_RATES: [(Compound, f64); 5] = [
    (Compound::Soft, WEAR_RATE_SOFT),
    (Compound::Medium, WEAR_RATE_MEDIUM),
    (Compound::Hard, WEAR_RATE_HARD),
    (Compound::Wet, WEAR_RATE_WET),
    (Compound::Intermediate, WEAR_RATE_INTERMEDIATE),
];

/// D-07 temperature-window table, one `(low, high)` entry per compound (laps).
pub const COMPOUND_TEMP_WINDOWS: [(Compound, (i32, i32)); 5] = [
    (Compound::Soft, TEMP_WINDOW_SOFT),
    (Compound::Medium, TEMP_WINDOW_MEDIUM),
    (Compound::Hard, TEMP_WINDOW_HARD),
    (Compound::Wet, TEMP_WINDOW_WET),
    (Compound::Intermediate, TEMP_WINDOW_INTERMEDIATE),
];

/// Tyre compound families; the D-03/D-07 tables key on this enum.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Compound {
    /// Softest dry compound: fastest, highest wear.
    #[default]
    Soft,
    /// Balanced dry compound.
    Medium,
    /// Hardest dry compound: slowest, lowest wear.
    Hard,
    /// Full wet tyre.
    Wet,
    /// Crossover wet/dry tyre.
    Intermediate,
}

impl Compound {
    /// Canonical name, matching the v1 wire format ("Soft", "Medium", ...).
    pub const fn as_str(self) -> &'static str {
        match self {
            Compound::Soft => "Soft",
            Compound::Medium => "Medium",
            Compound::Hard => "Hard",
            Compound::Wet => "Wet",
            Compound::Intermediate => "Intermediate",
        }
    }

    /// D-03 wear rate for this compound: tread fraction lost per lap.
    pub const fn wear_rate(self) -> f64 {
        match self {
            Compound::Soft => WEAR_RATE_SOFT,
            Compound::Medium => WEAR_RATE_MEDIUM,
            Compound::Hard => WEAR_RATE_HARD,
            Compound::Wet => WEAR_RATE_WET,
            Compound::Intermediate => WEAR_RATE_INTERMEDIATE,
        }
    }

    /// D-07 optimal temperature window `(low, high)` in laps of tyre age.
    pub const fn temp_window(self) -> (i32, i32) {
        match self {
            Compound::Soft => TEMP_WINDOW_SOFT,
            Compound::Medium => TEMP_WINDOW_MEDIUM,
            Compound::Hard => TEMP_WINDOW_HARD,
            Compound::Wet => TEMP_WINDOW_WET,
            Compound::Intermediate => TEMP_WINDOW_INTERMEDIATE,
        }
    }
}

/// Normalizes any simulator compound string to a [`Compound`].
///
/// Matching is case-insensitive and trims whitespace. Multi-word or
/// punctuated variants ("super soft", "ultra-soft") map to [`Compound::Soft`];
/// "inters"/"inter" map to [`Compound::Intermediate`]. Per D-03 any unknown
/// string falls back to [`Compound::Medium`].
pub fn normalize_compound(raw: &str) -> Compound {
    let token = raw.trim().to_ascii_lowercase();
    match token.as_str() {
        "soft" => return Compound::Soft,
        "medium" => return Compound::Medium,
        "hard" => return Compound::Hard,
        "wet" => return Compound::Wet,
        "intermediate" | "inters" => return Compound::Intermediate,
        _ => {}
    }
    // Heuristic pass: drop punctuation/spaces, then match LMU string variants.
    let compact: String = token
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    match compact.as_str() {
        "supersoft" | "ultrasoft" => Compound::Soft,
        "inter" | "inters" | "intermediate" => Compound::Intermediate,
        suffix if suffix.ends_with("soft") => Compound::Soft,
        // D-03: unknown compound falls back to Medium.
        _ => Compound::Medium,
    }
}

// ---------------------------------------------------------------------------
// D-04: track temperature factor
// ---------------------------------------------------------------------------

/// D-04 wear factor for a track temperature in degrees Celsius.
///
/// Strict comparisons, matching the v1 implementation: above the very-hot
/// threshold -> 1.30; above the hot threshold -> 1.15; below the very-cool
/// threshold -> 0.75; below the cool threshold -> 0.85; else neutral 1.0.
/// Boundary examples: 40.0 C is "hot" (1.15), 15.0 C is neutral (1.0),
/// 10.0 C is "cool" (0.85).
pub fn temp_factor(track_temp_c: f64) -> f64 {
    if track_temp_c > TEMP_THRESHOLD_VERY_HOT_C {
        TEMP_FACTOR_VERY_HOT
    } else if track_temp_c > TEMP_THRESHOLD_HOT_C {
        TEMP_FACTOR_HOT
    } else if track_temp_c < TEMP_THRESHOLD_VERY_COOL_C {
        TEMP_FACTOR_VERY_COOL
    } else if track_temp_c < TEMP_THRESHOLD_COOL_C {
        TEMP_FACTOR_COOL
    } else {
        TEMP_FACTOR_NEUTRAL
    }
}

// ---------------------------------------------------------------------------
// D-01/D-02: degradation model
// ---------------------------------------------------------------------------

/// D-01 degradation model fit: `lap_time = base_time + alpha*fuel_l
/// + beta_1*tyre_age + beta_2*max(0, tyre_age - cliff_lap)`.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct DegradationModelFit {
    /// Lap time in seconds at zero fuel and fresh tyres.
    pub base_time: f64,
    /// Fuel effect: seconds per litre.
    pub alpha: f64,
    /// Tyre-age effect: seconds per lap of age.
    pub beta_1: f64,
    /// Cliff effect: seconds per lap of age beyond `cliff_lap`.
    pub beta_2: f64,
    /// Tyre age (laps) where the cliff term kicks in; `DEFAULT_CLIFF`
    /// (999.0) means "no cliff within any realistic stint".
    pub cliff_lap: f64,
}

impl Default for DegradationModelFit {
    /// D-02 default model used before any fit exists (n < 5 laps).
    /// `base_time` should be re-derived from data via
    /// `mean(T) - alpha*mean(F) - beta_1*mean(A)` once laps exist.
    fn default() -> Self {
        DEFAULT_MODEL
    }
}

impl DegradationModelFit {
    /// D-01 prediction: lap time in seconds for the given tyre age and fuel.
    pub fn predict(&self, tyre_age: f64, fuel_l: f64) -> f64 {
        let cliff_excess = f64::max(0.0, tyre_age - self.cliff_lap);
        self.base_time + self.alpha * fuel_l + self.beta_1 * tyre_age + self.beta_2 * cliff_excess
    }
}

/// D-02 default model used before any fit exists (n < 5 laps).
pub const DEFAULT_MODEL: DegradationModelFit = DegradationModelFit {
    base_time: DEFAULT_MODEL_BASE_TIME,
    alpha: DEFAULT_ALPHA,
    beta_1: DEFAULT_BETA1,
    beta_2: DEFAULT_BETA2,
    cliff_lap: DEFAULT_CLIFF,
};

// ---------------------------------------------------------------------------
// Vocabulary enums shared across layers (v1 wire-compatible strings)
// ---------------------------------------------------------------------------

/// Session kind, v1 wire format: "practice" | "qualifying" | "race".
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "lowercase")]
pub enum SessionType {
    /// Free practice / testing.
    #[default]
    Practice,
    /// Qualifying sessions.
    Qualifying,
    /// Race sessions (including time-based races, D-09).
    Race,
}

impl SessionType {
    /// Canonical lowercase name, matching the v1 wire format.
    pub const fn as_str(self) -> &'static str {
        match self {
            SessionType::Practice => "practice",
            SessionType::Qualifying => "qualifying",
            SessionType::Race => "race",
        }
    }
}

/// App/session state machine, v1 wire format:
/// "disconnected" | "live" | "replay" | "review".
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "lowercase")]
pub enum AppState {
    /// No telemetry source connected.
    #[default]
    Disconnected,
    /// Live telemetry from the simulator.
    Live,
    /// Replaying recorded or synthetic telemetry.
    Replay,
    /// Reviewing stored sessions from the archive.
    Review,
}

impl AppState {
    /// Canonical lowercase name, matching the v1 wire format.
    pub const fn as_str(self) -> &'static str {
        match self {
            AppState::Disconnected => "disconnected",
            AppState::Live => "live",
            AppState::Replay => "replay",
            AppState::Review => "review",
        }
    }
}

/// Pit-lane state of the monitored car, v1 wire format:
/// "none" | "entering" | "stopped" | "exiting".
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "lowercase")]
pub enum PitState {
    /// On track, not in the pit lane.
    #[default]
    None,
    /// Crossing into the pit lane.
    Entering,
    /// Stopped in the pit box.
    Stopped,
    /// Leaving the pit lane back onto the track.
    Exiting,
}

impl PitState {
    /// Canonical lowercase name, matching the v1 wire format.
    pub const fn as_str(self) -> &'static str {
        match self {
            PitState::None => "none",
            PitState::Entering => "entering",
            PitState::Stopped => "stopped",
            PitState::Exiting => "exiting",
        }
    }
}

/// D-02 fit tier selected by lap count:
/// "default" | "linear" | "cliff".
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "lowercase")]
pub enum FitTier {
    /// n < `TIER_MIN_DEFAULT` laps: fixed D-02 defaults.
    #[default]
    Default,
    /// `TIER_MIN_DEFAULT` <= n < `TIER_MIN_FULL`: linear fit, no cliff.
    Linear,
    /// n >= `TIER_MIN_FULL`: full cliff fit.
    Cliff,
}

impl FitTier {
    /// Canonical lowercase name, matching the v1 wire format.
    pub const fn as_str(self) -> &'static str {
        match self {
            FitTier::Default => "default",
            FitTier::Linear => "linear",
            FitTier::Cliff => "cliff",
        }
    }
}

/// Degradation-model freshness, v1 wire format:
/// "cold" | "fitting" | "fresh" | "stale".
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "lowercase")]
pub enum FitState {
    /// No data yet; the D-02 default model applies.
    #[default]
    Cold,
    /// A fit is currently running on the background worker (R-02).
    Fitting,
    /// A fresh fit is cached and readable.
    Fresh,
    /// The cached fit predates the latest invalidation event.
    Stale,
}

impl FitState {
    /// Canonical lowercase name, matching the v1 wire format.
    pub const fn as_str(self) -> &'static str {
        match self {
            FitState::Cold => "cold",
            FitState::Fitting => "fitting",
            FitState::Fresh => "fresh",
            FitState::Stale => "stale",
        }
    }
}

/// Strategy computation state, v1 wire format:
/// "computing" | "ready" | "invalid".
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "lowercase")]
pub enum StrategyState {
    /// The strategist DP is running on the background worker (R-02).
    #[default]
    Computing,
    /// A valid plan is cached and readable.
    Ready,
    /// Inputs are infeasible or stale; no plan is offered.
    Invalid,
}

impl StrategyState {
    /// Canonical lowercase name, matching the v1 wire format.
    pub const fn as_str(self) -> &'static str {
        match self {
            StrategyState::Computing => "computing",
            StrategyState::Ready => "ready",
            StrategyState::Invalid => "invalid",
        }
    }
}

/// D-11-shaped input lap for the degradation fit and fuel estimator:
/// the fields the pure domain reads from one stored lap row.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct LapInput {
    /// Lap time in seconds (clean laps only are usable, D-12).
    pub lap_time_s: f64,
    /// Fuel in the tank at the start of the lap (litres).
    pub fuel_start_l: f64,
    /// Tyre age in laps at the start of the lap.
    pub tyre_age_laps: usize,
    /// False when the lap is flagged invalid (cut, off-track, incomplete).
    pub valid: bool,
}

// ---------------------------------------------------------------------------
// D-08 strategy plans (pit laps are 1-based)
// ---------------------------------------------------------------------------

/// One planned stint: a compound run over a 1-based, inclusive lap range.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct StintPlan {
    /// 1-based stint index within the plan (1, 2, 3, ...).
    pub number: u32,
    /// Compound fitted for this stint.
    pub compound: Compound,
    /// First lap of the stint, 1-based, inclusive.
    pub start_lap: u32,
    /// Last lap of the stint, 1-based, inclusive.
    pub end_lap: u32,
}

/// D-08 strategist output: one full-race plan (optimal or an alternative).
///
/// `pit_laps` are 1-based lap numbers after which the car pits; `stints`
/// carries the compound per stint (one more stint than pits, when pits > 0).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct StrategyPlan {
    /// Total race length in laps used when computing the plan.
    pub total_laps: u32,
    /// Total predicted race time in seconds for this plan.
    pub total_time_s: f64,
    /// 1-based lap numbers after which the plan pits, in order.
    pub pit_laps: Vec<u32>,
    /// Planned stints in order; compounds per stint.
    pub stints: Vec<StintPlan>,
    /// Number of pit stops in this plan (stints minus one when pits > 0).
    #[serde(default)]
    pub stops: usize,
    /// Fuel budget in laps used for the computation (D-08 `L_fuel`).
    #[serde(default)]
    pub fuel_laps: usize,
}

// ---------------------------------------------------------------------------
// D-10: telemetry frame (logical fields; adapters map sim data onto these)
// ---------------------------------------------------------------------------

/// D-10 logical telemetry frame: the single shape every source maps onto.
///
/// SI-ish units per R-03: seconds, litres, Celsius, m/s, 0.0-1.0 fractions.
/// Raw sim units (Kelvin temps, m/s speed) are converted only in
/// `crate::units` at the source boundary.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct TelemetryFrame {
    /// Session kind (practice / qualifying / race).
    pub session_type: SessionType,
    /// App session state (disconnected / live / replay / review).
    pub session_state: AppState,
    /// Car display name as reported by the sim.
    pub car_name: String,
    /// Track display name as reported by the sim.
    pub track_name: String,
    /// Current lap number (0-based while the first lap is running).
    pub lap_number: i32,
    /// Epoch milliseconds at which the current lap started.
    pub lap_start_et: u64,
    /// Seconds elapsed in the current lap so far.
    pub current_lap_time: f64,
    /// Completed lap time in seconds; 0.0 when no lap is complete yet.
    pub last_lap_time: f64,
    /// Fuel remaining in litres.
    pub fuel_level_l: f64,
    /// Tread fraction per wheel, 1.0 = new; order FL, FR, RL, RR.
    pub wear: Wheels,
    /// Per-wheel tyre temperature in Celsius; order FL, FR, RL, RR.
    pub temp: Wheels,
    /// Per-wheel damper deflection (sim passthrough); order FL, FR, RL, RR.
    pub damper: Wheels,
    /// Current tyre compound.
    pub compound: Compound,
    /// Track surface temperature in Celsius.
    pub track_temp_c: f64,
    /// Ambient air temperature in Celsius.
    pub ambient_temp_c: f64,
    /// Track wetness, 0.0 (dry) to 1.0 (fully wet).
    pub wetness: f64,
    /// True while the car is in the pit lane.
    pub in_pit: bool,
    /// Fine-grained pit-lane state.
    pub pit_state: PitState,
    /// 1-based race position; 0 = unknown.
    pub position: u32,
    /// Ground speed in m/s (SI per R-03); convert for display via
    /// `crate::units::speed_kmh`.
    pub speed: f64,
    /// 0-based sector index (0, 1, 2).
    pub sector_index: i32,
}

// ---------------------------------------------------------------------------
// Small numeric helpers shared by domain modules (v1 parity)
// ---------------------------------------------------------------------------

/// Clamps `value` into the inclusive range `[lo, hi]`.
pub fn clamp(value: f64, lo: f64, hi: f64) -> f64 {
    if value < lo {
        lo
    } else if value > hi {
        hi
    } else {
        value
    }
}

/// Arithmetic mean; an empty slice yields 0.0 (v1 parity).
pub fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.iter().sum::<f64>() / values.len() as f64
}

/// Median: middle element, or the mean of the two middle elements for even
/// lengths; an empty slice yields 0.0 (v1 parity). Sorts with
/// `f64::total_cmp` so ordering is deterministic even with NaN present.
pub fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 0 {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    } else {
        sorted[mid]
    }
}

// ---------------------------------------------------------------------------
// Tests (contract vectors T-V1 + unit coverage for this module)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// T-V1 contract tolerance: absolute, seconds.
    const TV1_TOLERANCE_S: f64 = 1e-9;
    /// Generic absolute tolerance for float comparisons in tests.
    const F64_TOLERANCE: f64 = 1e-9;

    /// T-V1 (exact contract vector).
    #[test]
    fn tv1_predict_exact() {
        let model = DegradationModelFit {
            base_time: 95.0,
            alpha: 0.04,
            beta_1: 0.05,
            beta_2: 0.30,
            cliff_lap: 8.0,
        };
        let predicted = model.predict(10.0, 40.0);
        assert!((predicted - 97.70).abs() < TV1_TOLERANCE_S);
    }

    /// D-01: the cliff term must vanish at and below the cliff lap.
    #[test]
    fn predict_cliff_term_starts_strictly_after_cliff_lap() {
        let model = DegradationModelFit {
            base_time: 95.0,
            alpha: 0.04,
            beta_1: 0.05,
            beta_2: 0.30,
            cliff_lap: 8.0,
        };
        let before = model.predict(4.0, 40.0);
        let at_cliff = model.predict(8.0, 40.0);
        assert!((before - 96.8).abs() < F64_TOLERANCE);
        assert!((at_cliff - 97.0).abs() < F64_TOLERANCE);
    }

    /// D-02: `Default` carries the default-tier constants.
    #[test]
    fn default_model_matches_d02_defaults() {
        let model = DegradationModelFit::default();
        assert_eq!(model.alpha, DEFAULT_ALPHA);
        assert_eq!(model.beta_1, DEFAULT_BETA1);
        assert_eq!(model.beta_2, DEFAULT_BETA2);
        assert_eq!(model.cliff_lap, DEFAULT_CLIFF);
        assert_eq!(model.base_time, DEFAULT_MODEL_BASE_TIME);
    }

    /// D-03: canonical compound names normalize exactly.
    #[test]
    fn normalize_compound_canonical_names() {
        assert_eq!(normalize_compound("soft"), Compound::Soft);
        assert_eq!(normalize_compound("MEDIUM"), Compound::Medium);
        assert_eq!(normalize_compound("Hard"), Compound::Hard);
        assert_eq!(normalize_compound(" wet "), Compound::Wet);
        assert_eq!(normalize_compound("INTERMEDIATE"), Compound::Intermediate);
    }

    /// Multi-word and abbreviated compound strings.
    #[test]
    fn normalize_compound_variants() {
        assert_eq!(normalize_compound("Super Soft"), Compound::Soft);
        assert_eq!(normalize_compound("ULTRA-SOFT"), Compound::Soft);
        assert_eq!(normalize_compound("ultrasoft"), Compound::Soft);
        assert_eq!(normalize_compound("inters"), Compound::Intermediate);
        assert_eq!(normalize_compound("Inter."), Compound::Intermediate);
    }

    /// D-03: unknown compounds fall back to Medium.
    #[test]
    fn normalize_compound_unknown_falls_back_to_medium() {
        assert_eq!(normalize_compound("bogus"), Compound::Medium);
        assert_eq!(normalize_compound(""), Compound::Medium);
        assert_eq!(normalize_compound("   "), Compound::Medium);
    }

    /// D-03: the wear-rate table and per-compound accessor agree.
    #[test]
    fn compound_wear_rates_match_d03() {
        for (compound, rate) in COMPOUND_WEAR_RATES {
            assert_eq!(compound.wear_rate(), rate);
        }
        assert_eq!(WEAR_RATE_SOFT, 0.10);
        assert_eq!(WEAR_RATE_MEDIUM, 0.065);
        assert_eq!(WEAR_RATE_HARD, 0.04);
        assert_eq!(WEAR_RATE_WET, 0.08);
        assert_eq!(WEAR_RATE_INTERMEDIATE, 0.07);
    }

    /// D-07: the window table and per-compound accessor agree.
    #[test]
    fn compound_temp_windows_match_d07() {
        for (compound, window) in COMPOUND_TEMP_WINDOWS {
            assert_eq!(compound.temp_window(), window);
        }
        assert_eq!(Compound::Soft.temp_window(), (2, 3));
        assert_eq!(Compound::Medium.temp_window(), (2, 4));
        assert_eq!(Compound::Hard.temp_window(), (2, 5));
        assert_eq!(Compound::Wet.temp_window(), (2, 3));
        assert_eq!(Compound::Intermediate.temp_window(), (2, 3));
    }

    /// D-04: factor selection incl. exact boundary semantics.
    #[test]
    fn temp_factor_matches_d04_boundaries() {
        assert_eq!(temp_factor(40.1), TEMP_FACTOR_VERY_HOT);
        assert_eq!(temp_factor(40.0), TEMP_FACTOR_HOT);
        assert_eq!(temp_factor(35.1), TEMP_FACTOR_HOT);
        assert_eq!(temp_factor(35.0), TEMP_FACTOR_NEUTRAL);
        assert_eq!(temp_factor(20.0), TEMP_FACTOR_NEUTRAL);
        assert_eq!(temp_factor(14.9), TEMP_FACTOR_COOL);
        assert_eq!(temp_factor(10.0), TEMP_FACTOR_COOL);
        assert_eq!(temp_factor(9.9), TEMP_FACTOR_VERY_COOL);
    }

    /// D-10: the frame survives a serde_json round-trip byte-exactly,
    /// with v1-compatible enum wire strings.
    #[test]
    fn telemetry_frame_serde_roundtrip() {
        let frame = TelemetryFrame {
            session_type: SessionType::Race,
            session_state: AppState::Live,
            car_name: "Porsche 963".to_string(),
            track_name: "Sebring".to_string(),
            lap_number: 12,
            lap_start_et: 1_700_000_000_000,
            current_lap_time: 45.5,
            last_lap_time: 95.25,
            fuel_level_l: 42.5,
            wear: [0.98, 0.97, 0.96, 0.95],
            temp: [90.0, 91.0, 92.0, 93.0],
            damper: [1.5, 1.4, 1.3, 1.2],
            compound: Compound::Medium,
            track_temp_c: 38.0,
            ambient_temp_c: 26.0,
            wetness: 0.0,
            in_pit: false,
            pit_state: PitState::None,
            position: 3,
            speed: 72.5,
            sector_index: 1,
        };
        let json = serde_json::to_string(&frame).unwrap();
        let back: TelemetryFrame = serde_json::from_str(&json).unwrap();
        assert_eq!(frame, back);
        assert!(json.contains("\"session_type\":\"race\""));
        assert!(json.contains("\"compound\":\"Medium\""));
        assert!(json.contains("\"pit_state\":\"none\""));
    }

    /// Strategy plans survive a serde_json round-trip.
    #[test]
    fn strategy_plan_serde_roundtrip() {
        let plan = StrategyPlan {
            total_laps: 10,
            total_time_s: 950.0,
            stops: 1,
            fuel_laps: 34,
            pit_laps: vec![5],
            stints: vec![
                StintPlan {
                    number: 1,
                    compound: Compound::Soft,
                    start_lap: 1,
                    end_lap: 5,
                },
                StintPlan {
                    number: 2,
                    compound: Compound::Medium,
                    start_lap: 6,
                    end_lap: 10,
                },
            ],
        };
        let json = serde_json::to_string(&plan).unwrap();
        let back: StrategyPlan = serde_json::from_str(&json).unwrap();
        assert_eq!(plan, back);
    }

    /// clamp/mean/median keep the v1 semantics (empty -> 0.0, even median).
    #[test]
    fn stat_helpers_match_v1_semantics() {
        assert_eq!(clamp(5.0, 0.0, 1.0), 1.0);
        assert_eq!(clamp(-1.0, 0.0, 1.0), 0.0);
        assert_eq!(clamp(0.5, 0.0, 1.0), 0.5);
        assert_eq!(mean(&[]), 0.0);
        assert!((mean(&[1.0, 2.0, 3.0]) - 2.0).abs() < F64_TOLERANCE);
        assert_eq!(median(&[]), 0.0);
        assert!((median(&[3.0, 1.0]) - 2.0).abs() < F64_TOLERANCE);
        assert!((median(&[3.0, 1.0, 2.0]) - 2.0).abs() < F64_TOLERANCE);
    }
}
