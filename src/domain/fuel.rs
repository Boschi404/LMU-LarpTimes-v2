// src/domain/fuel.rs
//! Fuel estimator (D-08 input, T-V3): tank capacity in fuel-laps, robust
//! consumption from the last N valid laps, fuel-laps left and a finish
//! margin state for the panels.
//!
//! The v1 build averaged all recorded burn deltas; the Rust port takes the
//! MEDIAN of the last N valid deltas so one outlier lap (splash-and-dash
//! misread, formation oddity) cannot skew the estimate.

/// Fallback consumption (L/lap) when there is no usable history (v1 default).
pub const DEFAULT_CONSUMPTION_L_PER_LAP: f64 = 3.2;
/// Default tank capacity (L) used when the session has not reported one.
pub const DEFAULT_CAPACITY_L: f64 = 110.0;
/// Default number of recent valid deltas feeding the median estimate.
pub const DEFAULT_MEDIAN_WINDOW: usize = 5;
/// Reserve laps added on top of the distance when computing fuel-to-finish.
pub const DEFAULT_RESERVE_LAPS: f64 = 0.25;
/// Margin (laps) at or above which the fuel state is a comfortable surplus.
const MARGIN_SURPLUS_LAPS: f64 = 1.5;
/// Margin (laps) at or above which the fuel state is tight but makeable.
const MARGIN_TIGHT_LAPS: f64 = 0.35;
/// Margin (laps) at or above which the race is still makeable on this fuel.
const MARGIN_SHORT_FLOOR: f64 = 0.0;

/// One lap's fuel reading: tank level at the start and at the end of the lap.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FuelLap {
    /// Fuel level at the start of the lap (litres).
    pub fuel_start_l: f64,
    /// Fuel level at the end of the lap (litres).
    pub fuel_end_l: f64,
    /// Lap validity flag (D-12).
    pub valid: bool,
}

/// Where a consumption estimate came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsumptionSource {
    /// Median of the last N valid lap deltas.
    Measured,
    /// No usable history; the default consumption is in effect.
    Default,
}

impl ConsumptionSource {
    /// ASCII label for surfaces and logs.
    pub fn as_str(self) -> &'static str {
        match self {
            ConsumptionSource::Measured => "measured",
            ConsumptionSource::Default => "default",
        }
    }
}

/// Robust consumption estimate with provenance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConsumptionEstimate {
    /// Estimated (or defaulted) consumption in litres per lap.
    pub consumption_l_per_lap: f64,
    /// Whether the value is measured or the documented default.
    pub source: ConsumptionSource,
    /// Number of deltas that fed the median (0 when defaulted).
    pub samples: usize,
    /// Max-minus-min of the deltas used (0 when defaulted).
    pub spread_l: f64,
}

/// T-V3: fuel-laps in a tank: capacity 110 L at 3.2 L/lap -> 34.
/// Non-positive inputs yield 0.
#[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-safe guard: !(x > 0) also rejects NaN inputs
pub fn fuel_laps(capacity_l: f64, consumption_l_per_lap: f64) -> usize {
    if !(consumption_l_per_lap > 0.0) || !(capacity_l > 0.0) {
        return 0;
    }
    (capacity_l / consumption_l_per_lap).floor() as usize
}

