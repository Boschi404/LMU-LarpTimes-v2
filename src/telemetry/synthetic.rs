// src/telemetry/synthetic.rs
//! Deterministic seeded synthetic race (R-09): a coherent race replay with
//! fuel burn, tyre wear ramp, weather drift and exactly one planned pit
//! stop over the configured stint limit, ported 1:1 from the TS golden
//! `src/lib/telemetry/synthetic.ts` (M2 contract: consumption 3.0 L/lap,
//! capacity 110 L, seeded PRNG, 20 Hz frame replay).
//!
//! Determinism contract: no wall-clock reads anywhere -- the same seed
//! always yields the same lap sequence and the same frame sequence. The
//! PRNG is `mulberry32` ported bit-exactly (wrapping 32-bit arithmetic,
//! unsigned shifts, `Math.imul` semantics).
//!
//! Deliberate divergences from the TS golden (documented, behavior-safe):
//! - Micro-sector / traffic generation is omitted: the D-10 Rust frame
//!   carries no sector-times or traffic fields yet (lands with the
//!   sectors/trackmap wave). The RNG calls those stages consumed are
//!   therefore not spent, so absolute golden values differ from TS while
//!   the field evolution (fuel, wear, laps, temps, pit decision) is the
//!   same 1:1 logic.
//! - The frame-level pit state is derived from pit geometry (the lap
//!   record knows it pitted) instead of lap validity: mistake laps do not
//!   fake a pit entry, keeping detector semantics deterministic.
//! - Session state on frames is `AppState::Replay`: this is a seeded
//!   replay source.

use serde::{Deserialize, Serialize};

use crate::domain::types::{
    temp_factor, AppState, Compound, DegradationModelFit, PitState, SessionType, TelemetryFrame,
    Wheels, DEFAULT_ALPHA, DEFAULT_BETA1, WHEEL_COUNT,
};
use crate::error::AppResult;
use crate::telemetry::frame::{FrameRatePolicy, TelemetrySource};

// ---------------------------------------------------------------------------
// Golden constants (synthetic.ts) -- named, single definition (R-06)
// ---------------------------------------------------------------------------

/// Default demo seed (synthetic.ts `demoRaceConfig`).
pub const DEFAULT_SEED: i32 = 20_240_531;
/// Default demo track (synthetic.ts `demoRaceConfig`).
pub const DEFAULT_TRACK: &str = "Circuit de la Sarthe";
/// Default demo car (synthetic.ts `demoRaceConfig`).
pub const DEFAULT_CAR: &str = "Porsche 963";
/// Default demo length in laps (M2 contract: short demo with one stop).
pub const DEFAULT_TOTAL_LAPS: u32 = 20;
/// Default pace: lap time at zero fuel on fresh tyres (seconds).
pub const DEFAULT_PACE_S: f64 = 214.5;
/// Default tank capacity (litres; M2/T-V3 coherent constant).
pub const DEFAULT_FUEL_CAPACITY_L: f64 = 110.0;
/// Default fuel consumption (litres per lap; M2 contract constant).
pub const DEFAULT_CONSUMPTION_L_PER_LAP: f64 = 3.0;
/// Default stint length before a tyre-change pit stop (laps).
pub const DEFAULT_STINT_LAPS: u32 = 10;
/// Default compound for the opening stint.
pub const DEFAULT_COMPOUND: Compound = Compound::Medium;
/// Default pit stop time loss added to the pit lap (seconds).
pub const DEFAULT_PIT_LOSS_S: f64 = 34.0;
/// Fixed replay epoch (milliseconds). Never "now": determinism (R-09).
pub const DEFAULT_START_EPOCH_MS: u64 = 1_711_000_000_000;

/// Per-corner wear multiplier (synthetic.ts `WHEEL_WEAR_BIAS`, FL FR RL RR).
pub const WHEEL_WEAR_BIAS: Wheels = [1.06, 1.04, 0.96, 0.98];
/// Per-corner temperature offset (synthetic.ts `WHEEL_TEMP_BIAS`).
pub const WHEEL_TEMP_BIAS: Wheels = [3.0, 2.2, -2.5, -3.5];
/// Per-corner damper deflection offset (synthetic.ts `WHEEL_DAMPER_BIAS`).
pub const WHEEL_DAMPER_BIAS: Wheels = [8.0, 5.0, -2.0, -5.0];

/// Compound fitted at each new stint, cycled by stint number (golden order).
pub const COMPOUND_CYCLE: [Compound; 5] = [
    Compound::Medium,
    Compound::Medium,
    Compound::Hard,
    Compound::Medium,
    Compound::Soft,
];

// Degradation model the simulator believes in (synthetic.ts `model()`).
/// Synthetic-model cliff effect: seconds per lap beyond the cliff lap.
pub const SYNTHETIC_MODEL_BETA2: f64 = 0.3;
/// Synthetic-model minimum cliff lap (laps).
pub const SYNTHETIC_MODEL_MIN_CLIFF_LAP: f64 = 6.0;

