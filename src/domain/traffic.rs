//! Traffic awareness: nearby-car gaps, the live traffic report, and
//! residual-based traffic-in-lap detection with loss attribution per stint.
//!
//! Rust port of the Arena golden reference `src/lib/domain/traffic.ts`
//! (1:1 behaviour, check A-6). The TS `StintRecord` maps onto the shared
//! `types::StintPlan` (stint number, compound, inclusive 1-based lap range).
//!
//! Pure and deterministic: no I/O, no clock.

use serde::{Deserialize, Serialize};

use crate::domain::sectors::{lap_time, LapRecord};
use crate::domain::types::{mean, StintPlan, MIN_LAP_TIME};

// ---------------------------------------------------------------------------
// Traffic constants (traffic.ts `TRAFFIC` and the projection bounds)
// ---------------------------------------------------------------------------

/// Cars inside this gap window (seconds, absolute) are treated as traffic.
pub const TRAFFIC_WINDOW_S: f64 = 2.5;
/// A car ahead inside this pace delta (seconds per lap) is a passing target.
pub const TRAFFIC_SLOWER_DELTA_S: f64 = 0.4;
/// Residual (seconds) above which a lap is treated as traffic-affected.
pub const TRAFFIC_LAP_LOSS_THRESHOLD_S: f64 = 0.25;
/// Cap (seconds) on the projected time lost to one slower car per lap.
pub const TRAFFIC_LOSS_CAP_S: f64 = 1.8;
/// Floor (seconds) on the projected time lost to one slower car per lap.
pub const TRAFFIC_LOSS_FLOOR_S: f64 = 0.1;
/// Fraction of the pace delta converted into per-lap loss while stuck behind.
pub const TRAFFIC_LOSS_PACE_FRACTION: f64 = 0.35;

// ---------------------------------------------------------------------------
// Nearby cars and the live report
// ---------------------------------------------------------------------------

/// Car class, v1 wire format: "Hypercar" | "LMP2" | "LMGT3".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CarClass {
    /// Top prototype class.
    #[serde(rename = "Hypercar")]
    Hypercar,
    /// Second prototype class.
    #[serde(rename = "LMP2")]
    Lmp2,
    /// GT class.
    #[serde(rename = "LMGT3")]
    Lmgt3,
}

impl CarClass {
    /// ASCII label, matching the v1 wire strings.
    pub fn as_str(self) -> &'static str {
        match self {
            CarClass::Hypercar => "Hypercar",
            CarClass::Lmp2 => "LMP2",
            CarClass::Lmgt3 => "LMGT3",
        }
    }
}

/// One nearby car relative to the player.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrafficCar {
    /// Racing number of the other car.
    pub car_number: u32,
    /// Class of the other car.
    pub car_class: CarClass,
    /// Gap in seconds relative to the player; negative = ahead.
    pub gap_s: f64,
    /// True when the car is on the same lap as the player.
    pub same_lap: bool,
    /// Race position of the other car.
    pub position: u32,
    /// Relative pace in seconds per lap (positive = slower than the player).
    pub relative_pace_s: f64,
}

/// Traffic situation around the player for the current lap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrafficReport {
    /// True when a slower car ahead is blocking (a passing target).
    pub in_traffic: bool,
    /// Nearby cars, nearest gap first.
    pub cars: Vec<TrafficCar>,
    /// Nearest car ahead inside the window, if any.
    pub ahead: Option<TrafficCar>,
    /// Nearest car behind inside the window, if any.
    pub behind: Option<TrafficCar>,
    /// Estimated time lost over the next lap while stuck behind slower traffic.
    pub projected_loss_s: f64,
    /// Human-readable advice for the overlay / voice layer.
    pub advice: String,
}

/// Cars inside the default window, sorted by absolute gap (`nearbyCars`).
pub fn nearby_cars(cars: &[TrafficCar]) -> Vec<TrafficCar> {
    nearby_cars_with(cars, TRAFFIC_WINDOW_S)
}

