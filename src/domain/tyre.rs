// src/domain/tyre.rs
//! D-03 wear rates, D-04 temperature factors, D-05 cliff threshold and
//! remaining life, D-06 cliff lap, D-07 temperature-status windows, plus an
//! ASCII recommendation string for the overlay and voice layers.
//!
//! D-07 note (DECISIONS.md section 6b): the windows are annotated "(laps)",
//! so `temp_status` classifies by the tyre AGE IN LAPS since the set went on
//! the car - NOT by temperature in degrees.

use crate::domain::types::{Compound, CLIFF_THRESHOLD, DEFAULT_CLIFF};

/// D-03 wear rate: Soft (tread fraction per lap).
pub const WEAR_RATE_SOFT: f64 = 0.10;
/// D-03 wear rate: Medium (also the fallback for unknown compounds).
pub const WEAR_RATE_MEDIUM: f64 = 0.065;
/// D-03 wear rate: Hard.
pub const WEAR_RATE_HARD: f64 = 0.04;
/// D-03 wear rate: Wet.
pub const WEAR_RATE_WET: f64 = 0.08;
/// D-03 wear rate: Intermediate.
pub const WEAR_RATE_INTERMEDIATE: f64 = 0.07;

/// D-04 threshold (deg C): above this the factor is TEMP_FACTOR_SCORCHING.
pub const TEMP_SCORCHING_C: f64 = 40.0;
/// D-04 threshold (deg C): above this the factor is TEMP_FACTOR_HOT.
pub const TEMP_HOT_C: f64 = 35.0;
/// D-04 threshold (deg C): below this the factor is TEMP_FACTOR_COOL.
pub const TEMP_COOL_C: f64 = 15.0;
/// D-04 threshold (deg C): below this the factor is TEMP_FACTOR_FREEZING.
pub const TEMP_FREEZING_C: f64 = 10.0;
/// D-04 factor applied above 40 deg C.
const TEMP_FACTOR_SCORCHING: f64 = 1.30;
/// D-04 factor applied above 35 deg C.
const TEMP_FACTOR_HOT: f64 = 1.15;
/// D-04 factor applied below 15 deg C.
const TEMP_FACTOR_COOL: f64 = 0.85;
/// D-04 factor applied below 10 deg C.
const TEMP_FACTOR_FREEZING: f64 = 0.75;
/// D-04 factor inside the neutral band.
const TEMP_FACTOR_NEUTRAL: f64 = 1.0;

/// D-07 window (laps) for Soft: cold below 2, optimal up to 3.
pub const TEMP_WINDOW_SOFT: (u32, u32) = (2, 3);
/// D-07 window (laps) for Medium: cold below 2, optimal up to 4.
pub const TEMP_WINDOW_MEDIUM: (u32, u32) = (2, 4);
/// D-07 window (laps) for Hard: cold below 2, optimal up to 5.
pub const TEMP_WINDOW_HARD: (u32, u32) = (2, 5);
/// D-07 window (laps) for Wet and Intermediate: cold below 2, optimal up to 3.
pub const TEMP_WINDOW_OTHER: (u32, u32) = (2, 3);
/// D-07: a set reads "hot" for up to this many laps beyond the optimal window.
const HOT_LAPS_PAST_WINDOW: u32 = 2;

/// Number of trailing measured rates averaged into the adjusted rate (D-05).
const RECENT_RATE_WINDOW: usize = 3;
/// Recommendation: box immediately when at most this many laps remain.
const RECOMMEND_BOX_NOW_LAPS: usize = 0;
/// Recommendation: suggest boxing when within this many laps of the cliff.
const RECOMMEND_BOX_SOON_LAPS: usize = 2;

/// D-03: base wear rate (tread fraction per lap).
pub fn wear_rate(compound: Compound) -> f64 {
    match compound {
        Compound::Soft => WEAR_RATE_SOFT,
        Compound::Medium => WEAR_RATE_MEDIUM,
        Compound::Hard => WEAR_RATE_HARD,
        Compound::Wet => WEAR_RATE_WET,
        Compound::Intermediate => WEAR_RATE_INTERMEDIATE,
    }
}