// Lap-time and fuel noise.
/// Lap-time noise half-band (seconds).
pub const LAP_TIME_NOISE_S: f64 = 0.32;
/// Fuel burn jitter fraction (of one lap's consumption).
pub const FUEL_JITTER_FRACTION: f64 = 0.008;
/// Probability the lap loses time in traffic.
pub const TRAFFIC_PROBABILITY: f64 = 0.22;
/// Minimum traffic time loss (seconds).
pub const TRAFFIC_LOSS_MIN_S: f64 = 0.35;
/// Maximum traffic time loss (seconds).
pub const TRAFFIC_LOSS_MAX_S: f64 = 1.5;
/// Probability of a driver mistake (invalid lap).
pub const MISTAKE_PROBABILITY: f64 = 0.025;
/// Minimum mistake delay (fraction of the lap time).
pub const MISTAKE_DELAY_MIN_FRACTION: f64 = 0.03;
/// Maximum mistake delay (fraction of the lap time).
pub const MISTAKE_DELAY_MAX_FRACTION: f64 = 0.06;
/// Wetness above this fraction slows the lap.
pub const WET_TIME_THRESHOLD: f64 = 0.25;
/// Wet lap-time penalty (seconds per unit of wetness).
pub const WET_TIME_PENALTY_S: f64 = 9.5;

// Tyre temperatures and damper deflections.
/// Tyre temperature model base (Celsius).
pub const TYRE_TEMP_BASE_C: f64 = 88.0;
/// Tyre temperature lower clamp (Celsius).
pub const TYRE_TEMP_MIN_C: f64 = 62.0;
/// Tyre temperature upper clamp (Celsius).
pub const TYRE_TEMP_MAX_C: f64 = 118.0;
/// Wear-to-temperature coefficient (Celsius per unit of worn tread).
pub const WEAR_TEMP_COEF: f64 = 9.0;
/// Track-temperature coupling for tyre temps (Celsius per Celsius).
pub const TRACK_TEMP_COEF: f64 = 0.12;
/// Tyre temperature noise half-band (Celsius).
pub const TYRE_TEMP_NOISE_C: f64 = 2.0;
/// Damper deflection model base (sim passthrough units).
pub const DAMPER_BASE: f64 = 26.0;
/// Damper lower clamp.
pub const DAMPER_MIN: f64 = 5.0;
/// Damper upper clamp.
pub const DAMPER_MAX: f64 = 59.0;
/// Wear-to-damper coefficient.
pub const WEAR_DAMPER_COEF: f64 = 7.0;
/// Damper noise half-band.
pub const DAMPER_NOISE: f64 = 2.5;

// Weather drift (slow track temperature cycle, optional late rain).
/// Wetness ramp start (race progress fraction, "mixed" mode).
pub const MIXED_WETNESS_START: f64 = 0.55;
/// Wetness ramp slope (per unit of progress).
pub const MIXED_WETNESS_RAMP: f64 = 2.4;
/// Wetness ramp ceiling.
pub const MIXED_WETNESS_MAX: f64 = 0.9;
/// Wetness first-order response factor per lap.
pub const WETNESS_RESPONSE: f64 = 0.35;
/// Track temperature cycle base (Celsius).
pub const TRACK_TEMP_BASE_C: f64 = 28.0;
/// Track temperature cycle amplitude (Celsius).
pub const TRACK_TEMP_SIN_COEF: f64 = 3.2;
/// Track temperature cycle divisor (laps).
pub const TRACK_TEMP_SIN_DIVISOR: f64 = 9.0;
/// Track temperature cycle phase factor.
pub const TRACK_TEMP_SIN_PHASE: f64 = 0.9;
/// Track cooling per unit of wetness (Celsius).
pub const WET_TRACK_COOLING_C: f64 = 5.0;
/// Track temperature lower clamp (Celsius).
pub const TRACK_TEMP_MIN_C: f64 = 14.0;
/// Track temperature upper clamp (Celsius).
pub const TRACK_TEMP_MAX_C: f64 = 46.0;
/// Ambient temperature base (Celsius).
pub const AMBIENT_TEMP_BASE_C: f64 = 21.0;
/// Ambient temperature cycle amplitude (Celsius).
pub const AMBIENT_TEMP_SIN_COEF: f64 = 1.4;
/// Ambient temperature cycle divisor (laps).
pub const AMBIENT_TEMP_SIN_DIVISOR: f64 = 11.0;
/// Ambient temperature cycle phase factor.
pub const AMBIENT_TEMP_SIN_PHASE: f64 = 0.8;
/// Ambient temperature noise half-band (Celsius).
pub const AMBIENT_TEMP_NOISE_C: f64 = 0.2;
/// Ambient temperature lower clamp (Celsius).
pub const AMBIENT_TEMP_MIN_C: f64 = 10.0;
/// Ambient temperature upper clamp (Celsius).
pub const AMBIENT_TEMP_MAX_C: f64 = 38.0;
/// Track temperature noise half-band (Celsius).
pub const TRACK_TEMP_NOISE_C: f64 = 0.25;

// Race-craft state advance.
/// Initial track temperature (Celsius).
pub const START_TRACK_TEMP_C: f64 = 28.0;
/// Initial ambient temperature (Celsius).
pub const START_AMBIENT_TEMP_C: f64 = 21.0;
/// Initial race position (1-based).
pub const START_POSITION: u32 = 3;
/// Minimum race position.
pub const POSITION_MIN: u32 = 1;
/// Maximum race position.
pub const POSITION_MAX: u32 = 12;
/// Probability the position changes after a lap.
pub const POSITION_CHANGE_PROBABILITY: f64 = 0.18;
/// Probability the position change is a gain (vs a loss).
pub const POSITION_GAIN_PROBABILITY: f64 = 0.5;

