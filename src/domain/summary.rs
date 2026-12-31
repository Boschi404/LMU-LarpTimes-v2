//! Session summaries: practice, qualifying and race-pace understanding,
//! plus the thermal timeline derived from stored laps.
//!
//! Rust port of the Arena golden reference `src/lib/domain/summary.ts`
//! (1:1 behaviour). The thermal timeline is explicitly a PROXY series: the
//! archive stores tyre core temperatures, not track temperature, so any
//! weather read from it is ESTIMATED (the weather surface chips it as
//! such). Tyre core runs roughly `TYRE_CORE_TRACK_OFFSET_C` above track
//! temperature in the dry, which is the offset used when this series feeds
//! the D-04 temperature factor.
//!
//! Pure: no I/O, no clock, no framework imports.

use serde::{Deserialize, Serialize};

use crate::domain::sectors::{
    lap_time, optimal_lap, sector_summary, LapRecord, OptimalLap, SectorSummary,
};
use crate::domain::types::{
    mean, median, normalize_compound, Compound, DegradationModelFit, StintPlan, MIN_LAP_TIME,
};
use crate::domain::weather_radar::{forecast_weather_with, WeatherForecast, WeatherSample};

// ---------------------------------------------------------------------------
// Timeline constants (summary.ts `TYRE_CORE_TRACK_OFFSET_C` and friends)
// ---------------------------------------------------------------------------

/// Inferred wetness of a dry-compound lap (summary.ts `thermalTimeline`).
pub const WETNESS_DRY: f64 = 0.0;
/// Inferred wetness of an intermediate-compound lap.
pub const WETNESS_INTERMEDIATE: f64 = 0.45;
/// Inferred wetness of a wet-compound lap.
pub const WETNESS_WET: f64 = 0.85;
/// Tyre core runs roughly this much (Celsius) above track temperature in
/// the dry; the documented offset applied when this series feeds the D-04
/// temperature factor.
pub const TYRE_CORE_TRACK_OFFSET_C: f64 = 60.0;
/// Dry track-minus-ambient delta (Celsius) assumed when converting tyre
/// core temperatures into synthetic weather samples.
pub const TYRE_CORE_TO_TRACK_DELTA_C: f64 = 20.0;
/// Default forecast horizon (minutes) for `forecast_from_thermal`.
pub const THERMAL_FORECAST_HORIZON_MIN: f64 = 30.0;
/// A lap only counts as green once the tyres have at least this age (laps).
pub const GREEN_MIN_TYRE_AGE_LAPS: u32 = 2;
/// Long-run pace window: at most this many trailing green laps.
pub const LONG_RUN_WINDOW: usize = 8;

// ---------------------------------------------------------------------------
// Practice
// ---------------------------------------------------------------------------

/// True when the lap counts as green: valid, at least `MIN_LAP_TIME` long
/// and on tyres of age >= `GREEN_MIN_TYRE_AGE_LAPS` (out laps excluded).
pub fn is_green_lap(lap: &LapRecord) -> bool {
    lap.valid
        && lap_time(lap).is_some_and(|t| t >= MIN_LAP_TIME)
        && lap.tyre_age >= GREEN_MIN_TYRE_AGE_LAPS
}

/// Laps usable for pacing statistics: valid and at least `MIN_LAP_TIME`.
fn usable_laps(laps: &[LapRecord]) -> Vec<&LapRecord> {
    laps.iter()
        .filter(|l| l.valid && lap_time(l).is_some_and(|t| t >= MIN_LAP_TIME))
        .collect()
}

/// Practice session summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PracticeSummary {
    /// Total laps logged in the session.
    pub laps_logged: usize,
    /// Laps that are valid and at least `MIN_LAP_TIME` long.
    pub valid_laps: usize,
    /// Laps that additionally pass `is_green_lap` (age >= 2).
    pub green_laps: usize,
    /// Best valid lap time, seconds.
    pub best_lap_s: Option<f64>,
    /// Lap number of the best valid lap.
    pub best_lap_number: Option<u32>,
    /// Median green-lap time, seconds.
    pub median_green_s: Option<f64>,
    /// Median absolute deviation of the green laps around their median.
    pub consistency_s: Option<f64>,
    /// Median of the last up-to-8 green laps once 5 green laps exist.
    pub long_run_pace_s: Option<f64>,
    /// Median green-lap time with the fitted fuel effect removed.
    pub fuel_corrected_pace_s: Option<f64>,
}