/// D-04: wear multiplier for the current track temperature. Order matters:
/// extreme cold is checked before cool, extreme heat before hot.
pub fn temp_factor(track_temp_c: f64) -> f64 {
    if track_temp_c > TEMP_SCORCHING_C {
        TEMP_FACTOR_SCORCHING
    } else if track_temp_c > TEMP_HOT_C {
        TEMP_FACTOR_HOT
    } else if track_temp_c < TEMP_FREEZING_C {
        TEMP_FACTOR_FREEZING
    } else if track_temp_c < TEMP_COOL_C {
        TEMP_FACTOR_COOL
    } else {
        TEMP_FACTOR_NEUTRAL
    }
}

/// Mean tread remaining across the four corners (order FL, FR, RL, RR;
/// 1.0 = new tread).
pub fn average_wear(wear: &[f64; 4]) -> f64 {
    (wear[0] + wear[1] + wear[2] + wear[3]) / 4.0
}

/// D-05: laps until the 0.30 cliff threshold at the given adjusted rate,
/// floored at zero. A non-positive rate means no projection is possible.
#[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-safe guard: !(rate > 0) also rejects NaN
pub fn remaining_laps(avg_wear: f64, adjusted_rate: f64) -> usize {
    if !(adjusted_rate > 0.0) {
        return 0;
    }
    ((avg_wear - CLIFF_THRESHOLD) / adjusted_rate)
        .floor()
        .max(0.0) as usize
}

/// D-06 outcome: the effective cliff lap, the (possibly recomputed) remaining
/// laps and whether the historical cap was applied.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CliffLap {
    /// Effective cliff lap (absolute lap-age scale).
    pub cliff_lap: f64,
    /// Remaining laps consistent with the effective cliff.
    pub remaining_laps: usize,
    /// True when the historical cliff (not the projection) determined the cap.
    pub historical_applied: bool,
}

/// D-06: the cliff lap is min(historical, age + remaining), floored at the
/// current age; when the historical cap bites, the remaining laps are
/// recomputed from it. A historical value at or beyond the "no cliff" marker
/// (999) is ignored.
pub fn cliff_lap(
    age_laps: f64,
    remaining_laps: usize,
    historical_cliff_lap: Option<f64>,
) -> CliffLap {
    let raw = age_laps + remaining_laps as f64;
    let mut cliff = raw;
    let mut remaining = remaining_laps;
    let mut applied = false;
    if let Some(historical) = historical_cliff_lap {
        if historical.is_finite() && historical < DEFAULT_CLIFF {
            let capped = age_laps.max(historical.min(raw));
            if capped != raw {
                applied = true;
                cliff = capped;
                remaining = (capped - age_laps).max(0.0).floor() as usize;
            }
        }
    }
    CliffLap {
        cliff_lap: cliff,
        remaining_laps: remaining,
        historical_applied: applied,
    }
}

/// Where the adjusted wear rate came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateSource {
    /// Measured recent laps (or an explicit override).
    Recent,
    /// D-03 base rate scaled by the D-04 temperature factor.
    Base,
}

impl RateSource {
    /// ASCII label for surfaces and logs.
    pub fn as_str(self) -> &'static str {
        match self {
            RateSource::Recent => "recent",
            RateSource::Base => "base",
        }
    }
}

/// Inputs for the D-05/D-06 tyre-life projection.
#[derive(Debug, Clone, Copy)]
pub struct TyreLifeInput<'a> {
    /// Per-corner tread remaining, order FL, FR, RL, RR (1.0 = new).
    pub wear: &'a [f64; 4],
    /// Fitted compound.
    pub compound: Compound,
    /// Track temperature in degrees Celsius (drives the D-04 factor).
    pub track_temp_c: f64,
    /// Measured wear rates per lap, most recent last (the last 3 are used).
    pub recent_rates: &'a [f64],
    /// Current tyre age in laps.
    pub age_laps: f64,
    /// Historical cliff lap from the degradation fit, when available.
    pub historical_cliff_lap: Option<f64>,
    /// Explicit wear-rate override (tread fraction per lap); wins over everything.
    pub rate_override: Option<f64>,
}

impl<'a> TyreLifeInput<'a> {
    /// Minimal input: no recent rates, no historical cliff, no override.
    pub fn new(wear: &'a [f64; 4], compound: Compound, track_temp_c: f64, age_laps: f64) -> Self {
        TyreLifeInput {
            wear,
            compound,
            track_temp_c,
            recent_rates: &[],
            age_laps,
            historical_cliff_lap: None,
            rate_override: None,
        }
    }
}