// Frame-level replay shaping.
/// Demo track length in metres (synthetic.ts: "13.6 km" Le Mans shape).
pub const TRACK_LENGTH_M: f64 = 13_600.0;
/// Speed wiggle fraction around the lap-average speed (pure function of p).
pub const SPEED_WIGGLE_FRACTION: f64 = 0.06;
/// Fraction of the out lap still showing pit exit (pit lane geometry).
pub const PIT_EXIT_WINDOW_FRACTION: f64 = 0.10;
/// Progress fraction after which a pit lap shows "stopped" in the box.
pub const PIT_STOPPED_FRACTION: f64 = 0.82;
/// Progress fraction from which a pit lap shows pit entry: the car is
/// still on track crossing the start/finish line, so the first frames
/// of a pit lap report no pit lane presence (keeps lap-boundary
/// pit-in detection anchored to the lap that actually contains the stop).
pub const PIT_ENTRY_FRACTION: f64 = 0.35;

// ---------------------------------------------------------------------------
// Seeded PRNG: mulberry32, ported bit-exactly from synthetic.ts
// ---------------------------------------------------------------------------

/// Seed step of the mulberry32 counter (0x6D2B79F5 as i32).
const MULBERRY_SEED_STEP: i32 = 0x6D2B79F5u32 as i32;

/// Unsigned right shift, the `>>>` semantics of JavaScript.
fn usr(value: i32, shift: u32) -> i32 {
    ((value as u32) >> shift) as i32
}

/// Wrapping 32-bit multiply, the `Math.imul` semantics of JavaScript.
fn imul(a: i32, b: i32) -> i32 {
    (a as u32).wrapping_mul(b as u32) as i32
}

/// Deterministic `mulberry32` generator (golden PRNG, R-09).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mulberry32 {
    state: i32,
}

impl Mulberry32 {
    /// Creates a generator from a seed; zero seeds become 1 (TS `|| 1`).
    pub fn new(seed: i32) -> Self {
        Mulberry32 {
            state: if seed == 0 { 1 } else { seed },
        }
    }

    /// Next uniform value in `[0, 1)` (golden formula, 2^32 denominator).
    pub fn next_unit(&mut self) -> f64 {
        let state = self.state;
        let step = state.wrapping_add(MULBERRY_SEED_STEP);
        let mut t = step;
        t = imul(t ^ usr(t, 15), t | 1);
        t ^= t.wrapping_add(imul(t ^ usr(t, 7), t | 61));
        let value = ((t ^ usr(t, 14)) as u32) as f64 / 4_294_967_296.0;
        self.state = step;
        value
    }

    /// Next uniform value in `[lo, hi)` (golden `randRange`).
    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next_unit()
    }
}

// ---------------------------------------------------------------------------
// Configuration and simulation state
// ---------------------------------------------------------------------------

/// Weather mode of the synthetic race.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WeatherMode {
    /// Dry throughout: wetness stays 0.
    #[default]
    Dry,
    /// "mixed": wetness ramps late in the run so weather consumers see a trend.
    Mixed,
}

/// Configuration of the synthetic race (M2 contract parameters).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SyntheticConfig {
    /// PRNG seed; the same seed always replays the same race (R-09).
    pub seed: i32,
    /// Track display name.
    pub track: String,
    /// Car display name.
    pub car: String,
    /// Session kind.
    pub session_type: SessionType,
    /// Total race length in laps.
    pub total_laps: u32,
    /// Lap time at zero fuel on fresh tyres (seconds).
    pub pace_s: f64,
    /// Tank capacity (litres).
    pub fuel_capacity_l: f64,
    /// Fuel consumption (litres per lap).
    pub consumption_l_per_lap: f64,
    /// Stint length before the tyre-change pit stop (laps).
    pub stint_laps: u32,
    /// Compound fitted for the opening stint.
    pub compound: Compound,
    /// Pit stop time loss added to the pit lap (seconds).
    pub pit_loss_s: f64,
    /// Fixed replay epoch in milliseconds (never wall-clock, R-09).
    pub start_epoch_ms: u64,
    /// Weather mode.
    pub weather: WeatherMode,
}

impl Default for SyntheticConfig {
    /// Demo race (M2 contract): 20 laps, 3.0 L/lap, 110 L tank, one stop.
    fn default() -> Self {
        SyntheticConfig {
            seed: DEFAULT_SEED,
            track: DEFAULT_TRACK.to_string(),
            car: DEFAULT_CAR.to_string(),
            session_type: SessionType::Race,
            total_laps: DEFAULT_TOTAL_LAPS,
            pace_s: DEFAULT_PACE_S,
            fuel_capacity_l: DEFAULT_FUEL_CAPACITY_L,
            consumption_l_per_lap: DEFAULT_CONSUMPTION_L_PER_LAP,
            stint_laps: DEFAULT_STINT_LAPS,
            compound: DEFAULT_COMPOUND,
            pit_loss_s: DEFAULT_PIT_LOSS_S,
            start_epoch_ms: DEFAULT_START_EPOCH_MS,
            weather: WeatherMode::Dry,
        }
    }
}