/// Summarize a practice session against an optional degradation model
/// (`summarizePractice`).
pub fn summarize_practice(
    laps: &[LapRecord],
    model: Option<&DegradationModelFit>,
) -> PracticeSummary {
    let green: Vec<&LapRecord> = laps.iter().filter(|l| is_green_lap(l)).collect();
    let valid = usable_laps(laps);
    let best = valid.iter().min_by(|a, b| {
        let ta = lap_time(a).unwrap_or(f64::INFINITY);
        let tb = lap_time(b).unwrap_or(f64::INFINITY);
        ta.partial_cmp(&tb).unwrap_or(std::cmp::Ordering::Equal)
    });
    let times: Vec<f64> = green.iter().filter_map(|l| lap_time(l)).collect();
    let center = if times.is_empty() {
        None
    } else {
        Some(median(&times))
    };
    let consistency = match (times.len() > 1, center) {
        (true, Some(c)) => {
            let devs: Vec<f64> = times.iter().map(|t| (t - c).abs()).collect();
            Some(median(&devs))
        }
        _ => None,
    };
    let long_run = if green.len() >= 5 {
        let take = LONG_RUN_WINDOW.min(times.len());
        Some(median(&times[times.len() - take..]))
    } else {
        center
    };
    let fuel_corrected = match model {
        Some(m) if !green.is_empty() => {
            let corrected: Vec<f64> = green
                .iter()
                .filter_map(|l| lap_time(l).map(|t| t - m.alpha * l.fuel_start_l.unwrap_or(0.0)))
                .collect();
            Some(median(&corrected))
        }
        _ => None,
    };
    PracticeSummary {
        laps_logged: laps.len(),
        valid_laps: valid.len(),
        green_laps: green.len(),
        best_lap_s: best.and_then(|l| lap_time(l)),
        best_lap_number: best.map(|l| l.lap_number),
        median_green_s: center,
        consistency_s: consistency,
        long_run_pace_s: long_run,
        fuel_corrected_pace_s: fuel_corrected,
    }
}

// ---------------------------------------------------------------------------
// Qualifying
// ---------------------------------------------------------------------------

/// Qualifying session summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QualifyingSummary {
    /// Laps used (valid, at least `MIN_LAP_TIME`).
    pub laps_used: usize,
    /// Best lap time, seconds.
    pub best_lap_s: Option<f64>,
    /// Lap number of the best lap.
    pub best_lap_number: Option<u32>,
    /// Second-best lap time, seconds.
    pub second_best_s: Option<f64>,
    /// Theoretical best (sum of best micro-sectors), seconds.
    pub theoretical_best_s: Option<f64>,
    /// Best lap minus the theoretical best, seconds.
    pub gap_to_theoretical_s: Option<f64>,
    /// Reference pole time (falls back to the best lap), seconds.
    pub pole_s: Option<f64>,
    /// Best lap minus pole, seconds.
    pub gap_to_pole_s: Option<f64>,
    /// Median absolute deviation of the used laps (needs 3+ laps).
    pub consistency_s: Option<f64>,
}

/// Summarize a qualifying session (`summarizeQualifying`). The pole time
/// falls back to the best lap; without an explicit optimal lap the
/// theoretical best is composed from the given laps.
pub fn summarize_qualifying(
    laps: &[LapRecord],
    pole_s: Option<f64>,
    optimal: Option<&OptimalLap>,
) -> QualifyingSummary {
    let mut valid: Vec<f64> = usable_laps(laps)
        .iter()
        .filter_map(|l| lap_time(l))
        .collect();
    valid.sort_by(f64::total_cmp);
    let best = valid.first().copied();
    let second = valid.get(1).copied();
    let theoretical = optimal
        .map(|o| o.theoretical_best_s)
        .or_else(|| optimal_lap(laps).map(|o| o.theoretical_best_s));
    let pole = pole_s.or(best);
    let best_lap = usable_laps(laps).iter().copied().min_by(|a, b| {
        let ta = lap_time(a).unwrap_or(f64::INFINITY);
        let tb = lap_time(b).unwrap_or(f64::INFINITY);
        ta.partial_cmp(&tb).unwrap_or(std::cmp::Ordering::Equal)
    });
    let consistency = if valid.len() > 2 {
        let center = median(&valid);
        let devs: Vec<f64> = valid.iter().map(|t| (t - center).abs()).collect();
        Some(median(&devs))
    } else {
        None
    };
    QualifyingSummary {
        laps_used: valid.len(),
        best_lap_s: best,
        best_lap_number: best_lap.map(|l| l.lap_number),
        second_best_s: second,
        theoretical_best_s: theoretical,
        gap_to_theoretical_s: match (best, theoretical) {
            (Some(b), Some(th)) => Some(b - th),
            _ => None,
        },
        pole_s: pole,
        gap_to_pole_s: match (best, pole) {
            (Some(b), Some(p)) => Some(b - p),
            _ => None,
        },
        consistency_s: consistency,
    }
}