/// D-05 + D-06 tyre-life projection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TyreLife {
    /// Mean tread remaining across the four corners.
    pub avg_wear: f64,
    /// D-03 base rate for the compound.
    pub base_rate: f64,
    /// D-04 factor applied to the base rate.
    pub temp_factor: f64,
    /// Rate actually used for the projection.
    pub adjusted_rate: f64,
    /// Whether `adjusted_rate` came from measurements or the base model.
    pub rate_source: RateSource,
    /// Laps of life left before the cliff (never negative).
    pub remaining_laps: usize,
    /// Effective cliff lap (D-06).
    pub cliff_lap: f64,
    /// Laps from now until the cliff (never negative).
    pub cliff_laps_from_now: f64,
    /// True when the historical cliff capped the projection (D-06).
    pub historical_applied: bool,
}

/// D-05 + D-06: remaining life and cliff projection for the current set.
pub fn tyre_life(input: TyreLifeInput) -> TyreLife {
    let avg_wear = average_wear(input.wear);
    let base_rate = wear_rate(input.compound);
    let factor = temp_factor(input.track_temp_c);

    let mut recent: Vec<f64> = input
        .recent_rates
        .iter()
        .copied()
        .filter(|r| r.is_finite() && *r > 0.0)
        .collect();
    if recent.len() > RECENT_RATE_WINDOW {
        recent = recent.split_off(recent.len() - RECENT_RATE_WINDOW);
    }
    let recent_mean = if recent.is_empty() {
        0.0
    } else {
        recent.iter().sum::<f64>() / recent.len() as f64
    };

    let override_rate = input.rate_override.filter(|r| r.is_finite() && *r > 0.0);
    let adjusted_rate = match override_rate {
        Some(r) => r,
        None if recent_mean > 0.0 => recent_mean,
        _ => base_rate * factor,
    };
    let rate_source = if override_rate.is_some() || recent_mean > 0.0 {
        RateSource::Recent
    } else {
        RateSource::Base
    };

    let remaining = remaining_laps(avg_wear, adjusted_rate);
    let outcome = cliff_lap(input.age_laps, remaining, input.historical_cliff_lap);
    TyreLife {
        avg_wear,
        base_rate,
        temp_factor: factor,
        adjusted_rate,
        rate_source,
        remaining_laps: outcome.remaining_laps,
        cliff_lap: outcome.cliff_lap,
        cliff_laps_from_now: (outcome.cliff_lap - input.age_laps).max(0.0),
        historical_applied: outcome.historical_applied,
    }
}

/// D-07 window (laps) for a compound: cold below the low bound, optimal up to
/// the high bound, hot up to high + 2, degraded beyond.
pub fn temp_window(compound: Compound) -> (u32, u32) {
    match compound {
        Compound::Soft => TEMP_WINDOW_SOFT,
        Compound::Medium => TEMP_WINDOW_MEDIUM,
        Compound::Hard => TEMP_WINDOW_HARD,
        Compound::Wet | Compound::Intermediate => TEMP_WINDOW_OTHER,
    }
}

/// D-07 temperature status of a set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TempStatus {
    /// Below the low bound of the compound window.
    Cold,
    /// Inside the optimal window.
    Optimal,
    /// Up to two laps past the optimal window.
    Hot,
    /// Beyond the hot band.
    Degraded,
}

impl TempStatus {
    /// ASCII label for surfaces, logs and the recommendation string.
    pub fn as_str(self) -> &'static str {
        match self {
            TempStatus::Cold => "cold",
            TempStatus::Optimal => "optimal",
            TempStatus::Hot => "hot",
            TempStatus::Degraded => "degraded",
        }
    }
}

/// D-07: classify a set by its age in laps within the compound window. The
/// input is the tyre AGE IN LAPS, not a temperature.
pub fn temp_status(compound: Compound, tyre_age_laps: f64) -> TempStatus {
    let (low, high) = temp_window(compound);
    let (low, high) = (f64::from(low), f64::from(high));
    let hot_limit = high + f64::from(HOT_LAPS_PAST_WINDOW);
    if tyre_age_laps < low {
        TempStatus::Cold
    } else if tyre_age_laps <= high {
        TempStatus::Optimal
    } else if tyre_age_laps <= hot_limit {
        TempStatus::Hot
    } else {
        TempStatus::Degraded
    }
}

/// One lap's wear reading for rate measurement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WearSample {
    /// Per-corner tread remaining, order FL, FR, RL, RR (1.0 = new).
    pub wear: [f64; 4],
    /// Tyre age in laps at this reading.
    pub tyre_age_laps: f64,
    /// Lap validity flag (D-12).
    pub valid: bool,
}