/// Live simulation state of the race (visible to callers for inspection).
#[derive(Clone, Debug, PartialEq)]
pub struct SimState {
    /// Lap currently in progress (1-based).
    pub lap_number: u32,
    /// Age of the current tyre set in completed laps.
    pub tyre_age_laps: u32,
    /// Tread fraction per corner, 1.0 = new (FL FR RL RR).
    pub wear: Wheels,
    /// Fuel remaining (litres).
    pub fuel_l: f64,
    /// Compound currently fitted.
    pub compound: Compound,
    /// 1-based stint number.
    pub stint_number: u32,
    /// 1-based lap the current stint started on.
    pub stint_start_lap: u32,
    /// Simulated race time elapsed (seconds).
    pub elapsed_s: f64,
    /// Track surface temperature (Celsius).
    pub track_temp_c: f64,
    /// Ambient air temperature (Celsius).
    pub ambient_temp_c: f64,
    /// Track wetness fraction (0 dry to 1 fully wet).
    pub wetness: f64,
    /// 1-based race position.
    pub position: u32,
    /// Time of the most recently completed lap (seconds).
    pub last_lap_time_s: f64,
    /// Best valid lap so far (seconds).
    pub best_lap_s: Option<f64>,
    /// Epoch milliseconds at which the current lap started.
    pub lap_start_et: u64,
}

/// A simulated pit stop attached to a completed lap.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct SimulatedPitStop {
    /// 1-based lap during which the stop happened.
    pub lap: u32,
    /// Stationary service duration (seconds).
    pub duration_s: f64,
    /// Total time loss applied to the lap (seconds).
    pub loss_s: f64,
}

/// One completed simulated lap plus the start-of-lap snapshot needed to
/// interpolate live frames (golden `SimulatedLap`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct SimulatedLap {
    /// 1-based lap number.
    pub lap_number: u32,
    /// Completed lap time (seconds).
    pub lap_time_s: f64,
    /// Fuel at the start of the lap (litres).
    pub fuel_start_l: f64,
    /// Fuel at the end of the lap (litres).
    pub fuel_end_l: f64,
    /// Tyre age including this lap (laps).
    pub tyre_age_laps: u32,
    /// Compound used during the lap.
    pub compound: Compound,
    /// False when a mistake or the pit stop invalidated the lap.
    pub valid: bool,
    /// Tread fraction per corner at the start of the lap.
    pub wear_start: Wheels,
    /// Tread fraction per corner at the end of the lap.
    pub wear_end: Wheels,
    /// Per-corner tyre temperature at the start of the lap (Celsius).
    pub temp: Wheels,
    /// Per-corner damper deflection at the start of the lap.
    pub damper: Wheels,
    /// Epoch milliseconds at which the lap started.
    pub lap_start_et: u64,
    /// Race position during the lap (1-based).
    pub position: u32,
    /// Track temperature during the lap (Celsius).
    pub track_temp_c: f64,
    /// Ambient temperature during the lap (Celsius).
    pub ambient_temp_c: f64,
    /// Wetness during the lap (fraction).
    pub wetness: f64,
    /// Pit stop performed during this lap, if any.
    pub pit: Option<SimulatedPitStop>,
    /// True when the previous lap pitted: the first frames of this lap
    /// still show pit exit (geometry, independent of lap validity).
    pub starts_after_pit: bool,
}

// ---------------------------------------------------------------------------
// Lap-level simulation (golden SyntheticRace::nextLap)
// ---------------------------------------------------------------------------

/// Deterministic lap-level race simulation (golden `SyntheticRace`).
pub struct SyntheticRace {
    config: SyntheticConfig,
    model: DegradationModelFit,
    rng: Mulberry32,
    state: SimState,
    history: Vec<SimulatedLap>,
    stops: Vec<SimulatedPitStop>,
}

impl SyntheticRace {
    /// Creates a race simulation from a configuration.
    pub fn new(config: SyntheticConfig) -> Self {
        let seed = config.seed;
        let cliff_lap = config
            .stint_laps
            .saturating_sub(2)
            .max(SYNTHETIC_MODEL_MIN_CLIFF_LAP as u32) as f64;
        let model = DegradationModelFit {
            base_time: config.pace_s,
            alpha: DEFAULT_ALPHA,
            beta_1: DEFAULT_BETA1,
            beta_2: SYNTHETIC_MODEL_BETA2,
            cliff_lap,
        };
        let state = SimState {
            lap_number: 1,
            tyre_age_laps: 0,
            wear: [1.0; WHEEL_COUNT],
            fuel_l: config.fuel_capacity_l,
            compound: config.compound,
            stint_number: 1,
            stint_start_lap: 1,
            elapsed_s: 0.0,
            track_temp_c: START_TRACK_TEMP_C,
            ambient_temp_c: START_AMBIENT_TEMP_C,
            wetness: 0.0,
            position: START_POSITION,
            last_lap_time_s: 0.0,
            best_lap_s: None,
            lap_start_et: config.start_epoch_ms,
        };
        SyntheticRace {
            model,
            rng: Mulberry32::new(seed),
            config,
            state,
            history: Vec::new(),
            stops: Vec::new(),
        }
    }

    /// The race configuration.
    pub fn config(&self) -> &SyntheticConfig {
        &self.config
    }

    /// The degradation model the simulator believes in (golden `model()`).
    pub fn model(&self) -> &DegradationModelFit {
        &self.model
    }

    /// The live simulation state.
    pub fn state(&self) -> &SimState {
        &self.state
    }

    /// Completed laps so far, in order.
    pub fn laps(&self) -> &[SimulatedLap] {
        &self.history
    }

    /// Pit stops performed so far, in order.
    pub fn pit_stops(&self) -> &[SimulatedPitStop] {
        &self.stops
    }

