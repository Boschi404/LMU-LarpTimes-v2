//! Race Director — reconstructs a full race session timeline from lap data.
//!
//! Rust port of the v1 donor `analysis/race_director.py` (1:1 behaviour,
//! v1 quirks preserved and commented). Events are appended in lap scan order,
//! which makes the timeline deterministic; `race_summary_to_json` mirrors the
//! v1 JSON payload for API parity.

use serde::{Deserialize, Serialize};

use crate::domain::sectors::{lap_time, LapRecord};

/// Kind of a race-director timeline event (v1 `event_type` tokens).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventType {
    /// Lap on which the car entered the pits.
    PitIn,
    /// Lap on which the car left the pits.
    PitOut,
    /// Weather state changed (declared in v1; the timeline stores weather
    /// separately, so the builder never emits it).
    WeatherChange,
    /// Flagged anomalous lap.
    Anomaly,
    /// A stint began.
    StintStart,
    /// A stint ended.
    StintEnd,
}

impl EventType {
    /// v1 token of the event type.
    pub fn as_str(self) -> &'static str {
        match self {
            EventType::PitIn => "pit_in",
            EventType::PitOut => "pit_out",
            EventType::WeatherChange => "weather_change",
            EventType::Anomaly => "anomaly",
            EventType::StintStart => "stint_start",
            EventType::StintEnd => "stint_end",
        }
    }
}

/// Severity of a timeline event (v1 tokens).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventSeverity {
    /// Informational.
    Info,
    /// Worth investigating.
    Warning,
    /// Action required.
    Critical,
}

impl EventSeverity {
    /// v1 token of the severity.
    pub fn as_str(self) -> &'static str {
        match self {
            EventSeverity::Info => "info",
            EventSeverity::Warning => "warning",
            EventSeverity::Critical => "critical",
        }
    }
}

/// One timeline event (v1 `RaceEvent`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RaceEvent {
    /// Lap the event happened on.
    pub lap_number: u32,
    /// Event kind.
    pub event_type: EventType,
    /// Human-readable description (v1 wording).
    pub description: String,
    /// Severity.
    pub severity: EventSeverity,
    /// Lap time of the lap, when present.
    pub lap_time: Option<f64>,
}

/// Aggregate of one stint (v1 `StintInfo`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StintInfo {
    /// Stint number as reported in the lap data.
    pub stint_number: u32,
    /// First lap of the stint.
    pub start_lap: u32,
    /// Last lap of the stint (v1 closes the final stint at the total lap
    /// count — quirk preserved).
    pub end_lap: u32,
    /// Compound string of the stint's opening lap.
    pub compound: String,
    /// Laps completed in the stint.
    pub laps_in_stint: u32,
    /// Mean lap time over the stint's valid laps, when any.
    pub avg_lap_time: Option<f64>,
    /// Best valid lap time of the stint, when any.
    pub best_lap_time: Option<f64>,
    /// Total fuel used in the stint, litres (0.0 without data, v1 parity).
    pub fuel_used: f64,
}

/// One entry of the deduplicated weather timeline (v1 dict shape).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeatherTimelineEntry {
    /// Lap the weather state first appeared on.
    pub lap_number: u32,
    /// Weather state token.
    pub weather: String,
    /// Track temperature, Celsius, when present.
    pub track_temp: Option<f64>,
    /// Rain intensity 0.0-1.0 (0.0 default, v1 parity).
    pub rain_intensity: f64,
}

/// Complete race summary (v1 `RaceSummary`; the never-populated `positions`
/// field of the donor is dropped as dead weight).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RaceSummary {
    /// Session identifier as given by the caller.
    pub session_id: String,
    /// Car name from the first lap.
    pub car: String,
    /// Track name from the first lap.
    pub track: String,
    /// Total lap count in the dataset.
    pub total_laps: u32,
    /// Sum of valid lap times, when any valid lap exists.
    pub total_time: Option<f64>,
    /// Best valid lap time, when any valid lap exists.
    pub best_lap_time: Option<f64>,
    /// Mean valid lap time, when computable.
    pub avg_lap_time: Option<f64>,
    /// Stints in first-appearance order.
    pub stints: Vec<StintInfo>,
    /// Timeline events in lap scan order (deterministic).
    pub events: Vec<RaceEvent>,
    /// Deduplicated weather changes in lap order.
    pub weather_timeline: Vec<WeatherTimelineEntry>,
}

/// Truthiness of a v1 float field: present and non-zero (Python `if x:`).
fn truthy(value: Option<f64>) -> Option<f64> {
    match value {
        Some(v) if v != 0.0 => Some(v),
        _ => None,
    }
}