/// `nearby_cars` with an explicit window.
pub fn nearby_cars_with(cars: &[TrafficCar], window_s: f64) -> Vec<TrafficCar> {
    let mut nearby: Vec<TrafficCar> = cars
        .iter()
        .filter(|c| c.gap_s.abs() <= window_s)
        .cloned()
        .collect();
    nearby.sort_by(|a, b| {
        a.gap_s
            .abs()
            .partial_cmp(&b.gap_s.abs())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    nearby
}

/// Live traffic report with the default window (`trafficReport`).
pub fn traffic_report(cars: &[TrafficCar]) -> TrafficReport {
    traffic_report_with(cars, TRAFFIC_WINDOW_S)
}

/// `traffic_report` with an explicit window. A car ahead that is slower by
/// more than `TRAFFIC_SLOWER_DELTA_S` flags `in_traffic` and produces the
/// projected per-lap loss: pace delta * `TRAFFIC_LOSS_PACE_FRACTION`,
/// scaled by the remaining gap share, floored and capped.
pub fn traffic_report_with(cars: &[TrafficCar], window_s: f64) -> TrafficReport {
    let nearby = nearby_cars_with(cars, window_s);
    let ahead = nearby.iter().find(|c| c.gap_s < 0.0).cloned();
    let behind = nearby.iter().find(|c| c.gap_s > 0.0).cloned();
    let slower_ahead = ahead
        .as_ref()
        .filter(|c| c.relative_pace_s > TRAFFIC_SLOWER_DELTA_S);
    let in_traffic = slower_ahead.is_some();
    let projected_loss_s = slower_ahead
        .map(|c| {
            let raw =
                c.relative_pace_s * TRAFFIC_LOSS_PACE_FRACTION * (1.0 - c.gap_s.abs() / window_s);
            raw.clamp(TRAFFIC_LOSS_FLOOR_S, TRAFFIC_LOSS_CAP_S)
        })
        .unwrap_or(0.0);
    let advice = match slower_ahead {
        Some(c) => format!(
            "Traffic: car {} ({}) {:.1} s ahead, {:.1} s/lap slower: plan the pass before the pit window closes",
            c.car_number,
            c.car_class.as_str(),
            c.gap_s.abs(),
            c.relative_pace_s
        ),
        None => match ahead.as_ref() {
            Some(c) => format!(
                "Car {} ahead is matching pace; stay in the fuel-save window",
                c.car_number
            ),
            None => "Track clear inside the traffic window".to_string(),
        },
    };
    TrafficReport {
        in_traffic,
        cars: nearby,
        ahead,
        behind,
        projected_loss_s,
        advice,
    }
}

// ---------------------------------------------------------------------------
// Traffic-in-lap detection and per-stint attribution
// ---------------------------------------------------------------------------

/// One lap's traffic loss attributed from the degradation residual.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TrafficLoss {
    /// 1-based lap number.
    pub lap_number: u32,
    /// Time lost to traffic on the lap (residual floored at zero), seconds.
    pub loss_s: f64,
    /// True when the residual exceeds the threshold.
    pub flagged: bool,
}

/// Detect traffic-affected laps from degradation residuals with the default
/// threshold (`trafficLosses`).
pub fn traffic_losses(laps: &[LapRecord], residuals: &[f64]) -> Vec<TrafficLoss> {
    traffic_losses_with(laps, residuals, TRAFFIC_LAP_LOSS_THRESHOLD_S)
}

/// `traffic_losses` with an explicit threshold. A lap is usable when it is
/// valid and at least `MIN_LAP_TIME` long; when the usable laps and the
/// residuals disagree in length nothing is attributed.
///
/// Traffic-in-lap detection from degradation residuals: a lap that is
/// slower than the model by more than the threshold, without being a pit
/// or out lap filter concern here (callers pass already-filtered laps),
/// is attributed to traffic.
pub fn traffic_losses_with(
    laps: &[LapRecord],
    residuals: &[f64],
    threshold_s: f64,
) -> Vec<TrafficLoss> {
    let usable: Vec<&LapRecord> = laps
        .iter()
        .filter(|l| l.valid && lap_time(l).is_some_and(|t| t >= MIN_LAP_TIME))
        .collect();
    if usable.len() != residuals.len() {
        return Vec::new();
    }
    usable
        .iter()
        .zip(residuals.iter())
        .map(|(lap, &residual)| TrafficLoss {
            lap_number: lap.lap_number,
            loss_s: if residual > 0.0 { residual } else { 0.0 },
            flagged: residual > threshold_s,
        })
        .collect()
}

/// Traffic summary for one stint.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StintTraffic {
    /// 1-based stint number.
    pub stint_number: u32,
    /// First lap of the stint, 1-based, inclusive.
    pub start_lap: u32,
    /// Last lap of the stint, 1-based, inclusive.
    pub end_lap: u32,
    /// Sum of the flagged lap losses inside the stint, seconds.
    pub lost_s: f64,
    /// Number of flagged laps inside the stint.
    pub flagged_laps: usize,
    /// True when at least one lap inside the stint was flagged.
    pub affected: bool,
}

