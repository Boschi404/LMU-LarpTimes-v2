//! Pit Stop Practice Tool — tracks and analyzes pit stop performance.
//!
//! Rust port of the v1 donor `analysis/pit_practice.py` (1:1 behaviour):
//! pit-stop extraction from lap data with loss estimation against the
//! surrounding-lap reference, and a performance summary (median-style
//! average, best/worst stop, improvement potential, trend history) with the
//! v1 coaching tips. All thresholds are named constants from the donor.
//!
//! The donor had no inputs for entry speed or stationary time; the record
//! carries them as optional passthrough fields so the detector can supply
//! them later without an API break (no thresholds are invented here).

use serde::{Deserialize, Serialize};

use crate::domain::sectors::{lap_time, LapRecord};

/// Laps before the pit-in lap used as the reference for the loss estimate.
pub const SURROUNDING_LAP_WINDOW: usize = 3;
/// Pit stops listed in `recent_pit_stops` (v1: last 10).
pub const RECENT_STOPS_SHOWN: usize = 10;
/// Tip threshold: average loss considered high, seconds.
pub const TIP_HIGH_LOSS_S: f64 = 35.0;
/// Tip threshold: average loss above the consistent-target band, seconds.
pub const TIP_INCONSISTENT_LOSS_S: f64 = 30.0;
/// Tip threshold: best loss worth targeting every stop, seconds.
pub const TIP_BEST_TARGET_S: f64 = 28.0;
/// Tip threshold: spread between best and worst worth calling out, seconds.
pub const TIP_IMPROVEMENT_S: f64 = 5.0;
/// Tip threshold: stops needed for meaningful statistics.
pub const MIN_MEANINGFUL_STOPS: usize = 3;
/// Tip threshold: stop count considered a good sample size.
pub const GOOD_SAMPLE_SIZE_STOPS: usize = 5;

/// Where a pit loss figure came from (v1 stored-vs-estimated distinction).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PitLossSource {
    /// Stored on the pit-in lap by the detector (`pit_loss_seconds`).
    Stored,
    /// Estimated from the surrounding-lap reference (v1 formula).
    Estimated,
    /// Neither stored nor estimable (loss recorded as 0).
    Unavailable,
}

/// One pit stop extracted from the lap data (v1 `PitStopRecord`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PitStopRecord {
    /// Session identifier (stringified, v1 parity).
    pub session_id: String,
    /// Lap number of the pit-in lap.
    pub lap_number: u32,
    /// Lap time of the pit-in lap, seconds.
    pub pit_in_time: Option<f64>,
    /// Lap time of the pit-out lap, seconds.
    pub pit_out_time: Option<f64>,
    /// Estimated time lost in the pits, seconds (rounded to 1 decimal).
    pub pit_loss_seconds: f64,
    /// How the loss figure was obtained.
    pub pit_loss_source: PitLossSource,
    /// Track name.
    pub track: String,
    /// Car name.
    pub car: String,
    /// Stint number of the pit-in lap.
    pub stint: u32,
    /// Compound string of the pit-in lap (v1 `compound_front`).
    pub compound: String,
    /// Speed at pit entry, km/h (passthrough; `None` = not sampled).
    pub entry_speed_kmh: Option<f64>,
    /// Stationary time in the box, seconds (passthrough).
    pub stationary_time_s: Option<f64>,
}

/// One row of the recent-stops list (v1 dict shape, rounded values).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PitStopSummary {
    /// Session identifier.
    pub session_id: String,
    /// Pit-in lap number.
    pub lap: u32,
    /// Loss, seconds (1 decimal).
    pub loss: f64,
    /// Track name.
    pub track: String,
    /// Car name.
    pub car: String,
    /// Compound string.
    pub compound: String,
    /// Pit-in lap time, seconds (2 decimals; `None` when absent/zero).
    pub pit_in_time: Option<f64>,
    /// Pit-out lap time, seconds (2 decimals; `None` when absent/zero).
    pub pit_out_time: Option<f64>,
    /// Where the loss figure came from (stored vs estimated vs unavailable).
    pub pit_loss_source: PitLossSource,
}