// ---------------------------------------------------------------------------
// Race pace
// ---------------------------------------------------------------------------

/// Pace statistics for one recorded stint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StintPace {
    /// 1-based stint number.
    pub stint_number: u32,
    /// Compound name run in the stint.
    pub compound: String,
    /// Stint length in laps (inclusive lap range).
    pub laps: u32,
    /// Mean green-lap time inside the stint, seconds.
    pub pace_s: Option<f64>,
    /// Best green-lap time inside the stint, seconds.
    pub best_s: Option<f64>,
    /// Mean residual of the stint's green laps against the degradation
    /// model (positive = slower than the model), seconds.
    pub lost_to_model_s: Option<f64>,
}

/// Race-pace summary across all recorded stints.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RacePaceSummary {
    /// Green laps in the session.
    pub green_laps: usize,
    /// Median green-lap time, seconds.
    pub median_green_s: Option<f64>,
    /// Median absolute deviation of the green laps around their median.
    pub consistency_s: Option<f64>,
    /// Mean stint pace when any stint has green laps, else the median.
    pub long_run_pace_s: Option<f64>,
    /// Median green-lap time with the fitted fuel effect removed.
    pub fuel_corrected_median_s: Option<f64>,
    /// Fitted tyre-age effect, seconds per lap (D-01 `beta_1`).
    pub degradation_per_lap_s: f64,
    /// Fitted cliff effect, seconds per lap (D-01 `beta_2`).
    pub cliff_loss_per_lap_s: f64,
    /// Per-stint pace statistics, in stint order.
    pub stint_paces: Vec<StintPace>,
}

/// Summarize race pace over the recorded stints (`summarizeRacePace`).
pub fn summarize_race_pace(
    laps: &[LapRecord],
    stints: &[StintPlan],
    model: &DegradationModelFit,
) -> RacePaceSummary {
    let green: Vec<&LapRecord> = laps.iter().filter(|l| is_green_lap(l)).collect();
    let times: Vec<f64> = green.iter().filter_map(|l| lap_time(l)).collect();
    let center = if times.is_empty() {
        None
    } else {
        Some(median(&times))
    };
    let stint_paces: Vec<StintPace> = stints
        .iter()
        .map(|stint| {
            let in_stint: Vec<&&LapRecord> = green
                .iter()
                .filter(|l| l.lap_number >= stint.start_lap && l.lap_number <= stint.end_lap)
                .collect();
            let stint_times: Vec<f64> = in_stint.iter().filter_map(|l| lap_time(l)).collect();
            let pace_s = if stint_times.is_empty() {
                None
            } else {
                Some(mean(&stint_times))
            };
            let best_s = stint_times.iter().copied().reduce(f64::min);
            let lost_to_model_s = if in_stint.is_empty() {
                None
            } else {
                let residuals: Vec<f64> = in_stint
                    .iter()
                    .filter_map(|l| {
                        lap_time(l).map(|t| {
                            t - (model.base_time
                                + model.alpha * l.fuel_start_l.unwrap_or(0.0)
                                + model.beta_1 * f64::from(l.tyre_age))
                        })
                    })
                    .collect();
                Some(mean(&residuals))
            };
            StintPace {
                stint_number: stint.number,
                compound: stint.compound.as_str().to_string(),
                laps: stint.end_lap - stint.start_lap + 1,
                pace_s,
                best_s,
                lost_to_model_s,
            }
        })
        .collect();
    let stint_means: Vec<f64> = stint_paces.iter().filter_map(|s| s.pace_s).collect();
    let long_run = if stint_means.is_empty() {
        center
    } else {
        Some(mean(&stint_means))
    };
    let fuel_corrected = if green.is_empty() {
        None
    } else {
        let corrected: Vec<f64> = green
            .iter()
            .filter_map(|l| lap_time(l).map(|t| t - model.alpha * l.fuel_start_l.unwrap_or(0.0)))
            .collect();
        Some(median(&corrected))
    };
    let consistency = match (times.len() > 1, center) {
        (true, Some(c)) => {
            let devs: Vec<f64> = times.iter().map(|t| (t - c).abs()).collect();
            Some(median(&devs))
        }
        _ => None,
    };
    RacePaceSummary {
        green_laps: green.len(),
        median_green_s: center,
        consistency_s: consistency,
        long_run_pace_s: long_run,
        fuel_corrected_median_s: fuel_corrected,
        degradation_per_lap_s: model.beta_1,
        cliff_loss_per_lap_s: model.beta_2,
        stint_paces,
    }
}