/// Attribute traffic losses per stint with the default threshold
/// (`lossPerStint`).
pub fn loss_per_stint(stints: &[StintPlan], losses: &[TrafficLoss]) -> Vec<StintTraffic> {
    loss_per_stint_with(stints, losses, TRAFFIC_LAP_LOSS_THRESHOLD_S)
}

/// `loss_per_stint` with an explicit threshold.
pub fn loss_per_stint_with(
    stints: &[StintPlan],
    losses: &[TrafficLoss],
    threshold_s: f64,
) -> Vec<StintTraffic> {
    stints
        .iter()
        .map(|stint| {
            let flagged: Vec<f64> = losses
                .iter()
                .filter(|l| {
                    l.lap_number >= stint.start_lap
                        && l.lap_number <= stint.end_lap
                        && l.loss_s > threshold_s
                })
                .map(|l| l.loss_s)
                .collect();
            StintTraffic {
                stint_number: stint.number,
                start_lap: stint.start_lap,
                end_lap: stint.end_lap,
                lost_s: flagged.iter().sum(),
                flagged_laps: flagged.len(),
                affected: !flagged.is_empty(),
            }
        })
        .collect()
}

/// Average time lost per flagged lap, useful for the strategy traffic
/// allowance; 0.0 when no lap was flagged.
pub fn mean_loss_per_affected_lap(losses: &[TrafficLoss]) -> f64 {
    let flagged: Vec<f64> = losses
        .iter()
        .filter(|l| l.flagged)
        .map(|l| l.loss_s)
        .collect();
    mean(&flagged)
}

