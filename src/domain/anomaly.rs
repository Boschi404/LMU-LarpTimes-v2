//! MAD-based anomaly detection over lap times and degradation residuals.
//!
//! Rust port of the Arena golden reference `src/lib/domain/anomaly.ts`
//! (1:1 behaviour, checks A-1 and A-2): median absolute deviation with the
//! 0.6745 consistency factor, a normal-consistent fallback scale when the MAD
//! collapses, and a residual floor so model outliers only flag above it.

use serde::{Deserialize, Serialize};

use crate::domain::sectors::{lap_time, median, LapRecord};

/// Consistency factor of the modified z-score (Iglewicz & Hoaglin).
pub const MAD_SCALE_FACTOR: f64 = 0.6745;
/// Normal-consistent fallback factor applied when the MAD collapses to zero.
pub const NORMAL_CONSISTENT_FACTOR: f64 = 1.2533;
/// Flag threshold on the modified z-score (types.ts `D.MAD_THRESHOLD`).
pub const MAD_THRESHOLD: f64 = 3.5;
/// D-12 lap validity: laps shorter than this are excluded from the scan.
pub const MIN_LAP_TIME_S: f64 = 20.0;
/// Minimum usable samples before the scan flags anything.
pub const MIN_SAMPLES: usize = 4;
/// Epsilon below which the MAD counts as collapsed.
pub const MAD_COLLAPSE_EPSILON: f64 = 1e-9;
/// Default residual floor, seconds: smaller residuals never flag (A-2).
pub const RESIDUAL_FLOOR_S: f64 = 0.75;

/// Kind of an anomaly flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnomalyKind {
    /// Lap significantly slower than the median.
    Slow,
    /// Lap significantly quicker than the median.
    Fast,
    /// Residual outlier against the degradation model.
    ModelOutlier,
}

/// One flagged lap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnomalyFlag {
    /// 1-based lap number.
    pub lap_number: u32,
    /// The evaluated value (lap time in seconds).
    pub value: f64,
    /// Modified z-score at flag time.
    pub z: f64,
    /// What kind of outlier this is.
    pub kind: AnomalyKind,
    /// Human-readable detail (v1/Arena wording).
    pub detail: String,
}

/// Full report of a lap-time anomaly scan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnomalyReport {
    /// Median lap time of the usable laps, seconds.
    pub median: f64,
    /// Raw median absolute deviation, seconds.
    pub mad: f64,
    /// Robust scale actually used for the z-scores (may be the fallback).
    pub scale: f64,
    /// Threshold the scan ran with.
    pub threshold: f64,
    /// Flagged laps in scan order.
    pub flags: Vec<AnomalyFlag>,
    /// Number of laps evaluated.
    pub evaluated: usize,
}

/// Robust scale around `center`: the MAD when it survives, else the
/// normal-consistent mean absolute deviation (anomaly.ts `robustScale`).
pub fn robust_scale(values: &[f64], center: f64) -> f64 {
    let abs_dev: Vec<f64> = values.iter().map(|v| (v - center).abs()).collect();
    let mad = median(&abs_dev);
    if mad > MAD_COLLAPSE_EPSILON {
        return mad;
    }
    let sum: f64 = abs_dev.iter().sum();
    let mean_abs = sum / values.len().max(1) as f64;
    NORMAL_CONSISTENT_FACTOR * mean_abs
}

/// Modified z-score: `0.6745 * (value - center) / scale`; 0 when the scale
/// collapsed (anomaly.ts `modifiedZ`).
pub fn modified_z(value: f64, center: f64, scale: f64) -> f64 {
    if scale < MAD_COLLAPSE_EPSILON {
        return 0.0;
    }
    (MAD_SCALE_FACTOR * (value - center)) / scale
}

/// MAD scan over lap times with the default threshold (check A-1).
pub fn detect_lap_time_anomalies(laps: &[LapRecord]) -> AnomalyReport {
    detect_lap_time_anomalies_with(laps, MAD_THRESHOLD)
}