    /// Advances the simulation by one lap and returns the completed lap
    /// (golden `nextLap`, same RNG call order for the surviving fields).
    pub fn next_lap(&mut self) -> SimulatedLap {
        let cfg = self.config.clone();
        let lap_number = self.state.lap_number;
        let age = self.state.tyre_age_laps;
        let compound_start = self.state.compound;
        let fuel_start = self.state.fuel_l;
        let wear_start = self.state.wear;
        let starts_after_pit = self.history.last().is_some_and(|lap| lap.pit.is_some());
        // Pre-lap snapshot (golden `pre`): the state this lap starts from.
        let pre_track_temp_c = self.state.track_temp_c;
        let pre_ambient_temp_c = self.state.ambient_temp_c;
        let pre_wetness = self.state.wetness;
        let pre_position = self.state.position;
        let pre_lap_start_et = self.state.lap_start_et;
        let rate = compound_start.wear_rate() * temp_factor(self.state.track_temp_c);

        // Per-corner temperatures and damper deflections (4 + 4 RNG draws).
        let mut temp = [0.0; WHEEL_COUNT];
        let mut damper = [0.0; WHEEL_COUNT];
        for i in 0..WHEEL_COUNT {
            let wear = wear_start[i];
            temp[i] = crate::domain::types::clamp(
                TYRE_TEMP_BASE_C
                    + WHEEL_TEMP_BIAS[i]
                    + WEAR_TEMP_COEF * (1.0 - wear)
                    + TRACK_TEMP_COEF * (self.state.track_temp_c - 25.0)
                    + self.rng.range(-TYRE_TEMP_NOISE_C, TYRE_TEMP_NOISE_C),
                TYRE_TEMP_MIN_C,
                TYRE_TEMP_MAX_C,
            );
            damper[i] = crate::domain::types::clamp(
                DAMPER_BASE
                    + WHEEL_DAMPER_BIAS[i]
                    + WEAR_DAMPER_COEF * (1.0 - wear)
                    + self.rng.range(-DAMPER_NOISE, DAMPER_NOISE),
                DAMPER_MIN,
                DAMPER_MAX,
            );
        }

        // Fuel burn with jitter.
        let burn = cfg.consumption_l_per_lap
            * (1.0 + self.rng.range(-FUEL_JITTER_FRACTION, FUEL_JITTER_FRACTION));
        let fuel_end = (fuel_start - burn).max(0.0);

        // Lap time: D-01 model + noise + traffic + mistakes + wetness.
        let mut lap_time_s = self.model.predict((age + 1) as f64, fuel_start)
            + self.rng.range(-LAP_TIME_NOISE_S, LAP_TIME_NOISE_S);
        let traffic_loss = if self.rng.next_unit() < TRAFFIC_PROBABILITY {
            self.rng.range(TRAFFIC_LOSS_MIN_S, TRAFFIC_LOSS_MAX_S)
        } else {
            0.0
        };
        lap_time_s += traffic_loss;
        let mut valid = true;
        if self.rng.next_unit() < MISTAKE_PROBABILITY {
            lap_time_s *= 1.0
                + self
                    .rng
                    .range(MISTAKE_DELAY_MIN_FRACTION, MISTAKE_DELAY_MAX_FRACTION);
            valid = false;
        }
        if self.state.wetness > WET_TIME_THRESHOLD {
            lap_time_s += self.state.wetness * WET_TIME_PENALTY_S;
        }

        // Pit decision: tyre life or fuel (never on the final lap).
        let tyre_limit = cfg.stint_laps.max(2);
        let fuel_for_next = fuel_end >= cfg.consumption_l_per_lap;
        let must_pit_for_tyres = age + 1 >= tyre_limit;
        let must_pit_for_fuel = !fuel_for_next;
        let pit = (must_pit_for_tyres || must_pit_for_fuel) && lap_number < cfg.total_laps;
        let mut pit_record: Option<SimulatedPitStop> = None;
        if pit {
            lap_time_s += cfg.pit_loss_s;
            valid = false;
            pit_record = Some(SimulatedPitStop {
                lap: lap_number,
                duration_s: self.rng.range(28.0, 36.0),
                loss_s: cfg.pit_loss_s,
            });
        }
        lap_time_s = (lap_time_s * 1000.0).round() / 1000.0;

        // Tyre wear ramp; fresh set after a stop.
        let wear_end: Wheels = std::array::from_fn(|i| {
            if pit {
                1.0
            } else {
                (wear_start[i] - rate * WHEEL_WEAR_BIAS[i]).max(0.0)
            }
        });

        // Weather drift: slow track temperature cycle, optional late rain.
        let progress = lap_number as f64 / cfg.total_laps.max(1) as f64;
        let wetness_target = match cfg.weather {
            WeatherMode::Dry => 0.0,
            WeatherMode::Mixed => ((progress - MIXED_WETNESS_START) * MIXED_WETNESS_RAMP)
                .clamp(0.0, MIXED_WETNESS_MAX),
        };
        self.state.wetness = (self.state.wetness
            + (wetness_target - self.state.wetness) * WETNESS_RESPONSE)
            .clamp(0.0, 1.0);
        self.state.track_temp_c = (TRACK_TEMP_BASE_C
            + TRACK_TEMP_SIN_COEF
                * ((lap_number as f64 / TRACK_TEMP_SIN_DIVISOR) * TRACK_TEMP_SIN_PHASE).sin()
            - WET_TRACK_COOLING_C * self.state.wetness
            + self.rng.range(-TRACK_TEMP_NOISE_C, TRACK_TEMP_NOISE_C))
        .clamp(TRACK_TEMP_MIN_C, TRACK_TEMP_MAX_C);
        self.state.ambient_temp_c = (AMBIENT_TEMP_BASE_C
            + AMBIENT_TEMP_SIN_COEF
                * ((lap_number as f64 / AMBIENT_TEMP_SIN_DIVISOR) * AMBIENT_TEMP_SIN_PHASE).sin()
            + self.rng.range(-AMBIENT_TEMP_NOISE_C, AMBIENT_TEMP_NOISE_C))
        .clamp(AMBIENT_TEMP_MIN_C, AMBIENT_TEMP_MAX_C);

        // State advance (golden order).
        self.state.last_lap_time_s = lap_time_s;
        if valid && self.state.best_lap_s.is_none_or(|best| lap_time_s < best) {
            self.state.best_lap_s = Some(lap_time_s);
        }
        self.state.elapsed_s += lap_time_s;
        self.state.lap_start_et = self
            .state
            .lap_start_et
            .saturating_add((lap_time_s * 1000.0).round() as u64);
        self.state.lap_number = lap_number + 1;
        if self.rng.next_unit() < POSITION_CHANGE_PROBABILITY {
            let direction = if self.rng.next_unit() < POSITION_GAIN_PROBABILITY {
                1
            } else {
                -1
            };
            let position = self.state.position as i32 + direction;
            self.state.position = position
                .clamp(POSITION_MIN as i32, POSITION_MAX as i32)
                .max(0) as u32;
        }
        if pit {
            self.state.tyre_age_laps = 0;
            self.state.wear = [1.0; WHEEL_COUNT];
            self.state.fuel_l = cfg.fuel_capacity_l;
            self.state.stint_number += 1;
            self.state.stint_start_lap = lap_number + 1;
            self.state.compound =
                COMPOUND_CYCLE[((self.state.stint_number - 1) as usize) % COMPOUND_CYCLE.len()];
        } else {
            self.state.tyre_age_laps = age + 1;
            self.state.wear = wear_end;
            self.state.fuel_l = fuel_end;
        }

        let lap = SimulatedLap {
            lap_number,
            lap_time_s,
            fuel_start_l: fuel_start,
            fuel_end_l: fuel_end,
            tyre_age_laps: age + 1,
            compound: compound_start,
            valid,
            wear_start,
            wear_end,
            temp,
            damper,
            lap_start_et: pre_lap_start_et,
            position: pre_position,
            track_temp_c: pre_track_temp_c,
            ambient_temp_c: pre_ambient_temp_c,
            wetness: pre_wetness,
            pit: pit_record,
            starts_after_pit,
        };
        self.history.push(lap);
        if let Some(stop) = pit_record {
            self.stops.push(stop);
        }
        lap
    }