/// Median with the even-count convention (average of the two middle values);
/// 0.0 for an empty slice. `total_cmp` keeps the sort a total order.
fn median(values: &[f64]) -> f64 {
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

/// Median of the LAST `last_n` valid lap fuel deltas; falls back to the
/// documented default consumption when there is no usable history (or
/// `last_n` is 0). A delta only counts when the lap is valid, the tank is
/// non-empty at the start and fuel actually decreased during the lap.
pub fn estimate_consumption(laps: &[FuelLap], last_n: usize) -> ConsumptionEstimate {
    let mut deltas: Vec<f64> = laps
        .iter()
        .filter(|l| {
            l.valid
                && l.fuel_start_l.is_finite()
                && l.fuel_end_l.is_finite()
                && l.fuel_start_l > 0.0
                && l.fuel_end_l >= 0.0
                && l.fuel_start_l > l.fuel_end_l
        })
        .map(|l| l.fuel_start_l - l.fuel_end_l)
        .collect();
    if deltas.is_empty() || last_n == 0 {
        return ConsumptionEstimate {
            consumption_l_per_lap: DEFAULT_CONSUMPTION_L_PER_LAP,
            source: ConsumptionSource::Default,
            samples: 0,
            spread_l: 0.0,
        };
    }
    if last_n < deltas.len() {
        deltas = deltas.split_off(deltas.len() - last_n);
    }
    let spread = deltas.iter().copied().fold(f64::NEG_INFINITY, f64::max)
        - deltas.iter().copied().fold(f64::INFINITY, f64::min);
    ConsumptionEstimate {
        consumption_l_per_lap: median(&deltas),
        source: ConsumptionSource::Measured,
        samples: deltas.len(),
        spread_l: spread.max(0.0),
    }
}

/// Fuel-laps remaining in the tank right now (fractional, never negative).
#[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-safe guard: !(x > 0) also rejects NaN inputs
pub fn fuel_laps_left(fuel_l: f64, consumption_l_per_lap: f64) -> f64 {
    if !(consumption_l_per_lap > 0.0) || !(fuel_l > 0.0) {
        return 0.0;
    }
    fuel_l / consumption_l_per_lap
}

/// Finish-margin classification for the fuel panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinishMargin {
    /// At least a lap and a half of margin at the flag: flat-out is safe.
    Surplus,
    /// Makeable, but a slow lap or a mistake turns it short.
    Tight,
    /// Positive but within a third of a lap: expect to save fuel.
    Short,
    /// Negative margin: the car will not make the flag on this fuel.
    Critical,
}

impl FinishMargin {
    /// ASCII label for surfaces and logs.
    pub fn as_str(self) -> &'static str {
        match self {
            FinishMargin::Surplus => "surplus",
            FinishMargin::Tight => "tight",
            FinishMargin::Short => "short",
            FinishMargin::Critical => "critical",
        }
    }
}

/// Snapshot of the fuel situation for the overlay and dashboard panels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FuelState {
    /// Fuel in the tank right now (litres).
    pub fuel_l: f64,
    /// Consumption estimate in effect (litres per lap).
    pub consumption_l_per_lap: f64,
    /// Tank capacity (litres).
    pub capacity_l: f64,
    /// Whole fuel-laps on board right now, floored (T-V3 consistency).
    pub fuel_laps: usize,
    /// Fuel-laps remaining right now (fractional).
    pub remaining_laps: f64,
    /// Laps left until the flag.
    pub laps_to_finish: f64,
    /// Positive: laps of margin at the flag. Negative: laps short.
    pub margin_laps: f64,
    /// Classified finish margin.
    pub state: FinishMargin,
}

/// Fuel-laps left vs laps to go, classified into a finish margin state.
pub fn finish_margin_state(
    fuel_l: f64,
    consumption_l_per_lap: f64,
    capacity_l: f64,
    laps_to_finish: f64,
) -> FuelState {
    let remaining = fuel_laps_left(fuel_l, consumption_l_per_lap);
    let margin = remaining - laps_to_finish;
    let state = if margin >= MARGIN_SURPLUS_LAPS {
        FinishMargin::Surplus
    } else if margin >= MARGIN_TIGHT_LAPS {
        FinishMargin::Tight
    } else if margin >= MARGIN_SHORT_FLOOR {
        FinishMargin::Short
    } else {
        FinishMargin::Critical
    };
    FuelState {
        fuel_l,
        consumption_l_per_lap,
        capacity_l,
        fuel_laps: remaining.floor() as usize,
        remaining_laps: remaining,
        laps_to_finish,
        margin_laps: margin,
        state,
    }
}

/// Litres needed to finish the remaining laps plus a small reserve.
pub fn fuel_to_finish(laps_to_finish: f64, consumption_l_per_lap: f64, reserve_laps: f64) -> f64 {
    (laps_to_finish + reserve_laps).max(0.0) * consumption_l_per_lap
}

#[cfg(test)]
mod tests {
    use super::*;

    fn burn_lap(start: f64, end: f64) -> FuelLap {
        FuelLap {
            fuel_start_l: start,
            fuel_end_l: end,
            valid: true,
        }
    }