/// Wear rates per lap (tread fraction per lap) derived from consecutive valid
/// laps of the same stint. Most recent last.
pub fn measured_wear_rates(laps: &[WearSample]) -> Vec<f64> {
    let mut rates = Vec::new();
    for pair in laps.windows(2) {
        let (prev, cur) = (pair[0], pair[1]);
        if !cur.valid || !prev.valid || cur.tyre_age_laps <= prev.tyre_age_laps {
            continue;
        }
        let delta_age = cur.tyre_age_laps - prev.tyre_age_laps;
        let delta_wear = average_wear(&prev.wear) - average_wear(&cur.wear);
        if delta_age > 0.0 && delta_wear > 0.0 {
            rates.push(delta_wear / delta_age);
        }
    }
    rates
}

/// ASCII recommendation for the wear panel and the voice callout layer.
pub fn tyre_recommendation(life: &TyreLife, status: TempStatus) -> String {
    if life.remaining_laps == RECOMMEND_BOX_NOW_LAPS {
        // usize: `<= 0` degenerates to `== 0` (clippy absurd_extreme_comparisons).
        return "BOX NOW - tyre cliff reached".to_string();
    }
    if life.cliff_laps_from_now <= RECOMMEND_BOX_SOON_LAPS as f64 {
        return format!("BOX SOON - {:.0} laps to cliff", life.cliff_laps_from_now);
    }
    match status {
        TempStatus::Degraded => "PLAN A STOP - tyres degraded".to_string(),
        TempStatus::Hot => "MONITOR - tyres hot, wear elevated".to_string(),
        _ => format!("OK - {} laps of tyre life left", life.remaining_laps),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T-V2: Medium, wear [0.80, 0.80, 0.75, 0.75], track 38 deg C
    /// -> adjusted rate 0.07475, remaining 6 laps.
    #[test]
    fn tv2_medium_wear_at_hot_track() {
        let wear = [0.80, 0.80, 0.75, 0.75];
        let input = TyreLifeInput::new(&wear, Compound::Medium, 38.0, 3.0);
        let life = tyre_life(input);
        assert!((life.avg_wear - 0.775).abs() < 1e-12);
        assert!((life.base_rate - 0.065).abs() < 1e-12);
        assert!((life.temp_factor - 1.15).abs() < 1e-12);
        assert!((life.adjusted_rate - 0.07475).abs() < 1e-12);
        assert_eq!(life.rate_source, RateSource::Base);
        assert_eq!(life.remaining_laps, 6);
        assert!((life.cliff_lap - 9.0).abs() < 1e-12);
        assert!((life.cliff_laps_from_now - 6.0).abs() < 1e-12);
        assert!(!life.historical_applied);
    }

    #[test]
    fn recent_rates_win_and_only_last_three_count() {
        let wear = [0.70, 0.70, 0.70, 0.70];
        let rates = [0.50, 0.090, 0.095, 0.10]; // 0.50 is outside the window
        let input = TyreLifeInput {
            recent_rates: &rates,
            ..TyreLifeInput::new(&wear, Compound::Medium, 25.0, 5.0)
        };
        let life = tyre_life(input);
        assert!((life.adjusted_rate - 0.095).abs() < 1e-12);
        assert_eq!(life.rate_source, RateSource::Recent);
        assert_eq!(life.remaining_laps, 4); // floor((0.70 - 0.30) / 0.095)
    }

    #[test]
    fn remaining_laps_floors_at_zero() {
        assert_eq!(remaining_laps(0.775, 0.07475), 6);
        assert_eq!(remaining_laps(0.29, 0.05), 0); // already past the cliff
        assert_eq!(remaining_laps(0.775, 0.0), 0); // no rate: no projection
        assert_eq!(remaining_laps(0.775, -1.0), 0);
    }

    #[test]
    fn d06_historical_cliff_caps_and_recomputes() {
        // Projection says age 3 + 6 = 9; history says 5 -> cliff 5, 2 laps left.
        let capped = cliff_lap(3.0, 6, Some(5.0));
        assert!((capped.cliff_lap - 5.0).abs() < 1e-12);
        assert_eq!(capped.remaining_laps, 2);
        assert!(capped.historical_applied);

        // Historical beyond the projection changes nothing.
        let wider = cliff_lap(3.0, 6, Some(12.0));
        assert!((wider.cliff_lap - 9.0).abs() < 1e-12);
        assert_eq!(wider.remaining_laps, 6);
        assert!(!wider.historical_applied);

        // Historical at the no-cliff marker (999) is ignored.
        let none = cliff_lap(3.0, 6, Some(999.0));
        assert!((none.cliff_lap - 9.0).abs() < 1e-12);
        assert!(!none.historical_applied);

        // Historical below the current age is floored at the age.
        let floored = cliff_lap(3.0, 6, Some(2.0));
        assert!((floored.cliff_lap - 3.0).abs() < 1e-12);
        assert_eq!(floored.remaining_laps, 0);
        assert!(floored.historical_applied);
    }

    #[test]
    fn d04_temp_factors_follow_the_threshold_order() {
        assert!((temp_factor(42.0) - 1.30).abs() < 1e-12);
        assert!((temp_factor(38.0) - 1.15).abs() < 1e-12);
        assert!((temp_factor(25.0) - 1.0).abs() < 1e-12);
        assert!((temp_factor(12.0) - 0.85).abs() < 1e-12);
        assert!((temp_factor(8.0) - 0.75).abs() < 1e-12);
    }

    #[test]
    fn d07_temp_status_uses_age_in_laps_not_degrees() {
        // Medium window (2, 4): cold, optimal, hot, degraded bands.
        assert_eq!(temp_status(Compound::Medium, 1.0), TempStatus::Cold);
        assert_eq!(temp_status(Compound::Medium, 2.0), TempStatus::Optimal);
        assert_eq!(temp_status(Compound::Medium, 4.0), TempStatus::Optimal);
        assert_eq!(temp_status(Compound::Medium, 5.0), TempStatus::Hot);
        assert_eq!(temp_status(Compound::Medium, 6.0), TempStatus::Hot);
        assert_eq!(temp_status(Compound::Medium, 7.0), TempStatus::Degraded);
        // Hard window (2, 5) stretches the optimal band.
        assert_eq!(temp_status(Compound::Hard, 5.0), TempStatus::Optimal);
        assert_eq!(temp_status(Compound::Hard, 8.0), TempStatus::Degraded);
        // 38 degrees is a temperature, not an age: it must not map to "hot".
        assert_eq!(temp_status(Compound::Soft, 0.0), TempStatus::Cold);
        assert_eq!(temp_status(Compound::Wet, 2.0), TempStatus::Optimal);
    }

    #[test]
    fn recommendation_strings_are_ascii_and_actionable() {
        let wear = [0.30, 0.30, 0.30, 0.30]; // exactly at the cliff
        let life = tyre_life(TyreLifeInput::new(&wear, Compound::Medium, 25.0, 8.0));
        let rec = tyre_recommendation(&life, TempStatus::Degraded);
        assert!(rec.contains("BOX NOW"), "got: {rec}");

        let wear = [0.80, 0.80, 0.75, 0.75];
        let fresh = tyre_life(TyreLifeInput::new(&wear, Compound::Medium, 25.0, 3.0));
        let ok = tyre_recommendation(&fresh, TempStatus::Optimal);
        assert!(ok.contains("OK -"), "got: {ok}");

        // Hot status but plenty of life: monitor, not box.
        let mon = tyre_recommendation(&fresh, TempStatus::Hot);
        assert!(mon.contains("MONITOR"), "got: {mon}");

        // Every recommendation is pure ASCII (R-05).
        for text in [rec, ok, mon] {
            assert!(text.bytes().all(|b| b.is_ascii()), "non-ASCII: {text}");
        }
    }

    #[test]
    fn measured_wear_rates_from_consecutive_laps() {
        let laps = vec![
            WearSample {
                wear: [0.90, 0.90, 0.88, 0.88],
                tyre_age_laps: 1.0,
                valid: true,
            },
            WearSample {
                wear: [0.80, 0.80, 0.78, 0.78],
                tyre_age_laps: 2.0,
                valid: true,
            },
            WearSample {
                wear: [0.80, 0.80, 0.78, 0.78],
                tyre_age_laps: 3.0,
                valid: true,
            }, // no wear progress -> skipped
            WearSample {
                wear: [0.70, 0.70, 0.68, 0.68],
                tyre_age_laps: 4.0,
                valid: false,
            }, // invalid -> skipped
        ];
        let rates = measured_wear_rates(&laps);
        assert_eq!(rates.len(), 1);
        assert!((rates[0] - 0.10).abs() < 1e-12);
    }
}