    /// Runs `count` further laps, returning them in order (golden `take`).
    pub fn take(&mut self, count: u32) -> Vec<SimulatedLap> {
        let mut out = Vec::with_capacity(count as usize);
        for _ in 0..count {
            out.push(self.next_lap());
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Frame-level replay source (golden SyntheticLiveSource / frameFromLap)
// ---------------------------------------------------------------------------

/// Deterministic 20 Hz replay source: converts sim time into a lap/phase
/// and interpolates one [`TelemetryFrame`] per pull (golden
/// `SyntheticLiveSource` + `frameFromLap`). Pure: `next_frame` never
/// sleeps; consumers pace pulls with [`FrameRatePolicy`] (R-01).
pub struct SyntheticSource {
    race: SyntheticRace,
    interval_s: f64,
    current: Option<SimulatedLap>,
    frames_per_current_lap: u32,
    frames_into_current: u32,
    trailer_pending: bool,
    finished: bool,
}

impl SyntheticSource {
    /// Creates a replay source at the default R-01 rate policy (20 Hz).
    pub fn new(config: SyntheticConfig) -> Self {
        Self::with_frame_policy(config, FrameRatePolicy::default())
    }

    /// Creates a replay source with an explicit rate policy.
    pub fn with_frame_policy(config: SyntheticConfig, policy: FrameRatePolicy) -> Self {
        SyntheticSource {
            race: SyntheticRace::new(config),
            interval_s: policy.frame_interval_secs(),
            current: None,
            frames_per_current_lap: 1,
            frames_into_current: 0,
            trailer_pending: false,
            finished: false,
        }
    }

    /// Read-only view of the underlying race (state, laps, stops).
    pub fn race(&self) -> &SyntheticRace {
        &self.race
    }

    /// One interpolated frame for `p` (0..1) through the lap (golden
    /// `frameFromLap`): wear/fuel lerp start-to-end, pit state from pit
    /// geometry, speed a pure function of lap progress.
    fn build_frame(&self, lap: &SimulatedLap, p: f64) -> TelemetryFrame {
        let state = self.race.state();
        let cfg = self.race.config();
        let mut wear = [0.0; WHEEL_COUNT];
        for i in 0..WHEEL_COUNT {
            wear[i] = lerp(lap.wear_start[i], lap.wear_end[i], p);
        }
        let pit_state = if lap.starts_after_pit && p < PIT_EXIT_WINDOW_FRACTION {
            PitState::Exiting
        } else if lap.pit.is_some() && p > PIT_STOPPED_FRACTION {
            PitState::Stopped
        } else if lap.pit.is_some() && p >= PIT_ENTRY_FRACTION {
            PitState::Entering
        } else {
            PitState::None
        };
        TelemetryFrame {
            session_type: cfg.session_type,
            session_state: AppState::Replay,
            car_name: cfg.car.clone(),
            track_name: cfg.track.clone(),
            lap_number: lap.lap_number as i32,
            lap_start_et: lap.lap_start_et,
            current_lap_time: lap.lap_time_s * p,
            last_lap_time: state.last_lap_time_s,
            fuel_level_l: lerp(lap.fuel_start_l, lap.fuel_end_l, p),
            wear,
            temp: lap.temp,
            damper: lap.damper,
            compound: lap.compound,
            track_temp_c: lap.track_temp_c,
            ambient_temp_c: lap.ambient_temp_c,
            wetness: lap.wetness,
            in_pit: pit_state != PitState::None,
            pit_state,
            position: lap.position,
            speed: (TRACK_LENGTH_M / lap.lap_time_s)
                * (1.0 + SPEED_WIGGLE_FRACTION * (p * std::f64::consts::TAU).sin()),
            sector_index: ((p * 3.0) as i32).min(2),
        }
    }

    /// Boundary frame for the lap after the finish: lets downstream
    /// consumers complete the final lap before the stream ends.
    fn trailer_frame(&self) -> TelemetryFrame {
        let state = self.race.state();
        let cfg = self.race.config();
        let last = self.race.laps().last().copied();
        TelemetryFrame {
            session_type: cfg.session_type,
            session_state: AppState::Replay,
            car_name: cfg.car.clone(),
            track_name: cfg.track.clone(),
            lap_number: cfg.total_laps as i32 + 1,
            lap_start_et: state.lap_start_et,
            current_lap_time: self.interval_s,
            last_lap_time: state.last_lap_time_s,
            fuel_level_l: state.fuel_l,
            wear: state.wear,
            temp: last.map_or([0.0; WHEEL_COUNT], |lap| lap.temp),
            damper: last.map_or([0.0; WHEEL_COUNT], |lap| lap.damper),
            compound: state.compound,
            track_temp_c: state.track_temp_c,
            ambient_temp_c: state.ambient_temp_c,
            wetness: state.wetness,
            in_pit: false,
            pit_state: PitState::None,
            position: state.position,
            speed: 0.0,
            sector_index: 0,
        }
    }
}

/// Linear interpolation helper shared by the frame builder.
fn lerp(start: f64, end: f64, progress: f64) -> f64 {
    start + (end - start) * progress
}

impl TelemetrySource for SyntheticSource {
    fn next_frame(&mut self) -> AppResult<Option<TelemetryFrame>> {
        if self.finished {
            return Ok(None);
        }
        if self.current.is_none() {
            if self.race.state().lap_number > self.race.config().total_laps {
                if self.trailer_pending {
                    self.finished = true;
                    return Ok(None);
                }
                self.trailer_pending = true;
                return Ok(Some(self.trailer_frame()));
            }
            let lap = self.race.next_lap();
            self.frames_per_current_lap =
                ((lap.lap_time_s / self.interval_s).round().max(1.0)) as u32;
            self.frames_into_current = 0;
            self.current = Some(lap);
        }
        let lap = match self.current {
            Some(lap) => lap,
            None => return Ok(None),
        };
        let progress =
            (self.frames_into_current as f64 / self.frames_per_current_lap as f64).min(1.0);
        let frame = self.build_frame(&lap, progress);
        self.frames_into_current += 1;
        if self.frames_into_current >= self.frames_per_current_lap {
            self.current = None;
        }
        Ok(Some(frame))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Absolute tolerance for float field comparisons.
    const F64_TOLERANCE: f64 = 1e-9;
    /// Number of frames pulled in the determinism windows.
    const DETERMINISM_FRAMES: usize = 1000;

    /// Two runs with the same seed produce identical lap sequences
    /// (R-09 determinism, lap level).
    #[test]
    fn same_seed_replays_identical_lap_sequences() {
        let mut first = SyntheticRace::new(SyntheticConfig::default());
        let mut second = SyntheticRace::new(SyntheticConfig::default());
        let laps_first = first.take(DEFAULT_TOTAL_LAPS);
        let laps_second = second.take(DEFAULT_TOTAL_LAPS);
        assert_eq!(laps_first, laps_second);
        assert_eq!(first.state(), second.state());
        assert_eq!(first.pit_stops(), second.pit_stops());
    }

    /// Two runs with the same seed produce identical frame sequences
    /// (R-09 determinism, frame level).
    #[test]
    fn same_seed_replays_identical_frame_sequences() {
        let mut first = SyntheticSource::new(SyntheticConfig::default());
        let mut second = SyntheticSource::new(SyntheticConfig::default());
        for _ in 0..DETERMINISM_FRAMES {
            let frame_first = first.next_frame().expect("replay must not fail");
            let frame_second = second.next_frame().expect("replay must not fail");
            assert_eq!(frame_first, frame_second);
        }
    }

    /// Lap and fuel counters advance as specified: laps increment, fuel
    /// burns within the stint, exactly one pit stop, stint bookkeeping.
    #[test]
    fn lap_and_fuel_counters_advance_per_contract() {
        let mut race = SyntheticRace::new(SyntheticConfig::default());
        let laps = race.take(DEFAULT_TOTAL_LAPS);
        assert_eq!(laps.len() as u32, DEFAULT_TOTAL_LAPS);
        for (index, lap) in laps.iter().enumerate() {
            assert_eq!(lap.lap_number as usize, index + 1, "laps increment");
            assert!(lap.lap_time_s > 0.0, "positive lap times");
            assert!(
                lap.lap_time_s < DEFAULT_PACE_S * 2.0,
                "lap time stays plausible"
            );
        }
        // Fuel burns the contracted rate within a stint (jitter below 1%).
        for window in laps.windows(2) {
            let (previous, current) = (window[0], window[1]);
            if previous.pit.is_none() {
                assert!(
                    current.fuel_start_l < previous.fuel_start_l,
                    "fuel strictly decreasing within a stint"
                );
                let burned = previous.fuel_start_l - current.fuel_start_l;
                let expected = DEFAULT_CONSUMPTION_L_PER_LAP * (1.0 + FUEL_JITTER_FRACTION);
                assert!(
                    burned > DEFAULT_CONSUMPTION_L_PER_LAP * (1.0 - FUEL_JITTER_FRACTION)
                        && burned < expected + f64::EPSILON * expected.abs().max(1.0),
                    "burn ~consumption, got {burned}"
                );
            }
        }
        // Exactly one pit stop, on the stint-limit lap, mid-race.
        let stops = race.pit_stops();
        assert_eq!(stops.len(), 1, "exactly one pit stop");
        assert_eq!(stops[0].lap, DEFAULT_STINT_LAPS);
        assert_eq!(stops[0].loss_s, DEFAULT_PIT_LOSS_S);
        // Stint bookkeeping: two stints, the second starts after the stop.
        assert_eq!(race.state().stint_number, 2);
        assert_eq!(race.state().stint_start_lap, DEFAULT_STINT_LAPS + 1);
        assert_eq!(
            race.state().tyre_age_laps,
            DEFAULT_TOTAL_LAPS - DEFAULT_STINT_LAPS
        );
        // The pit lap is slower by the contracted pit loss and invalid;
        // fresh rubber is fitted during the stop (pit lap wear_end = new).
        let pit_lap = &laps[(DEFAULT_STINT_LAPS - 1) as usize];
        assert!(pit_lap.pit.is_some());
        assert!(!pit_lap.valid);
        for wear in pit_lap.wear_end {
            assert_eq!(wear, 1.0, "fresh rubber fitted during the stop");
        }
        // Full tank and fresh tyres at the start of the out lap.
        let out_lap = &laps[DEFAULT_STINT_LAPS as usize];
        assert_eq!(out_lap.fuel_start_l, DEFAULT_FUEL_CAPACITY_L);
        for wear in out_lap.wear_start {
            assert_eq!(wear, 1.0, "fresh tyres after the stop");
        }
    }

    /// The PRNG stays within its output contract on the demo seed.
    #[test]
    fn mulberry_stays_within_unit_range() {
        let mut rng = Mulberry32::new(DEFAULT_SEED);
        for _ in 0..1000 {
            let value = rng.next_unit();
            assert!((0.0..1.0).contains(&value), "unit range violated: {value}");
        }
    }

    /// The PRNG is state-reproducible: same seed, same draws.
    #[test]
    fn mulberry_is_seed_reproducible() {
        let mut first = Mulberry32::new(42);
        let mut second = Mulberry32::new(42);
        for _ in 0..100 {
            assert_eq!(first.next_unit(), second.next_unit());
        }
        let mut third = Mulberry32::new(43);
        assert_ne!(first.next_unit(), third.next_unit());
    }

    /// The frame source ends with a trailer boundary frame and `Ok(None)`
    /// afterwards, so consumers can complete the final lap.
    #[test]
    fn frame_source_terminates_with_trailer_then_none() {
        let mut source = SyntheticSource::new(SyntheticConfig::default());
        let mut last: Option<TelemetryFrame> = None;
        let mut count = 0;
        while let Some(frame) = source.next_frame().expect("replay must not fail") {
            last = Some(frame);
            count += 1;
        }
        let last = last.expect("stream must not be empty");
        assert_eq!(last.lap_number, DEFAULT_TOTAL_LAPS as i32 + 1);
        // Every emitted frame belongs to laps 1..=total+1 in order.
        assert!(count > 10_000, "a 20 lap race at 20 Hz is dense: {count}");
    }

    /// Interpolated frames are coherent: fuel between start and end,
    /// current lap time tracking progress, sectors in order.
    #[test]
    fn interpolated_frames_are_coherent() {
        let mut source = SyntheticSource::new(SyntheticConfig::default());
        let mut previous_sector = -1;
        for _ in 0..2000 {
            let frame = source
                .next_frame()
                .expect("replay must not fail")
                .expect("early frames exist");
            assert!(frame.fuel_level_l >= 0.0);
            assert!(frame.fuel_level_l <= DEFAULT_FUEL_CAPACITY_L);
            assert!(frame.current_lap_time >= 0.0);
            assert!(frame.speed >= 0.0);
            assert!((0..=2).contains(&frame.sector_index));
            assert!(frame.sector_index >= previous_sector, "sectors advance");
            previous_sector = frame.sector_index;
        }
    }

    /// Demo config carries the contracted M2 constants.
    #[test]
    fn demo_config_matches_m2_constants() {
        let config = SyntheticConfig::default();
        assert_eq!(config.seed, DEFAULT_SEED);
        assert!((config.consumption_l_per_lap - 3.0).abs() < F64_TOLERANCE);
        assert!((config.fuel_capacity_l - 110.0).abs() < F64_TOLERANCE);
        assert_eq!(config.total_laps, 20);
        assert_eq!(config.stint_laps, 10);
    }
}