// ---------------------------------------------------------------------------
// Thermal timeline (ESTIMATED weather from stored laps)
// ---------------------------------------------------------------------------

/// One point of the thermal timeline.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ThermalPoint {
    /// Minutes since session start (rounded to 2 decimals).
    pub minute: f64,
    /// Mean tyre core temperature of the lap, Celsius.
    pub tyre_temp_c: f64,
    /// Inferred wetness from the compound: 0 dry, 0.45 intermediate, 0.85 wet.
    pub wetness: f64,
    /// Lap number the point was sampled at.
    pub lap_number: u32,
}

/// Thermal timeline from stored laps (`thermalTimeline`). The archive
/// stores tyre core temperatures, not track temperature, so this series is
/// a proxy: every derived weather value is ESTIMATED.
pub fn thermal_timeline(laps: &[LapRecord]) -> Vec<ThermalPoint> {
    let mut points: Vec<ThermalPoint> = Vec::new();
    let mut minute: f64 = 0.0;
    for lap in laps {
        let wetness = match normalize_compound(lap.compound.as_deref().unwrap_or("")) {
            Compound::Wet => WETNESS_WET,
            Compound::Intermediate => WETNESS_INTERMEDIATE,
            _ => WETNESS_DRY,
        };
        points.push(ThermalPoint {
            minute: (minute * 100.0).round() / 100.0,
            tyre_temp_c: mean(&lap.temp),
            wetness,
            lap_number: lap.lap_number,
        });
        minute += lap_time(lap).unwrap_or(0.0) / 60.0;
    }
    points
}

/// Forecast the weather from the thermal timeline over the default horizon
/// (`forecastFromThermal`). Core temperatures are converted with the
/// documented offset: track = core - 60 + 20, ambient = core - 60. The
/// result is ESTIMATED, not measured.
pub fn forecast_from_thermal(points: &[ThermalPoint]) -> WeatherForecast {
    forecast_from_thermal_with(points, THERMAL_FORECAST_HORIZON_MIN)
}

/// `forecast_from_thermal` with an explicit horizon in minutes.
pub fn forecast_from_thermal_with(points: &[ThermalPoint], horizon_min: f64) -> WeatherForecast {
    let samples: Vec<WeatherSample> = points
        .iter()
        .map(|p| WeatherSample {
            minute: p.minute,
            track_temp_c: p.tyre_temp_c - TYRE_CORE_TRACK_OFFSET_C + TYRE_CORE_TO_TRACK_DELTA_C,
            ambient_temp_c: p.tyre_temp_c - TYRE_CORE_TRACK_OFFSET_C,
            wetness: p.wetness,
        })
        .collect();
    forecast_weather_with(&samples, horizon_min, 0.0)
}

/// Sector totals of the fastest valid lap, used by the compare view
/// (`bestLapSectors`). Returns the lap and its sector summary.
pub fn best_lap_sectors(laps: &[LapRecord]) -> Option<(&LapRecord, SectorSummary)> {
    let valid = usable_laps(laps);
    let best = valid.iter().copied().min_by(|a, b| {
        let ta = lap_time(a).unwrap_or(f64::INFINITY);
        let tb = lap_time(b).unwrap_or(f64::INFINITY);
        ta.partial_cmp(&tb).unwrap_or(std::cmp::Ordering::Equal)
    })?;
    Some((best, sector_summary(best)))
}