/// MAD scan over lap times with an explicit threshold
/// (anomaly.ts `detectLapTimeAnomalies`).
pub fn detect_lap_time_anomalies_with(laps: &[LapRecord], threshold: f64) -> AnomalyReport {
    let usable: Vec<&LapRecord> = laps
        .iter()
        .filter(|l| l.valid && lap_time(l).is_some_and(|t| t >= MIN_LAP_TIME_S))
        .collect();
    let times: Vec<f64> = usable.iter().filter_map(|l| lap_time(l)).collect();
    if times.len() < MIN_SAMPLES {
        return AnomalyReport {
            median: median(&times),
            mad: 0.0,
            scale: 0.0,
            threshold,
            flags: Vec::new(),
            evaluated: times.len(),
        };
    }

    let center = median(&times);
    let abs_dev: Vec<f64> = times.iter().map(|t| (t - center).abs()).collect();
    let mad = median(&abs_dev);
    let scale = robust_scale(&times, center);
    let mut flags: Vec<AnomalyFlag> = Vec::new();
    for lap in &usable {
        let t = lap_time(lap).unwrap_or(f64::NAN);
        let z = modified_z(t, center, scale);
        if z.abs() > threshold {
            let detail = if z > 0.0 {
                format!("Lap {:.2} s is {:.2} s off the median", t, t - center)
            } else {
                format!(
                    "Lap {:.2} s is {:.2} s quicker than the median",
                    t,
                    center - t
                )
            };
            flags.push(AnomalyFlag {
                lap_number: lap.lap_number,
                value: t,
                z,
                kind: if z > 0.0 {
                    AnomalyKind::Slow
                } else {
                    AnomalyKind::Fast
                },
                detail,
            });
        }
    }
    AnomalyReport {
        median: center,
        mad,
        scale,
        threshold,
        flags,
        evaluated: times.len(),
    }
}

/// Residual outlier scan with the default threshold and floor (check A-2).
pub fn detect_residual_anomalies(laps: &[LapRecord], residuals: &[f64]) -> Vec<AnomalyFlag> {
    detect_residual_anomalies_with(laps, residuals, MAD_THRESHOLD, RESIDUAL_FLOOR_S)
}