/// Build a complete race timeline from lap data; `None` for an empty lap
/// list (v1 `build_race_timeline`).
pub fn build_race_timeline(laps: &[LapRecord], session_id: &str) -> Option<RaceSummary> {
    let first = laps.first()?;
    let car = first.car.clone();
    let track = first.track.clone();
    let total_laps = laps.len() as u32;

    // Valid laps carry a truthy lap time and the validity flag.
    let valid_laps: Vec<&LapRecord> = laps
        .iter()
        .filter(|l| truthy(lap_time(l)).is_some() && l.valid)
        .collect();
    let total_time = if valid_laps.is_empty() {
        None
    } else {
        Some(valid_laps.iter().filter_map(|l| lap_time(l)).sum::<f64>())
    };
    let best_lap_time = if valid_laps.is_empty() {
        None
    } else {
        valid_laps
            .iter()
            .filter_map(|l| lap_time(l))
            .min_by(f64::total_cmp)
    };
    // v1 condition: `valid_laps and total_time` — a zero sum yields no average.
    let avg_lap_time = match total_time {
        Some(t) if !valid_laps.is_empty() && t != 0.0 => Some(t / valid_laps.len() as f64),
        _ => None,
    };

    let mut stints: Vec<StintInfo> = Vec::new();
    let mut events: Vec<RaceEvent> = Vec::new();
    let mut current: Option<OpenStint> = None;

    for (i, lap) in laps.iter().enumerate() {
        // v1 `lap.get("lap_number", i + 1)`: 0 means "absent" in the record.
        let lap_num = if lap.lap_number != 0 {
            lap.lap_number
        } else {
            (i + 1) as u32
        };
        let compound = lap
            .compound
            .clone()
            .unwrap_or_else(|| "Unknown".to_string());
        // v1 `stint = lap.get("stint_number", 1)` then None -> 1.
        let stint = lap.stint_number.unwrap_or(1);

        // Stint tracking: a changed stint number closes the previous stint.
        let changed = match &current {
            None => true,
            Some(open) => open.stint_number != stint,
        };
        if changed {
            if let Some(open) = current.take() {
                let close_lap = lap_num - 1;
                stints.push(StintInfo {
                    stint_number: open.stint_number,
                    start_lap: open.start_lap,
                    end_lap: close_lap,
                    compound: open.compound.clone(),
                    laps_in_stint: open.laps_in_stint,
                    avg_lap_time: None,
                    best_lap_time: open.best_lap_time,
                    fuel_used: open.fuel_used,
                });
                events.push(RaceEvent {
                    lap_number: close_lap,
                    event_type: EventType::StintEnd,
                    description: format!("End of stint {} ({})", open.stint_number, open.compound),
                    severity: EventSeverity::Info,
                    lap_time: None,
                });
            }
            current = Some(OpenStint {
                stint_number: stint,
                start_lap: lap_num,
                compound: compound.clone(),
                laps_in_stint: 0,
                best_lap_time: None,
                fuel_used: 0.0,
            });
            events.push(RaceEvent {
                lap_number: lap_num,
                event_type: EventType::StintStart,
                description: format!("Stint {stint} begins — {compound} tyres"),
                severity: EventSeverity::Info,
                lap_time: None,
            });
        }

        if let Some(open) = current.as_mut() {
            open.laps_in_stint += 1;
            if let Some(lt) = truthy(lap_time(lap)) {
                match open.best_lap_time {
                    Some(b) if lt >= b => {}
                    _ => open.best_lap_time = Some(lt),
                }
            }
            if let Some(fuel) = truthy(lap.fuel_used_l) {
                open.fuel_used += fuel;
            }
        }

        // Pit events.
        if lap.is_pit_in_lap {
            events.push(RaceEvent {
                lap_number: lap_num,
                event_type: EventType::PitIn,
                description: format!("Pit IN — {compound} stint {stint}"),
                severity: EventSeverity::Info,
                lap_time: lap_time(lap),
            });
        }
        if lap.is_pit_out_lap {
            events.push(RaceEvent {
                lap_number: lap_num,
                event_type: EventType::PitOut,
                description: format!("Pit OUT — fresh {compound} tyres"),
                severity: EventSeverity::Info,
                lap_time: None,
            });
        }

        // Anomaly events.
        if lap.anomaly_flag {
            events.push(RaceEvent {
                lap_number: lap_num,
                event_type: EventType::Anomaly,
                description: lap
                    .anomaly_reason
                    .clone()
                    .unwrap_or_else(|| "Anomalous lap detected".to_string()),
                severity: EventSeverity::Warning,
                lap_time: lap_time(lap),
            });
        }
    }

    // Close the final stint (v1: end_lap = total_laps, a preserved quirk).
    if let Some(open) = current.take() {
        stints.push(StintInfo {
            stint_number: open.stint_number,
            start_lap: open.start_lap,
            end_lap: total_laps,
            compound: open.compound,
            laps_in_stint: open.laps_in_stint,
            avg_lap_time: None,
            best_lap_time: open.best_lap_time,
            fuel_used: open.fuel_used,
        });
    }

    // Recompute stint averages from the valid laps (v1 second pass; it also
    // recomputed what the close-time pass already had — the values agree).
    for stint in &mut stints {
        let stint_laps: Vec<f64> = valid_laps
            .iter()
            .filter(|l| l.stint_number == Some(stint.stint_number))
            .filter_map(|l| lap_time(l))
            .collect();
        if !stint_laps.is_empty() {
            stint.avg_lap_time = Some(stint_laps.iter().sum::<f64>() / stint_laps.len() as f64);
        }
    }

    // Deduplicated weather timeline (first lap of each new state).
    let mut weather_timeline: Vec<WeatherTimelineEntry> = Vec::new();
    let mut last_weather: Option<&str> = None;
    for lap in laps {
        if let Some(w) = lap.weather_state.as_deref() {
            if last_weather != Some(w) {
                weather_timeline.push(WeatherTimelineEntry {
                    lap_number: lap.lap_number,
                    weather: w.to_string(),
                    track_temp: lap.track_temp,
                    rain_intensity: lap.rain_intensity.unwrap_or(0.0),
                });
                last_weather = Some(w);
            }
        }
    }

    Some(RaceSummary {
        session_id: session_id.to_string(),
        car,
        track,
        total_laps,
        total_time,
        best_lap_time,
        avg_lap_time,
        stints,
        events,
        weather_timeline,
    })
}