    /// T-V3: capacity 110 L, consumption 3.2 L/lap -> L_fuel = 34.
    #[test]
    fn tv3_fuel_laps_floor_division() {
        assert_eq!(fuel_laps(110.0, 3.2), 34);
        assert_eq!(fuel_laps(40.0, 3.0), 13);
        assert_eq!(fuel_laps(0.0, 3.0), 0);
        assert_eq!(fuel_laps(110.0, 0.0), 0);
        assert_eq!(fuel_laps(-1.0, 3.2), 0);
    }

    #[test]
    fn median_consumption_is_robust_to_outliers() {
        let laps = vec![
            burn_lap(40.0, 37.0), // 3.0
            burn_lap(37.0, 34.0), // 3.0
            burn_lap(34.0, 24.0), // 10.0 outlier (misread)
            burn_lap(24.0, 21.0), // 3.0
        ];
        let est = estimate_consumption(&laps, DEFAULT_MEDIAN_WINDOW);
        assert_eq!(est.source, ConsumptionSource::Measured);
        assert_eq!(est.samples, 4);
        assert!((est.consumption_l_per_lap - 3.0).abs() < 1e-12);
        assert!((est.spread_l - 7.0).abs() < 1e-12);
    }

    #[test]
    fn last_n_window_limits_the_samples() {
        let laps = vec![
            burn_lap(110.0, 100.0), // 10.0 (out-of-window misread)
            burn_lap(100.0, 97.0),  // 3.0
            burn_lap(97.0, 94.0),   // 3.0
        ];
        let est = estimate_consumption(&laps, 2);
        assert_eq!(est.samples, 2);
        assert!((est.consumption_l_per_lap - 3.0).abs() < 1e-12);
    }

    #[test]
    fn no_history_falls_back_to_default_consumption() {
        let est = estimate_consumption(&[], DEFAULT_MEDIAN_WINDOW);
        assert_eq!(est.source, ConsumptionSource::Default);
        assert_eq!(est.samples, 0);
        assert!((est.consumption_l_per_lap - DEFAULT_CONSUMPTION_L_PER_LAP).abs() < 1e-12);

        // A refuel lap (fuel increased) is not a burn sample.
        let refuel = vec![FuelLap {
            fuel_start_l: 20.0,
            fuel_end_l: 40.0,
            valid: true,
        }];
        let est = estimate_consumption(&refuel, DEFAULT_MEDIAN_WINDOW);
        assert_eq!(est.source, ConsumptionSource::Default);
    }

    #[test]
    fn fuel_laps_left_is_fractional_and_non_negative() {
        assert!((fuel_laps_left(40.0, 3.0) - 13.333333333333334).abs() < 1e-9);
        assert_eq!(fuel_laps_left(0.0, 3.0), 0.0);
        assert_eq!(fuel_laps_left(5.0, 0.0), 0.0);
    }

    #[test]
    fn finish_margin_states_cover_all_four_bands() {
        // 40 L at 3.0 = 13.33 laps remaining.
        let s = finish_margin_state(40.0, 3.0, 110.0, 10.0);
        assert_eq!(s.state, FinishMargin::Surplus); // margin 3.33 >= 1.5
        let t = finish_margin_state(40.0, 3.0, 110.0, 12.5);
        assert_eq!(t.state, FinishMargin::Tight); // margin 0.83
        let sh = finish_margin_state(40.0, 3.0, 110.0, 13.2);
        assert_eq!(sh.state, FinishMargin::Short); // margin 0.13
        let c = finish_margin_state(40.0, 3.0, 110.0, 14.0);
        assert_eq!(c.state, FinishMargin::Critical); // margin -0.67
        assert_eq!(c.fuel_laps, 13); // T-V3 consistency inside the state
        assert!((c.margin_laps - (40.0 / 3.0 - 14.0)).abs() < 1e-12);
    }

    #[test]
    fn fuel_to_finish_adds_reserve() {
        assert!((fuel_to_finish(10.0, 3.0, DEFAULT_RESERVE_LAPS) - 30.75).abs() < 1e-12);
        assert_eq!(fuel_to_finish(0.0, 3.0, 0.0), 0.0);
        assert_eq!(fuel_to_finish(-5.0, 3.0, 0.0), 0.0); // clamped at zero
    }
}