/// Performance summary with tips (v1 `analyze_pit_performance` payload).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PitPerformance {
    /// Total extracted stops (including zero-loss ones).
    pub total_pit_stops: usize,
    /// Mean positive loss, seconds (`None` without positive losses).
    pub avg_loss: Option<f64>,
    /// Best (lowest) positive loss, seconds.
    pub best_loss: Option<f64>,
    /// Worst (highest) positive loss, seconds.
    pub worst_loss: Option<f64>,
    /// Most recent stops (capped at `RECENT_STOPS_SHOWN`).
    pub recent_pit_stops: Vec<PitStopSummary>,
    /// Worst-minus-best spread when at least two positive losses exist.
    pub improvement_potential: Option<f64>,
    /// Positive losses in chronological order (the trend).
    pub loss_history: Vec<f64>,
    /// Coaching tips (v1 wording and order).
    pub tips: Vec<String>,
}

/// Truthiness of a v1 float field: present and non-zero (Python `if x:`).
fn truthy(value: Option<f64>) -> Option<f64> {
    match value {
        Some(v) if v != 0.0 => Some(v),
        _ => None,
    }
}

/// Rounds to `decimals` places (display rounding; halves go away from zero,
/// the Python donor's banker rounding only differs on exact half values).
fn round_to(value: f64, decimals: i32) -> f64 {
    let factor = 10_f64.powi(decimals);
    (value * factor).round() / factor
}

/// Extract all pit stops from lap data (v1 `extract_pit_stops`): a pit-in
/// lap pairs with the next lap as the pit-out lap. The loss is the stored
/// `pit_loss_seconds` when present, otherwise
/// `pit_in + pit_out - 2 * mean(reference laps)` clamped at zero, where the
/// reference is the up-to-`SURROUNDING_LAP_WINDOW` laps before the stop
/// ("exit loss vs the reference lap").
pub fn extract_pit_stops(laps: &[LapRecord]) -> Vec<PitStopRecord> {
    let mut pit_stops: Vec<PitStopRecord> = Vec::new();
    for (i, lap) in laps.iter().enumerate() {
        if !lap.is_pit_in_lap || i + 1 >= laps.len() {
            continue;
        }
        let pit_in = lap;
        let pit_out = &laps[i + 1];

        // v1: stored loss wins when it is truthy (non-zero).
        let stored = truthy(lap.pit_loss_seconds);
        let (pit_loss, source) = if let Some(loss) = stored {
            (loss, PitLossSource::Stored)
        } else if truthy(lap_time(pit_in)).is_some() && truthy(lap_time(pit_out)).is_some() {
            // Reference laps: the up-to-3 laps before the pit-in lap.
            let window_start = i.saturating_sub(SURROUNDING_LAP_WINDOW);
            let surrounding: Vec<f64> = laps[window_start..i]
                .iter()
                .filter_map(|l| truthy(lap_time(l)))
                .collect();
            if surrounding.is_empty() {
                (0.0, PitLossSource::Unavailable)
            } else {
                let avg_lap = surrounding.iter().sum::<f64>() / surrounding.len() as f64;
                let loss = truthy(lap_time(pit_in)).unwrap_or(0.0)
                    + truthy(lap_time(pit_out)).unwrap_or(0.0)
                    - 2.0 * avg_lap;
                (loss.max(0.0), PitLossSource::Estimated)
            }
        } else {
            (0.0, PitLossSource::Unavailable)
        };

        pit_stops.push(PitStopRecord {
            session_id: lap.session_id.map(|id| id.to_string()).unwrap_or_default(),
            lap_number: lap.lap_number,
            pit_in_time: lap_time(pit_in),
            pit_out_time: lap_time(pit_out),
            pit_loss_seconds: round_to(pit_loss, 1),
            pit_loss_source: source,
            track: lap.track.clone(),
            car: lap.car.clone(),
            stint: lap.stint_number.unwrap_or(0),
            compound: lap.compound.clone().unwrap_or_default(),
            entry_speed_kmh: lap.pit_entry_speed_kmh,
            stationary_time_s: lap.pit_stationary_time_s,
        });
    }
    pit_stops
}