// ---------------------------------------------------------------------------
// Tests (check A-6 with the exact Arena fixture numbers)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::Compound;

    /// A-6 tolerance on the derived fixture numbers, absolute.
    const FIXTURE_TOLERANCE: f64 = 1e-9;

    /// One valid lap at `t` seconds.
    fn lap(n: u32, t: f64) -> LapRecord {
        LapRecord {
            lap_number: n,
            lap_time_s: Some(t),
            valid: true,
            ..LapRecord::default()
        }
    }

    /// A-6: the report flags a slower car ahead (0.4368 s projected from the
    /// fixture) and the stint attribution sums 0.9 + 0.9 = 1.8 s in stint 1.
    #[test]
    fn a6_traffic_report_flags_slower_car_and_apportions_per_stint() {
        let cars = vec![
            TrafficCar {
                car_number: 55,
                car_class: CarClass::Lmgt3,
                gap_s: -1.2,
                same_lap: true,
                position: 2,
                relative_pace_s: 2.4,
            },
            TrafficCar {
                car_number: 7,
                car_class: CarClass::Hypercar,
                gap_s: 6.5,
                same_lap: true,
                position: 4,
                relative_pace_s: -0.4,
            },
        ];
        let report = traffic_report(&cars);
        assert!(report.in_traffic);
        assert!(
            (report.projected_loss_s - 0.4368).abs() < FIXTURE_TOLERANCE,
            "projected = {}",
            report.projected_loss_s
        );
        assert!(report.projected_loss_s > 0.0);
        assert_eq!(report.cars.len(), 1); // car 7 is outside the 2.5 s window
        assert_eq!(report.ahead.as_ref().map(|c| c.car_number), Some(55));
        assert!(report.behind.is_none());
        assert!(
            report.advice.contains("plan the pass"),
            "advice = {}",
            report.advice
        );

        let laps: Vec<LapRecord> = (1..=10).map(|i| lap(i, 215.0)).collect();
        let residuals: Vec<f64> = (0..10)
            .map(|i| if i == 3 || i == 4 { 0.9 } else { 0.02 })
            .collect();
        let losses = traffic_losses(&laps, &residuals);
        assert_eq!(losses.len(), 10);
        assert!(losses[3].flagged);
        assert!((losses[3].loss_s - 0.9).abs() < FIXTURE_TOLERANCE);
        assert!(!losses[0].flagged);

        let stints = vec![
            StintPlan {
                number: 1,
                compound: Compound::Medium,
                start_lap: 1,
                end_lap: 6,
            },
            StintPlan {
                number: 2,
                compound: Compound::Medium,
                start_lap: 7,
                end_lap: 10,
            },
        ];
        let per_stint = loss_per_stint(&stints, &losses);
        assert!(
            (per_stint[0].lost_s - 1.8).abs() < FIXTURE_TOLERANCE,
            "stint1 = {}",
            per_stint[0].lost_s
        );
        assert_eq!(per_stint[0].flagged_laps, 2);
        assert!(per_stint[0].affected);
        assert_eq!(per_stint[1].lost_s, 0.0);
        assert_eq!(per_stint[1].flagged_laps, 0);
        assert!(!per_stint[1].affected);

        assert!((mean_loss_per_affected_lap(&losses) - 0.9).abs() < FIXTURE_TOLERANCE);
        assert_eq!(mean_loss_per_affected_lap(&[]), 0.0);
    }

    /// Negative residuals never count as traffic loss, only as unflagged.
    #[test]
    fn negative_residuals_floor_at_zero() {
        let laps = vec![lap(1, 215.0), lap(2, 214.0), lap(3, 216.0), lap(4, 215.0)];
        let losses = traffic_losses_with(&laps, &[-0.5, 0.1, -0.05, 0.3], 0.25);
        assert_eq!(losses[0].loss_s, 0.0);
        assert!(!losses[0].flagged);
        assert!((losses[1].loss_s - 0.1).abs() < FIXTURE_TOLERANCE);
        assert!((losses[3].loss_s - 0.3).abs() < FIXTURE_TOLERANCE);
        assert!(losses[3].flagged);
    }

    /// Lap/residual length mismatch (or unusable laps) attributes nothing.
    #[test]
    fn mismatched_lengths_attribute_nothing() {
        let laps = vec![lap(1, 215.0), lap(2, 19.0), lap(3, 215.0), lap(4, 215.0)];
        // Lap 2 is unusable (19 s < MIN_LAP_TIME): usable = 3 != residuals = 4.
        assert!(traffic_losses(&laps, &[0.1, 0.1, 0.1, 0.1]).is_empty());
        // Matching after the short lap is dropped still works.
        let losses = traffic_losses(&laps, &[0.1, 0.1, 0.1]);
        assert_eq!(losses.len(), 3);
        assert_eq!(losses[0].lap_number, 1);
    }

    /// The nearby list sorts by absolute gap and honours the window.
    #[test]
    fn nearby_cars_sort_by_absolute_gap() {
        let cars = vec![
            TrafficCar {
                car_number: 3,
                car_class: CarClass::Lmp2,
                gap_s: 3.0,
                same_lap: true,
                position: 5,
                relative_pace_s: 0.0,
            },
            TrafficCar {
                car_number: 12,
                car_class: CarClass::Lmgt3,
                gap_s: -1.0,
                same_lap: true,
                position: 4,
                relative_pace_s: 1.0,
            },
            TrafficCar {
                car_number: 88,
                car_class: CarClass::Hypercar,
                gap_s: 0.5,
                same_lap: true,
                position: 2,
                relative_pace_s: 0.5,
            },
        ];
        let nearby = nearby_cars(&cars);
        assert_eq!(nearby.len(), 2);
        assert_eq!(nearby[0].car_number, 88);
        assert_eq!(nearby[1].car_number, 12);
        // An explicit window can pull the distant car back in.
        let wide = nearby_cars_with(&cars, 3.0);
        assert_eq!(wide.len(), 3);
    }

    /// A car ahead matching pace is not traffic: stay in the fuel-save window.
    #[test]
    fn matching_pace_ahead_is_not_traffic() {
        let cars = vec![TrafficCar {
            car_number: 21,
            car_class: CarClass::Hypercar,
            gap_s: -1.0,
            same_lap: true,
            position: 2,
            relative_pace_s: TRAFFIC_SLOWER_DELTA_S, // not slower by > delta
        }];
        let report = traffic_report(&cars);
        assert!(!report.in_traffic);
        assert_eq!(report.projected_loss_s, 0.0);
        assert!(
            report.advice.contains("matching pace"),
            "advice = {}",
            report.advice
        );
    }

    /// An empty window reports a clear track.
    #[test]
    fn clear_track_advice() {
        let report = traffic_report(&[]);
        assert!(!report.in_traffic);
        assert!(report.ahead.is_none());
        assert!(report.behind.is_none());
        assert_eq!(report.advice, "Track clear inside the traffic window");
    }
}