/// Residual outlier scan against the degradation model with explicit
/// threshold and floor (anomaly.ts `detectResidualAnomalies`). The floor
/// keeps tiny residuals from flagging (A-2 semantics); the scan returns no
/// flags when the lap list and residual list disagree or are too short.
pub fn detect_residual_anomalies_with(
    laps: &[LapRecord],
    residuals: &[f64],
    threshold: f64,
    floor_s: f64,
) -> Vec<AnomalyFlag> {
    let usable: Vec<&LapRecord> = laps
        .iter()
        .filter(|l| l.valid && lap_time(l).is_some_and(|t| t >= MIN_LAP_TIME_S))
        .collect();
    if usable.len() != residuals.len() || usable.len() < MIN_SAMPLES {
        return Vec::new();
    }
    let abs: Vec<f64> = residuals.iter().map(|r| r.abs()).collect();
    let center = median(&abs);
    let scale = robust_scale(&abs, center);
    let mut flags: Vec<AnomalyFlag> = Vec::new();
    for (i, &r) in residuals.iter().enumerate() {
        let z = modified_z(r.abs(), center, scale);
        if r.abs() > floor_s && z.abs() > threshold {
            let lap = usable[i];
            let t = lap_time(lap).unwrap_or(f64::NAN);
            let magnitude = if r >= 0.0 {
                format!("+{:.2}", r)
            } else {
                format!("{:.2}", r)
            };
            flags.push(AnomalyFlag {
                lap_number: lap.lap_number,
                value: t,
                z,
                kind: AnomalyKind::ModelOutlier,
                detail: format!("Residual {} s against the degradation model", magnitude),
            });
        }
    }
    flags
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::sectors::SectorTimes;

    /// One valid lap at `t` seconds.
    fn lap(n: u32, t: f64) -> LapRecord {
        LapRecord {
            lap_number: n,
            lap_time_s: Some(t),
            valid: true,
            sector_times: SectorTimes::default(),
            ..LapRecord::default()
        }
    }

    /// Arena check A-1 fixture: 20 laps at 215 s + (i % 4) * 0.12 with a
    /// single 232 s lap at index 11 (lap number 12).
    fn a1_laps() -> Vec<LapRecord> {
        (0..20)
            .map(|i| {
                let t = if i == 11 {
                    232.0
                } else {
                    215.0 + (i % 4) as f64 * 0.12
                };
                lap(i as u32 + 1, t)
            })
            .collect()
    }

    #[test]
    fn a1_flags_a_single_slow_lap_at_12() {
        let report = detect_lap_time_anomalies(&a1_laps());
        let flagged: Vec<u32> = report.flags.iter().map(|f| f.lap_number).collect();
        assert_eq!(flagged, vec![12]);
        assert!(
            (report.median - 215.18).abs() < 1e-9,
            "median = {}",
            report.median
        );
        assert!((report.mad - 0.12).abs() < 1e-9, "mad = {}", report.mad);
        assert_eq!(report.evaluated, 20);
        let flag = &report.flags[0];
        assert_eq!(flag.kind, AnomalyKind::Slow);
        assert!((flag.value - 232.0).abs() < 1e-9);
        assert!(flag.z > MAD_THRESHOLD);
        assert!(flag.detail.contains("16.82 s off the median"));
    }

    #[test]
    fn a2_residual_scan_flags_model_outliers_only_above_the_floor() {
        let laps: Vec<LapRecord> = (1..=12).map(|i| lap(i, 215.0)).collect();
        let residuals: Vec<f64> = (0..12)
            .map(|i| {
                if i == 5 {
                    2.4
                } else {
                    0.05 * if i % 2 == 0 { 1.0 } else { -1.0 }
                }
            })
            .collect();
        let flags = detect_residual_anomalies(&laps, &residuals);
        assert_eq!(flags.len(), 1);
        assert_eq!(flags[0].lap_number, 6);
        assert_eq!(flags[0].kind, AnomalyKind::ModelOutlier);
        assert!(flags[0].z > MAD_THRESHOLD);
        assert_eq!(
            flags[0].detail,
            "Residual +2.40 s against the degradation model"
        );
    }

    #[test]
    fn residual_scan_needs_matching_and_enough_samples() {
        let laps = vec![lap(1, 215.0), lap(2, 215.0), lap(3, 215.0)];
        assert!(detect_residual_anomalies(&laps, &[0.0; 3]).is_empty()); // too short
        let laps4 = vec![lap(1, 215.0), lap(2, 215.0), lap(3, 215.0), lap(4, 215.0)];
        assert!(detect_residual_anomalies(&laps4, &[0.1, 0.1, 0.1]).is_empty()); // length mismatch
        assert!(detect_residual_anomalies(&laps4, &[0.0; 4]).is_empty()); // nothing above floor
    }

    #[test]
    fn too_few_laps_return_an_empty_report() {
        let laps = vec![lap(1, 215.0), lap(2, 232.0), lap(3, 214.0)];
        let report = detect_lap_time_anomalies(&laps);
        assert!(report.flags.is_empty());
        assert_eq!(report.evaluated, 3);
        assert_eq!(report.scale, 0.0);
    }

    #[test]
    fn invalid_and_short_laps_are_excluded_from_the_scan() {
        let mut laps: Vec<LapRecord> = (0..6)
            .map(|i| lap(i as u32 + 1, 215.0 + i as f64 * 0.1))
            .collect();
        laps.push(lap(7, 5.0)); // below MIN_LAP_TIME_S: excluded
        let mut invalid = lap(8, 300.0);
        invalid.valid = false;
        laps.push(invalid);
        let report = detect_lap_time_anomalies(&laps);
        assert_eq!(report.evaluated, 6);
        assert!(report.flags.is_empty());
    }

    #[test]
    fn modified_z_is_zero_when_the_scale_collapsed() {
        assert_eq!(modified_z(232.0, 215.0, 0.0), 0.0);
        assert!((modified_z(216.2, 215.0, 0.12) - MAD_SCALE_FACTOR * 1.2 / 0.12).abs() < 1e-12);
    }

    #[test]
    fn robust_scale_falls_back_when_mad_collapses() {
        // A-2 shape: one big value, the rest identical -> MAD collapses.
        let values = [0.05, 0.05, 0.05, 2.4];
        let center = 0.05;
        let scale = robust_scale(&values, center);
        let expected = NORMAL_CONSISTENT_FACTOR * (2.35 / 4.0);
        assert!((scale - expected).abs() < 1e-12, "scale = {}", scale);
        // Healthy spread: scale equals the raw MAD.
        let spread = [215.0, 215.2, 215.4, 216.0];
        let center = 215.3;
        // |devs| = [0.3, 0.1, 0.1, 0.7] -> median = (0.1 + 0.3) / 2.
        assert!((robust_scale(&spread, center) - 0.2).abs() < 1e-9);
    }
}