/// Accumulator for the stint currently being scanned. (v1 also tracked
/// `end_lap` on its dict, but every close path overwrote it — lap-1 or the
/// total lap count — so the field never influenced output and is dropped.)
struct OpenStint {
    stint_number: u32,
    start_lap: u32,
    compound: String,
    laps_in_stint: u32,
    best_lap_time: Option<f64>,
    fuel_used: f64,
}

/// JSON payload of the summary (v1 `race_summary_to_dict` parity); the
/// summary itself is `Serialize`, so this is a convenience wrapper.
pub fn race_summary_to_json(summary: &RaceSummary) -> String {
    serde_json::to_string(summary).unwrap_or_else(|_| "{}".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::sectors::SectorTimes;

    /// Lap builder with the fields the timeline exercises.
    fn lap(n: u32, t: f64, stint: u32, compound: &str) -> LapRecord {
        LapRecord {
            lap_number: n,
            lap_time_s: Some(t),
            valid: true,
            stint_number: Some(stint),
            compound: Some(compound.to_string()),
            sector_times: SectorTimes::default(),
            ..LapRecord::default()
        }
    }

    /// Synthetic 4-lap race: two stints (Medium 1-2, Hard 3-4), pit in on
    /// lap 2, pit out on lap 3, an anomaly on lap 4, weather flips to WET.
    fn fixture() -> Vec<LapRecord> {
        let mut laps = vec![
            lap(1, 100.0, 1, "Medium"),
            lap(2, 135.0, 1, "Medium"),
            lap(3, 130.0, 2, "Hard"),
            lap(4, 102.0, 2, "Hard"),
        ];
        laps[1].is_pit_in_lap = true;
        laps[2].is_pit_out_lap = true;
        laps[3].anomaly_flag = true;
        laps[3].anomaly_reason = Some("Slow lap detected".to_string());
        laps[2].weather_state = Some("WET".to_string());
        laps[3].weather_state = Some("WET".to_string());
        laps[0].weather_state = Some("DRY".to_string());
        laps[1].weather_state = Some("DRY".to_string());
        laps[0].fuel_used_l = Some(3.6);
        laps[1].fuel_used_l = Some(3.7);
        laps[2].fuel_used_l = Some(3.5);
        laps[3].fuel_used_l = Some(3.4);
        laps
    }

    #[test]
    fn timeline_orders_events_deterministically() {
        let summary = build_race_timeline(&fixture(), "s-1").expect("non-empty");
        let seq: Vec<(u32, EventType)> = summary
            .events
            .iter()
            .map(|e| (e.lap_number, e.event_type))
            .collect();
        // Lap-scan order: stint open, pit in, stint close/open pair on the
        // change lap, pit out, then the anomaly.
        assert_eq!(
            seq,
            vec![
                (1, EventType::StintStart),
                (2, EventType::PitIn),
                (2, EventType::StintEnd),
                (3, EventType::StintStart),
                (3, EventType::PitOut),
                (4, EventType::Anomaly),
            ]
        );
        let descriptions: Vec<&str> = summary
            .events
            .iter()
            .map(|e| e.description.as_str())
            .collect();
        assert_eq!(descriptions[0], "Stint 1 begins — Medium tyres");
        assert_eq!(descriptions[1], "Pit IN — Medium stint 1");
        assert_eq!(descriptions[2], "End of stint 1 (Medium)");
        assert_eq!(descriptions[3], "Stint 2 begins — Hard tyres");
        assert_eq!(descriptions[4], "Pit OUT — fresh Hard tyres");
        assert_eq!(descriptions[5], "Slow lap detected");
        assert_eq!(summary.events[5].severity, EventSeverity::Warning);
        assert!((summary.events[1].lap_time.unwrap_or(0.0) - 135.0).abs() < 1e-9);
        assert_eq!(summary.events[4].lap_time, None); // pit out carries no time
    }

    #[test]
    fn summary_aggregates_totals_and_stints() {
        let summary = build_race_timeline(&fixture(), "s-1").expect("non-empty");
        assert_eq!(summary.session_id, "s-1");
        assert_eq!(summary.total_laps, 4);
        assert!((summary.total_time.unwrap_or(0.0) - 467.0).abs() < 1e-9);
        assert!((summary.best_lap_time.unwrap_or(0.0) - 100.0).abs() < 1e-9);
        assert!((summary.avg_lap_time.unwrap_or(0.0) - 116.75).abs() < 1e-9);

        assert_eq!(summary.stints.len(), 2);
        let s1 = &summary.stints[0];
        assert_eq!(s1.stint_number, 1);
        assert_eq!(s1.start_lap, 1);
        assert_eq!(s1.end_lap, 2);
        assert_eq!(s1.compound, "Medium");
        assert_eq!(s1.laps_in_stint, 2);
        assert!((s1.best_lap_time.unwrap_or(0.0) - 100.0).abs() < 1e-9);
        assert!((s1.avg_lap_time.unwrap_or(0.0) - 117.5).abs() < 1e-9);
        assert!((s1.fuel_used - 7.3).abs() < 1e-9);
        let s2 = &summary.stints[1];
        assert_eq!(s2.start_lap, 3);
        // v1 quirk preserved: the final stint closes at the total lap count.
        assert_eq!(s2.end_lap, 4);
        assert!((s2.avg_lap_time.unwrap_or(0.0) - 116.0).abs() < 1e-9);
        assert!((s2.fuel_used - 6.9).abs() < 1e-9);
    }

    #[test]
    fn weather_timeline_is_deduplicated() {
        let summary = build_race_timeline(&fixture(), "s-1").expect("non-empty");
        assert_eq!(summary.weather_timeline.len(), 2);
        assert_eq!(summary.weather_timeline[0].weather, "DRY");
        assert_eq!(summary.weather_timeline[0].lap_number, 1);
        assert_eq!(summary.weather_timeline[1].weather, "WET");
        assert_eq!(summary.weather_timeline[1].lap_number, 3);
        assert!((summary.weather_timeline[1].rain_intensity - 0.0).abs() < 1e-12);
    }

    #[test]
    fn empty_laps_return_no_summary() {
        assert!(build_race_timeline(&[], "s-1").is_none());
    }

    #[test]
    fn invalid_laps_are_excluded_from_time_aggregates() {
        let mut laps = vec![lap(1, 100.0, 1, "Medium"), lap(2, 105.0, 1, "Medium")];
        let mut invalid = lap(3, 999.0, 1, "Medium");
        invalid.valid = false;
        laps.push(invalid);
        let summary = build_race_timeline(&laps, "s-2").expect("non-empty");
        assert!((summary.total_time.unwrap_or(0.0) - 205.0).abs() < 1e-9);
        let stint = &summary.stints[0];
        assert!((stint.avg_lap_time.unwrap_or(0.0) - 102.5).abs() < 1e-9);
    }

    #[test]
    fn summary_serializes_to_json() {
        let summary = build_race_timeline(&fixture(), "s-1").expect("non-empty");
        let json = race_summary_to_json(&summary);
        assert!(json.contains("\"pit_in\""));
        assert!(json.contains("\"stint_start\""));
        let back: RaceSummary = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, summary);
    }

    #[test]
    fn missing_stint_numbers_default_to_one() {
        let mut laps = vec![lap(1, 100.0, 1, "Medium")];
        let mut odd = lap(2, 101.0, 1, "Medium");
        odd.stint_number = None; // v1 `stint if stint is not None else 1`
        laps.push(odd);
        let summary = build_race_timeline(&laps, "s-3").expect("non-empty");
        assert_eq!(summary.stints.len(), 1); // no spurious stint change
    }
}