// ---------------------------------------------------------------------------
// Tests (fixtures derived from the Arena contract numbers)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Fixture tolerance for derived statistics, absolute.
    const FIXTURE_TOLERANCE: f64 = 1e-9;

    /// The D-02-shaped test model used across the fixtures.
    fn model() -> DegradationModelFit {
        DegradationModelFit {
            base_time: 95.0,
            alpha: 0.04,
            beta_1: 0.05,
            beta_2: 0.3,
            cliff_lap: 8.0,
        }
    }

    /// One valid green lap with the given time, age, fuel and compound.
    fn lap(n: u32, t: f64) -> LapRecord {
        LapRecord {
            lap_number: n,
            lap_time_s: Some(t),
            valid: true,
            tyre_age: 3,
            fuel_start_l: Some(40.0),
            fuel_end_l: Some(36.4),
            compound: Some("Medium".to_string()),
            temp: [90.0, 90.0, 88.0, 88.0],
            ..LapRecord::default()
        }
    }

    /// Green-lap definition: valid, long enough, tyre age >= 2.
    #[test]
    fn green_lap_requires_age_and_validity() {
        let mut young = lap(1, 215.0);
        young.tyre_age = 1;
        assert!(!is_green_lap(&young));
        assert!(is_green_lap(&lap(2, 215.0)));
        let mut short = lap(3, 19.0);
        short.tyre_age = 5;
        assert!(!is_green_lap(&short));
        let mut invalid = lap(4, 215.0);
        invalid.valid = false;
        assert!(!is_green_lap(&invalid));
        let mut no_time = lap(5, 0.0);
        no_time.lap_time_s = None;
        assert!(!is_green_lap(&no_time));
    }

    /// Practice summary: counts, best, median, consistency, long run and
    /// the fuel-corrected median with the 0.04 s/L model.
    #[test]
    fn practice_summary_aggregates_green_laps() {
        let mut laps: Vec<LapRecord> = vec![
            lap(1, 215.0),
            lap(2, 216.0),
            lap(3, 214.0),
            lap(4, 215.5),
            lap(5, 216.5),
            lap(6, 215.2),
        ];
        let mut invalid = lap(7, 300.0);
        invalid.valid = false;
        laps.push(invalid);
        laps.push(lap(8, 19.0)); // below MIN_LAP_TIME
        let mut out_lap = lap(9, 215.0);
        out_lap.tyre_age = 1; // valid but not green
        laps.push(out_lap);

        let summary = summarize_practice(&laps, Some(&model()));
        assert_eq!(summary.laps_logged, 9);
        assert_eq!(summary.valid_laps, 7);
        assert_eq!(summary.green_laps, 6);
        assert!((summary.best_lap_s.unwrap() - 214.0).abs() < FIXTURE_TOLERANCE);
        assert_eq!(summary.best_lap_number, Some(3));
        // Median of [214, 215, 215.2, 215.5, 216, 216.5] = 215.35.
        assert!((summary.median_green_s.unwrap() - 215.35).abs() < FIXTURE_TOLERANCE);
        // Median of |devs around 215.35|:
        // [0.35, 0.65, 1.35, 0.15, 1.15, 0.15] -> median (0.35 + 0.65) / 2.
        assert!((summary.consistency_s.unwrap() - 0.5).abs() < FIXTURE_TOLERANCE);
        // 6 green laps >= 5: median of the last min(8, 6) = all six.
        assert!((summary.long_run_pace_s.unwrap() - 215.35).abs() < FIXTURE_TOLERANCE);
        // Fuel correction shifts the median by alpha * 40 = 1.6.
        assert!((summary.fuel_corrected_pace_s.unwrap() - 213.75).abs() < FIXTURE_TOLERANCE);

        // Without a model there is no fuel-corrected pace; with fewer than
        // 5 green laps the long run falls back to the median.
        let plain = summarize_practice(&laps, None);
        assert!(plain.fuel_corrected_pace_s.is_none());
        let few = summarize_practice(&laps[..4], None);
        assert_eq!(few.green_laps, 4);
        assert!(
            (few.long_run_pace_s.unwrap() - few.median_green_s.unwrap()).abs() < FIXTURE_TOLERANCE
        );
        assert!(summarize_practice(&[], None).best_lap_s.is_none());
    }

    /// Qualifying summary: best, second best, theoretical gap, pole gap and
    /// consistency over four laps.
    #[test]
    fn qualifying_summary_ranks_and_gaps() {
        let laps = vec![lap(1, 215.0), lap(2, 214.0), lap(3, 216.0), lap(4, 213.5)];
        let optimal = OptimalLap {
            best: vec![8.9; 24],
            owners: vec![1; 24],
            theoretical_best_s: 212.9,
            laps: 4,
            composed: true,
        };
        let summary = summarize_qualifying(&laps, Some(212.0), Some(&optimal));
        assert_eq!(summary.laps_used, 4);
        assert!((summary.best_lap_s.unwrap() - 213.5).abs() < FIXTURE_TOLERANCE);
        assert_eq!(summary.best_lap_number, Some(4));
        assert!((summary.second_best_s.unwrap() - 214.0).abs() < FIXTURE_TOLERANCE);
        assert!((summary.gap_to_theoretical_s.unwrap() - 0.6).abs() < FIXTURE_TOLERANCE);
        assert!((summary.gap_to_pole_s.unwrap() - 1.5).abs() < FIXTURE_TOLERANCE);
        // Median 214.5, |devs| = [0.5, 0.5, 1.5, 1.0] -> median 0.75.
        assert!((summary.consistency_s.unwrap() - 0.75).abs() < FIXTURE_TOLERANCE);

        // Pole falls back to the best lap: gap 0.
        let no_pole = summarize_qualifying(&laps, None, Some(&optimal));
        assert!((no_pole.pole_s.unwrap() - 213.5).abs() < FIXTURE_TOLERANCE);
        assert!(no_pole.gap_to_pole_s.unwrap().abs() < FIXTURE_TOLERANCE);
        // Without an explicit optimal lap the theoretical best is composed.
        let mut with_ms = laps.clone();
        with_ms[0].sector_times.ms = Some(vec![9.0; 24]);
        with_ms[1].sector_times.ms = Some(vec![8.5; 24]);
        let composed = summarize_qualifying(&with_ms, None, None);
        assert!(composed.theoretical_best_s.is_some());
        assert!(composed.theoretical_best_s.unwrap() < 215.0);
        assert!(summarize_qualifying(&[], None, None).best_lap_s.is_none());
    }

    /// Race pace: stint paces, model residuals, long run and the
    /// degradation/cliff read-outs from the model.
    #[test]
    fn race_pace_summary_breaks_down_stints() {
        let mut laps: Vec<LapRecord> = Vec::new();
        let times = [215.0, 216.0, 217.0, 218.0, 219.0, 220.0];
        for (i, &t) in times.iter().enumerate() {
            let mut l = lap(i as u32 + 1, t);
            l.tyre_age = i as u32 + 3;
            laps.push(l);
        }
        let stints = vec![
            StintPlan {
                number: 1,
                compound: Compound::Medium,
                start_lap: 1,
                end_lap: 3,
            },
            StintPlan {
                number: 2,
                compound: Compound::Hard,
                start_lap: 4,
                end_lap: 6,
            },
        ];
        let summary = summarize_race_pace(&laps, &stints, &model());
        assert_eq!(summary.green_laps, 6);
        // Median of [215..220] = (217 + 218) / 2.
        assert!((summary.median_green_s.unwrap() - 217.5).abs() < FIXTURE_TOLERANCE);
        assert!((summary.consistency_s.unwrap() - 1.5).abs() < FIXTURE_TOLERANCE);
        // Long run = mean of the stint means (216 and 219).
        assert!((summary.long_run_pace_s.unwrap() - 217.5).abs() < FIXTURE_TOLERANCE);
        // Fuel correction shifts the median by 1.6.
        assert!((summary.fuel_corrected_median_s.unwrap() - 215.9).abs() < FIXTURE_TOLERANCE);
        assert!((summary.degradation_per_lap_s - 0.05).abs() < FIXTURE_TOLERANCE);
        assert!((summary.cliff_loss_per_lap_s - 0.3).abs() < FIXTURE_TOLERANCE);

        assert_eq!(summary.stint_paces.len(), 2);
        let s1 = &summary.stint_paces[0];
        assert_eq!(s1.compound, "Medium");
        assert_eq!(s1.laps, 3);
        assert!((s1.pace_s.unwrap() - 216.0).abs() < FIXTURE_TOLERANCE);
        assert!((s1.best_s.unwrap() - 215.0).abs() < FIXTURE_TOLERANCE);
        // Residuals vs the model: 215 - (95 + 1.6 + 0.15) = 118.25, then
        // 119.2 and 120.15 -> mean 119.2.
        assert!((s1.lost_to_model_s.unwrap() - 119.2).abs() < FIXTURE_TOLERANCE);
        let s2 = &summary.stint_paces[1];
        assert_eq!(s2.compound, "Hard");
        assert!((s2.pace_s.unwrap() - 219.0).abs() < FIXTURE_TOLERANCE);

        // An empty stint range yields pace None and no long-run contribution.
        let empty = vec![StintPlan {
            number: 1,
            compound: Compound::Soft,
            start_lap: 20,
            end_lap: 25,
        }];
        let none = summarize_race_pace(&laps, &empty, &model());
        assert!(none.stint_paces[0].pace_s.is_none());
        assert!(none.stint_paces[0].lost_to_model_s.is_none());
        assert_eq!(none.stint_paces[0].laps, 6);
    }

    /// Thermal timeline: compound-driven wetness, minute accumulation and
    /// the mean core temperature per lap.
    #[test]
    fn thermal_timeline_estimates_wetness_from_compound() {
        let mut wet = lap(2, 120.0);
        wet.compound = Some("Intermediate".to_string());
        let mut rain = lap(3, 150.0);
        rain.compound = Some("Wet".to_string());
        let mut sloppy = lap(4, 90.0);
        sloppy.compound = Some("wet".to_string()); // sim string variant
        let laps = vec![lap(1, 90.0), wet, rain, sloppy];
        let points = thermal_timeline(&laps);
        assert_eq!(points.len(), 4);
        assert!((points[0].minute - 0.0).abs() < FIXTURE_TOLERANCE);
        assert!((points[1].minute - 1.5).abs() < FIXTURE_TOLERANCE);
        assert!((points[2].minute - 3.5).abs() < FIXTURE_TOLERANCE);
        assert!((points[3].minute - 6.0).abs() < FIXTURE_TOLERANCE);
        assert!((points[0].wetness - WETNESS_DRY).abs() < FIXTURE_TOLERANCE);
        assert!((points[1].wetness - WETNESS_INTERMEDIATE).abs() < FIXTURE_TOLERANCE);
        assert!((points[2].wetness - WETNESS_WET).abs() < FIXTURE_TOLERANCE);
        assert!((points[3].wetness - WETNESS_WET).abs() < FIXTURE_TOLERANCE);
        // Mean of [90, 90, 88, 88].
        assert!((points[0].tyre_temp_c - 89.0).abs() < FIXTURE_TOLERANCE);
        assert_eq!(points[2].lap_number, 3);
        assert!(thermal_timeline(&[]).is_empty());
    }

    /// The thermal-to-weather conversion applies the documented -60 offset
    /// (track = core - 40, ambient = core - 60).
    #[test]
    fn forecast_from_thermal_applies_the_core_offset() {
        let laps = vec![lap(1, 90.0), lap(2, 90.0)];
        let points = thermal_timeline(&laps);
        let forecast = forecast_from_thermal(&points);
        assert!(forecast.available);
        assert!(
            (forecast.now.track_temp_c - 49.0).abs() < FIXTURE_TOLERANCE,
            "track = {}",
            forecast.now.track_temp_c
        );
        assert!(
            (forecast.now.ambient_temp_c - 29.0).abs() < FIXTURE_TOLERANCE,
            "ambient = {}",
            forecast.now.ambient_temp_c
        );
        assert!((forecast.now.wetness - WETNESS_DRY).abs() < FIXTURE_TOLERANCE);
    }

    /// Best-lap sectors pick the fastest valid lap and its summary.
    #[test]
    fn best_lap_sectors_returns_fastest_lap_summary() {
        let mut a = lap(1, 215.0);
        a.sector_times.s1 = 70.0;
        a.sector_times.s2 = 71.0;
        a.sector_times.s3 = 73.0;
        let mut b = lap(2, 214.0);
        b.sector_times.s1 = 71.0;
        b.sector_times.s2 = 71.0;
        b.sector_times.s3 = 72.0;
        let laps = [a, b];
        let (best, sectors) = best_lap_sectors(&laps).unwrap();
        assert_eq!(best.lap_number, 2);
        assert!((sectors.s1 - 71.0).abs() < FIXTURE_TOLERANCE);
        assert!((sectors.s3 - 72.0).abs() < FIXTURE_TOLERANCE);
        assert!(!sectors.derived);
        let mut invalid = lap(3, 100.0);
        invalid.valid = false;
        assert!(best_lap_sectors(&[invalid]).is_none());
        assert!(best_lap_sectors(&[]).is_none());
    }
}