/// Analyze pit stop performance and provide improvement tips
/// (v1 `analyze_pit_performance`). `None` mirrors the v1
/// "No pit stop data available" payload.
pub fn analyze_pit_performance(pit_stops: &[PitStopRecord]) -> Option<PitPerformance> {
    if pit_stops.is_empty() {
        return None;
    }

    let losses: Vec<f64> = pit_stops
        .iter()
        .map(|p| p.pit_loss_seconds)
        .filter(|loss| *loss > 0.0)
        .collect();
    let avg_loss = if losses.is_empty() {
        None
    } else {
        Some(round_to(
            losses.iter().sum::<f64>() / losses.len() as f64,
            1,
        ))
    };
    let best_loss = losses
        .iter()
        .copied()
        .reduce(f64::min)
        .map(|v| round_to(v, 1));
    let worst_loss = losses
        .iter()
        .copied()
        .reduce(f64::max)
        .map(|v| round_to(v, 1));
    let improvement_potential = if losses.len() >= 2 {
        let max = losses.iter().copied().reduce(f64::max).unwrap_or(0.0);
        let min = losses.iter().copied().reduce(f64::min).unwrap_or(0.0);
        Some(round_to(max - min, 1))
    } else {
        None
    };

    let recent_start = pit_stops.len().saturating_sub(RECENT_STOPS_SHOWN);
    let recent_pit_stops: Vec<PitStopSummary> = pit_stops[recent_start..]
        .iter()
        .map(|p| PitStopSummary {
            session_id: p.session_id.clone(),
            lap: p.lap_number,
            loss: round_to(p.pit_loss_seconds, 1),
            track: p.track.clone(),
            car: p.car.clone(),
            compound: p.compound.clone(),
            // v1 rounds the times to 2 decimals when truthy, else None.
            pit_in_time: truthy(p.pit_in_time).map(|t| round_to(t, 2)),
            pit_out_time: truthy(p.pit_out_time).map(|t| round_to(t, 2)),
            pit_loss_source: p.pit_loss_source,
        })
        .collect();

    let loss_history: Vec<f64> = pit_stops
        .iter()
        .map(|p| p.pit_loss_seconds)
        .filter(|loss| *loss > 0.0)
        .map(|loss| round_to(loss, 1))
        .collect();

    // Coaching tips, in v1 order.
    let mut tips: Vec<String> = Vec::new();
    if avg_loss.is_some_and(|avg| avg > TIP_HIGH_LOSS_S) {
        tips.push("Pit loss is high (>35s) — practice speed limit entry and exit".to_string());
    }
    if avg_loss.is_some_and(|avg| avg > TIP_INCONSISTENT_LOSS_S) {
        tips.push("Aim for consistent 28-30s pit stops — practice your routine".to_string());
    }
    if best_loss.is_some_and(|best| best < TIP_BEST_TARGET_S) {
        let best = best_loss.unwrap_or(0.0);
        tips.push(format!("Your best is {best}s — target that every stop"));
    }
    if improvement_potential.is_some_and(|imp| imp > TIP_IMPROVEMENT_S) {
        let imp = improvement_potential.unwrap_or(0.0);
        tips.push(format!(
            "You're losing {imp}s between best and worst — consistency is key"
        ));
    }
    if pit_stops.len() < MIN_MEANINGFUL_STOPS {
        tips.push(
            "More data needed — do at least 3 practice pit stops for meaningful stats".to_string(),
        );
    }
    if pit_stops.len() >= GOOD_SAMPLE_SIZE_STOPS {
        tips.push("Good sample size! Review the pit loss chart to spot patterns".to_string());
    }

    Some(PitPerformance {
        total_pit_stops: pit_stops.len(),
        avg_loss,
        best_loss,
        worst_loss,
        recent_pit_stops,
        improvement_potential,
        loss_history,
        tips,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::sectors::SectorTimes;

    /// Lap builder with sane defaults.
    fn lap(n: u32, t: f64) -> LapRecord {
        LapRecord {
            lap_number: n,
            lap_time_s: Some(t),
            valid: true,
            car: "Porsche 963".to_string(),
            track: "Circuit de la Sarthe".to_string(),
            stint_number: Some(1),
            compound: Some("Medium".to_string()),
            sector_times: SectorTimes::default(),
            ..LapRecord::default()
        }
    }

    #[test]
    fn stored_loss_wins_when_present() {
        let mut laps = vec![
            lap(1, 100.0),
            lap(2, 100.5),
            lap(3, 101.0),
            lap(4, 135.0),
            lap(5, 133.0),
        ];
        laps[3].is_pit_in_lap = true;
        laps[3].pit_loss_seconds = Some(32.5);
        laps[3].session_id = Some(7);
        laps[4].is_pit_out_lap = true;

        let stops = extract_pit_stops(&laps);
        assert_eq!(stops.len(), 1);
        let stop = &stops[0];
        assert_eq!(stop.pit_loss_source, PitLossSource::Stored);
        assert!((stop.pit_loss_seconds - 32.5).abs() < 1e-9);
        assert!((stop.pit_in_time.unwrap_or(0.0) - 135.0).abs() < 1e-9);
        assert!((stop.pit_out_time.unwrap_or(0.0) - 133.0).abs() < 1e-9);
        assert_eq!(stop.session_id, "7");
        assert_eq!(stop.lap_number, 4);
        assert_eq!(stop.stint, 1);
        assert_eq!(stop.compound, "Medium");
        assert_eq!(stop.car, "Porsche 963");
        assert_eq!(stop.track, "Circuit de la Sarthe");
    }

    #[test]
    fn estimated_loss_uses_surrounding_reference_laps() {
        let mut laps = vec![
            lap(1, 100.0),
            lap(2, 100.2),
            lap(3, 100.4),
            lap(4, 135.0),
            lap(5, 133.0),
        ];
        laps[3].is_pit_in_lap = true;
        let stops = extract_pit_stops(&laps);
        assert_eq!(stops[0].pit_loss_source, PitLossSource::Estimated);
        // Reference mean 100.2 -> 135 + 133 - 200.4 = 67.6.
        assert!((stops[0].pit_loss_seconds - 67.6).abs() < 1e-9);
    }

    #[test]
    fn loss_estimate_is_clamped_at_zero() {
        let mut laps = vec![lap(1, 100.0), lap(2, 90.0), lap(3, 90.5)];
        laps[1].is_pit_in_lap = true; // reference lap 100 -> 90 + 90.5 - 200 < 0
        let stops = extract_pit_stops(&laps);
        assert_eq!(stops[0].pit_loss_source, PitLossSource::Estimated);
        assert_eq!(stops[0].pit_loss_seconds, 0.0);
    }

    #[test]
    fn reference_window_covers_at_most_three_laps() {
        let mut laps: Vec<LapRecord> = (1..=6).map(|n| lap(n, 100.0 + n as f64)).collect();
        laps[4].is_pit_in_lap = true;
        // Pit-in at index 4 -> window is laps[1..4] (102, 103, 104), mean 103.
        // Loss = (105 + 106) - 2 * 103 = 5.0.
        let stops = extract_pit_stops(&laps);
        assert_eq!(stops[0].pit_loss_source, PitLossSource::Estimated);
        assert!((stops[0].pit_loss_seconds - 5.0).abs() < 1e-9);
    }

    #[test]
    fn pit_in_without_out_lap_is_ignored_at_the_tail() {
        let mut laps = vec![lap(1, 100.0), lap(2, 100.1)];
        laps[1].is_pit_in_lap = true; // last lap: no pit-out to pair with
        assert!(extract_pit_stops(&laps).is_empty());
    }

    #[test]
    fn missing_times_leave_the_loss_unavailable() {
        let mut laps = vec![lap(1, 100.0), lap(2, 100.0), lap(3, 100.0)];
        laps[1].lap_time_s = None;
        laps[1].is_pit_in_lap = true;
        laps[2].lap_time_s = None;
        let stops = extract_pit_stops(&laps);
        assert_eq!(stops[0].pit_loss_source, PitLossSource::Unavailable);
        assert_eq!(stops[0].pit_loss_seconds, 0.0);
        assert_eq!(stops[0].pit_in_time, None);
        assert_eq!(stops[0].pit_out_time, None);
    }

    #[test]
    fn passthrough_fields_are_carried() {
        let mut laps = vec![lap(1, 100.0), lap(2, 133.0)];
        laps[0].is_pit_in_lap = true;
        laps[0].pit_loss_seconds = Some(30.0);
        laps[0].pit_entry_speed_kmh = Some(78.4);
        laps[0].pit_stationary_time_s = Some(21.2);
        let stops = extract_pit_stops(&laps);
        assert!((stops[0].entry_speed_kmh.unwrap_or(0.0) - 78.4).abs() < 1e-9);
        assert!((stops[0].stationary_time_s.unwrap_or(0.0) - 21.2).abs() < 1e-9);
    }

    #[test]
    fn summarize_three_stops_with_tips() {
        let stops: Vec<PitStopRecord> = [34.0, 30.2, 41.8]
            .iter()
            .enumerate()
            .map(|(i, &loss)| PitStopRecord {
                session_id: "s".to_string(),
                lap_number: (i + 1) as u32 * 10,
                pit_in_time: Some(135.0),
                pit_out_time: Some(133.0),
                pit_loss_seconds: loss,
                pit_loss_source: PitLossSource::Stored,
                track: "track".to_string(),
                car: "car".to_string(),
                stint: 1,
                compound: "Medium".to_string(),
                entry_speed_kmh: None,
                stationary_time_s: None,
            })
            .collect();
        let perf = analyze_pit_performance(&stops).expect("stops exist");
        assert_eq!(perf.total_pit_stops, 3);
        assert!((perf.avg_loss.unwrap_or(0.0) - 35.3).abs() < 1e-9);
        assert!((perf.best_loss.unwrap_or(0.0) - 30.2).abs() < 1e-9);
        assert!((perf.worst_loss.unwrap_or(0.0) - 41.8).abs() < 1e-9);
        assert!((perf.improvement_potential.unwrap_or(0.0) - 11.6).abs() < 1e-9);
        assert_eq!(perf.loss_history, vec![34.0, 30.2, 41.8]);
        let tips = perf.tips.join("\n");
        assert!(tips.contains("Pit loss is high (>35s)"));
        assert!(tips.contains("Aim for consistent 28-30s pit stops"));
        assert!(!tips.contains("target that every stop")); // best 30.2 >= 28
        assert!(tips.contains("You're losing 11.6s between best and worst"));
        assert!(!tips.contains("More data needed"));
        assert!(!tips.contains("Good sample size"));
    }

    #[test]
    fn best_target_and_sample_size_tips() {
        let mk = |loss: f64| PitStopRecord {
            session_id: "s".to_string(),
            lap_number: 1,
            pit_in_time: Some(135.0),
            pit_out_time: Some(133.0),
            pit_loss_seconds: loss,
            pit_loss_source: PitLossSource::Stored,
            track: String::new(),
            car: String::new(),
            stint: 1,
            compound: String::new(),
            entry_speed_kmh: None,
            stationary_time_s: None,
        };
        // Five stops: best below 28 triggers the target tip, >= 5 the sample tip.
        let stops: Vec<PitStopRecord> = [27.5, 30.0, 28.5, 29.0, 31.0]
            .iter()
            .map(|&l| mk(l))
            .collect();
        let perf = analyze_pit_performance(&stops).expect("stops exist");
        let tips = perf.tips.join("\n");
        assert!(tips.contains("Your best is 27.5s — target that every stop"));
        assert!(tips.contains("Good sample size!"));
        assert!(!tips.contains("Pit loss is high")); // avg 29.2

        // Two stops: improvement band < 5 s produces no consistency tip.
        let close: Vec<PitStopRecord> = [29.0, 30.0].iter().map(|&l| mk(l)).collect();
        let perf2 = analyze_pit_performance(&close).expect("stops exist");
        assert!((perf2.improvement_potential.unwrap_or(0.0) - 1.0).abs() < 1e-9);
        assert!(!perf2.tips.iter().any(|t| t.contains("consistency is key")));

        // One stop: no improvement potential at all.
        let single = vec![mk(29.0)];
        let perf3 = analyze_pit_performance(&single).expect("stops exist");
        assert_eq!(perf3.improvement_potential, None);
    }

    #[test]
    fn recent_stops_are_capped_at_ten() {
        let mk = |i: usize| PitStopRecord {
            session_id: format!("s{i}"),
            lap_number: i as u32,
            pit_in_time: Some(135.0 + i as f64 * 0.001),
            pit_out_time: None,
            pit_loss_seconds: 30.0,
            pit_loss_source: PitLossSource::Stored,
            track: String::new(),
            car: String::new(),
            stint: 1,
            compound: String::new(),
            entry_speed_kmh: None,
            stationary_time_s: None,
        };
        let stops: Vec<PitStopRecord> = (0..12).map(mk).collect();
        let perf = analyze_pit_performance(&stops).expect("stops exist");
        assert_eq!(perf.recent_pit_stops.len(), 10);
        assert_eq!(perf.loss_history.len(), 12);
        // The window is the TAIL: first recent row is the 3rd stop overall.
        assert_eq!(perf.recent_pit_stops[0].session_id, "s2");
        assert_eq!(perf.recent_pit_stops[9].session_id, "s11");
    }

    #[test]
    fn zero_loss_stops_count_but_produce_no_stats() {
        let mk = || PitStopRecord {
            session_id: "s".to_string(),
            lap_number: 1,
            pit_in_time: None,
            pit_out_time: None,
            pit_loss_seconds: 0.0,
            pit_loss_source: PitLossSource::Unavailable,
            track: String::new(),
            car: String::new(),
            stint: 1,
            compound: String::new(),
            entry_speed_kmh: None,
            stationary_time_s: None,
        };
        let stops = vec![mk(), mk()];
        let perf = analyze_pit_performance(&stops).expect("stops exist");
        assert_eq!(perf.total_pit_stops, 2);
        assert_eq!(perf.avg_loss, None);
        assert_eq!(perf.best_loss, None);
        assert_eq!(perf.loss_history, Vec::<f64>::new());
        // Only the "more data" tip fires.
        assert_eq!(perf.tips.len(), 1);
        assert!(perf.tips[0].contains("More data needed"));
    }

    #[test]
    fn no_stops_return_none() {
        assert!(analyze_pit_performance(&[]).is_none());
    }

    #[test]
    fn performance_payload_serializes_to_json() {
        let mut laps = vec![lap(1, 100.0), lap(2, 133.0)];
        laps[0].is_pit_in_lap = true;
        laps[0].pit_loss_seconds = Some(31.25);
        let stops = extract_pit_stops(&laps);
        let perf = analyze_pit_performance(&stops).expect("stops exist");
        let json = serde_json::to_string(&perf).expect("serialize");
        assert!(json.contains("\"pit_loss_source\":\"Stored\""));
        let back: PitPerformance = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, perf);
    }
}
