// src/detector.rs
//! Lap-boundary detection from a frame stream: laps, stints and pit stops
//! (D-12 validity, v1 `detector.py` semantics, 1:1 port).
//!
//! The detector consumes D-10 [`TelemetryFrame`]s one by one via
//! [`LapBoundaryDetector::process_frame`] and returns pure output events
//! ([`DetectorEvent`]). No database here: store integration lands in the
//! next wave and reads these structs. Callback-free by contract -- the
//! returned `Vec` replaces v1's `on_*` callbacks.
//!
//! Ported semantics (v1 parity):
//! - Session creation on the first frame, on track/car/session-type
//!   change, and on lap-number regression (session reset).
//! - A lap completes when the lap number advances; duplicate advances
//!   are ignored (double-save guard).
//! - Lap time = `last_lap_time` when it is at least [`MIN_LAP_TIME`],
//!   else the computed time from the `lap_start_et` delta; laps shorter
//!   than [`MIN_LAP_TIME`] are discarded entirely (counted, not emitted).
//! - Pit-in laps are boundary laps whose frame reports the pit lane
//!   (`in_pit` or entering/stopped state); the pit stop itself is
//!   emitted on the pit-out lap. Loss = pit-in lap time + pit-out lap
//!   time - 2 x reference lap, floored at [`DEFAULT_PIT_LOSS`] (D-12).
//!   The reference lap is the median of this session's clean lap times
//!   (v1 queried the DB; the pure port keeps the running median locally).
//! - Stints close on compound change, wear-reset jump, or pit lane
//!   presence at the boundary; tyre age otherwise increments.

use serde::{Deserialize, Serialize};

use crate::domain::types::{
    median, Compound, PitState, SessionType, TelemetryFrame, Wheels, DEFAULT_PIT_LOSS,
    MIN_LAP_TIME, WHEEL_COUNT,
};

/// Wear jump (tread-fraction gain per corner over one lap) that marks a
/// tyre change. v1 threshold: +10 wear percent = +0.10 fraction (R-03).
pub const WEAR_RESET_JUMP_FRACTION: f64 = 0.10;

// ---------------------------------------------------------------------------
// Pure output types (store integration reads these next wave)
// ---------------------------------------------------------------------------

/// Session identity captured when the detector opens a session.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    /// Track display name.
    pub track_name: String,
    /// Car display name.
    pub car_name: String,
    /// Session kind.
    pub session_type: SessionType,
}

/// One completed, persisted-quality lap (D-11 row material).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DetectedLap {
    /// Completed lap number as reported by the sim.
    pub lap_number: i32,
    /// Validated lap time in seconds (>= `MIN_LAP_TIME`).
    pub lap_time_s: f64,
    /// Fuel at the start of the lap (litres).
    pub fuel_start_l: f64,
    /// Fuel at the lap boundary frame (litres).
    pub fuel_end_l: f64,
    /// Fuel burned over the lap, floored at 0 (litres).
    pub fuel_used_l: f64,
    /// Tyre age in laps at the start of the lap.
    pub tyre_age_laps: u32,
    /// Compound used during the lap.
    pub compound: Compound,
    /// Tread fraction per corner at the start of the lap (FL FR RL RR).
    pub wear_start: Wheels,
    /// Tread fraction per corner at the end of the lap (FL FR RL RR).
    pub wear_end: Wheels,
    /// False for pit-in/pit-out laps (not clean pace laps); laps shorter
    /// than `MIN_LAP_TIME` never reach this struct at all (D-12).
    pub valid: bool,
    /// True when the pit lane was active at this lap's boundary (pit entry).
    pub is_pit_in: bool,
    /// True when the lap started in the pit lane (pit exit).
    pub is_pit_out: bool,
}

/// One detected pit stop (D-12 loss floor applied).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DetectedPitStop {
    /// Lap during which the car entered the pit lane.
    pub in_lap_number: i32,
    /// Lap during which the car exited the pit lane.
    pub out_lap_number: i32,
    /// Total loss in seconds: `max(DEFAULT_PIT_LOSS, calculated)`.
    pub loss_s: f64,
    /// Reference (median clean) lap time used for the calculation.
    pub ref_lap_time_s: f64,
}

/// A closed stint: consecutive laps on one tyre set (D-11 row material).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct DetectedStint {
    /// 1-based stint number within the session.
    pub number: u32,
    /// Compound used across the stint.
    pub compound: Compound,
    /// First lap of the stint (sim lap number, inclusive).
    pub start_lap: i32,
    /// Last lap of the stint (sim lap number, inclusive).
    pub end_lap: i32,
}

/// Pure detector output for one processed frame (usually empty).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum DetectorEvent {
    /// A session was opened (first frame, identity change or lap reset).
    SessionStarted(SessionInfo),
    /// A lap boundary crossed and the lap was accepted (D-12 valid).
    Lap(DetectedLap),
    /// A pit stop completed on the given pit-out lap.
    PitStop(DetectedPitStop),
    /// A stint closed (tyre change or pit lane activity).
    StintClosed(DetectedStint),
}

// ---------------------------------------------------------------------------
// Detector
// ---------------------------------------------------------------------------

/// Lap-boundary detector over a [`TelemetryFrame`] stream (v1
/// `LapBoundaryDetector`, database-free port).
#[derive(Clone, Debug)]
pub struct LapBoundaryDetector {
    fallback_pit_loss_s: f64,
    has_session: bool,
    track_name: String,
    car_name: String,
    session_type: SessionType,
    current_lap_number: i32,
    last_saved_lap: i32,
    stint_number: u32,
    stint_compound: Compound,
    stint_start_lap: i32,
    tyre_age_laps: u32,
    lap_start_fuel_l: f64,
    lap_start_wear: Wheels,
    lap_start_compound: Compound,
    lap_start_in_pits: bool,
    lap_start_et_ms: u64,
    pit_in_lap_number: Option<i32>,
    pit_in_lap_time_s: Option<f64>,
    in_pit_stop_sequence: bool,
    clean_lap_times_s: Vec<f64>,
    prev_lap_end_wear: Wheels,
    has_prev_lap_end_wear: bool,
    discarded_laps: u32,
}

impl Default for LapBoundaryDetector {
    fn default() -> Self {
        LapBoundaryDetector {
            fallback_pit_loss_s: DEFAULT_PIT_LOSS,
            has_session: false,
            track_name: String::new(),
            car_name: String::new(),
            session_type: SessionType::default(),
            current_lap_number: -1,
            last_saved_lap: -1,
            stint_number: 1,
            stint_compound: Compound::default(),
            stint_start_lap: 0,
            tyre_age_laps: 1,
            lap_start_fuel_l: 0.0,
            lap_start_wear: [0.0; WHEEL_COUNT],
            lap_start_compound: Compound::default(),
            lap_start_in_pits: false,
            lap_start_et_ms: 0,
            pit_in_lap_number: None,
            pit_in_lap_time_s: None,
            in_pit_stop_sequence: false,
            clean_lap_times_s: Vec::new(),
            prev_lap_end_wear: [0.0; WHEEL_COUNT],
            has_prev_lap_end_wear: false,
            discarded_laps: 0,
        }
    }
}

impl LapBoundaryDetector {
    /// Creates a detector with the D-12 default pit-loss floor.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a detector with a custom pit-loss floor (seconds).
    pub fn with_fallback_pit_loss(fallback_pit_loss_s: f64) -> Self {
        LapBoundaryDetector {
            fallback_pit_loss_s,
            ..Self::default()
        }
    }

    /// Laps discarded so far for being shorter than `MIN_LAP_TIME` (D-12).
    pub fn discarded_laps(&self) -> u32 {
        self.discarded_laps
    }

    /// The stint currently open, if a session is active. `end_lap` tracks
    /// the lap in progress; the store wave closes it at session end.
    pub fn open_stint(&self) -> Option<DetectedStint> {
        if !self.has_session {
            return None;
        }
        Some(DetectedStint {
            number: self.stint_number,
            compound: self.stint_compound,
            start_lap: self.stint_start_lap,
            end_lap: self.current_lap_number,
        })
    }

    /// Ingests one frame; returns the events it produced (empty for the
    /// common mid-lap frame). Mirrors v1 `process_frame` rule by rule.
    pub fn process_frame(&mut self, frame: &TelemetryFrame) -> Vec<DetectorEvent> {
        // v1 rule 1: session reset when the lap number goes backwards.
        if self.has_session && frame.lap_number < self.current_lap_number {
            return vec![self.start_session(frame)];
        }
        // v1 rule 2: first frame or session identity change.
        let identity_changed = self.has_session
            && (frame.track_name != self.track_name
                || frame.session_type != self.session_type
                || frame.car_name != self.car_name);
        if !self.has_session || identity_changed {
            return vec![self.start_session(frame)];
        }
        if frame.lap_number > self.current_lap_number {
            return self.complete_lap(frame);
        }
        Vec::new()
    }

    /// Opens a session and the first stint (v1 `_create_session` +
    /// `_reset_stint_state`). Cross-session wear history is dropped so a
    /// fresh session cannot misfire the wear-jump rule.
    fn start_session(&mut self, frame: &TelemetryFrame) -> DetectorEvent {
        self.has_session = true;
        self.track_name = frame.track_name.clone();
        self.car_name = frame.car_name.clone();
        self.session_type = frame.session_type;
        self.current_lap_number = frame.lap_number;
        self.last_saved_lap = -1;
        self.stint_number = 1;
        self.tyre_age_laps = 1;
        self.stint_compound = frame.compound;
        self.stint_start_lap = frame.lap_number;
        self.in_pit_stop_sequence = false;
        self.pit_in_lap_number = None;
        self.pit_in_lap_time_s = None;
        self.clean_lap_times_s.clear();
        self.has_prev_lap_end_wear = false;
        self.prev_lap_end_wear = [0.0; WHEEL_COUNT];
        self.take_lap_snapshots(frame);
        DetectorEvent::SessionStarted(SessionInfo {
            track_name: self.track_name.clone(),
            car_name: self.car_name.clone(),
            session_type: self.session_type,
        })
    }

    /// Completes the lap in progress at a lap-number advance (v1 rules
    /// 4/11 + pit/stint bookkeeping).
    fn complete_lap(&mut self, frame: &TelemetryFrame) -> Vec<DetectorEvent> {
        let mut events = Vec::new();
        let completed = self.current_lap_number;

        // v1 rule 4: avoid double-save on duplicate advances.
        if completed == self.last_saved_lap {
            self.current_lap_number = frame.lap_number;
            return events;
        }

        // v1 rule 11 (D-12): use the reported lap time when clean, else
        // the computed time from the lap-start epoch delta.
        let computed_lap_time_s =
            frame.lap_start_et.saturating_sub(self.lap_start_et_ms) as f64 / 1000.0;
        let use_lap_time_s = if frame.last_lap_time >= MIN_LAP_TIME {
            frame.last_lap_time
        } else {
            computed_lap_time_s
        };
        if use_lap_time_s < MIN_LAP_TIME {
            self.discarded_laps += 1;
            self.current_lap_number = frame.lap_number;
            self.take_lap_snapshots(frame);
            return events;
        }

        // Pit lane presence at the boundary: pit entry on this lap.
        let is_pit_in = frame.in_pit
            || frame.pit_state == PitState::Entering
            || frame.pit_state == PitState::Stopped;
        let is_pit_out = self.lap_start_in_pits;
        // Pit in/out laps are flagged, never clean pace laps.
        let valid = !(is_pit_in || is_pit_out);
        if valid {
            self.clean_lap_times_s.push(use_lap_time_s);
        }

        events.push(DetectorEvent::Lap(DetectedLap {
            lap_number: completed,
            lap_time_s: use_lap_time_s,
            fuel_start_l: self.lap_start_fuel_l,
            fuel_end_l: frame.fuel_level_l,
            fuel_used_l: (self.lap_start_fuel_l - frame.fuel_level_l).max(0.0),
            tyre_age_laps: self.tyre_age_laps,
            compound: self.lap_start_compound,
            wear_start: self.lap_start_wear,
            wear_end: frame.wear,
            valid,
            is_pit_in,
            is_pit_out,
        }));
        self.last_saved_lap = completed;

        // v1 pit bookkeeping: arm on pit-in, emit on pit-out.
        if is_pit_in {
            self.pit_in_lap_number = Some(completed);
            self.pit_in_lap_time_s = Some(use_lap_time_s);
            self.in_pit_stop_sequence = true;
        } else if self.in_pit_stop_sequence && is_pit_out {
            let ref_lap_time_s = if self.clean_lap_times_s.is_empty() {
                frame.last_lap_time
            } else {
                median(&self.clean_lap_times_s)
            };
            let calculated_loss_s =
                self.pit_in_lap_time_s.unwrap_or(0.0) + use_lap_time_s - 2.0 * ref_lap_time_s;
            let loss_s = self.fallback_pit_loss_s.max(calculated_loss_s);
            events.push(DetectorEvent::PitStop(DetectedPitStop {
                in_lap_number: self.pit_in_lap_number.unwrap_or(completed),
                out_lap_number: completed,
                loss_s,
                ref_lap_time_s,
            }));
            self.in_pit_stop_sequence = false;
            self.pit_in_lap_number = None;
            self.pit_in_lap_time_s = None;
        }

        // v1 stint handling after the lap is saved.
        if let Some(event) = self.handle_stint_change(frame, completed, is_pit_in) {
            events.push(event);
        }

        // Snapshots for the lap that just started.
        self.prev_lap_end_wear = frame.wear;
        self.has_prev_lap_end_wear = true;
        self.current_lap_number = frame.lap_number;
        self.take_lap_snapshots(frame);
        events
    }

    /// Closes the stint on tyre change or pit lane activity, else bumps
    /// the tyre age (v1 `_handle_stint_change`).
    fn handle_stint_change(
        &mut self,
        frame: &TelemetryFrame,
        completed: i32,
        pit_at_boundary: bool,
    ) -> Option<DetectorEvent> {
        let mut tyres_changed = false;
        if frame.compound != self.lap_start_compound {
            tyres_changed = true;
        } else if self.has_prev_lap_end_wear {
            for i in 0..WHEEL_COUNT {
                if frame.wear[i] > self.prev_lap_end_wear[i] + WEAR_RESET_JUMP_FRACTION {
                    tyres_changed = true;
                    break;
                }
            }
        }

        if tyres_changed || pit_at_boundary {
            let closed = DetectedStint {
                number: self.stint_number,
                compound: self.stint_compound,
                start_lap: self.stint_start_lap,
                end_lap: completed,
            };
            self.stint_number += 1;
            self.tyre_age_laps = 1;
            self.stint_compound = frame.compound;
            self.stint_start_lap = frame.lap_number;
            Some(DetectorEvent::StintClosed(closed))
        } else {
            self.tyre_age_laps += 1;
            None
        }
    }

    /// Snapshots the lap-start state (v1 `_take_lap_snapshots`).
    fn take_lap_snapshots(&mut self, frame: &TelemetryFrame) {
        self.lap_start_fuel_l = frame.fuel_level_l;
        self.lap_start_wear = frame.wear;
        self.lap_start_compound = frame.compound;
        self.lap_start_in_pits = frame.in_pit;
        self.lap_start_et_ms = frame.lap_start_et;
    }
}

// ---------------------------------------------------------------------------
// Tests: synthetic race through the detector, fixtures, determinism
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::frame::TelemetrySource;
    use crate::telemetry::synthetic::{SyntheticConfig, SyntheticSource};
    use std::time::Duration;

    /// Pulls every frame of a fresh replay through a fresh detector and
    /// collects the events (the gate integration path).
    fn run_detector_over_demo_race() -> Vec<DetectorEvent> {
        let mut source = SyntheticSource::new(SyntheticConfig::default());
        let mut detector = LapBoundaryDetector::new();
        let mut events = Vec::new();
        loop {
            match source.next_frame() {
                Ok(Some(frame)) => events.extend(detector.process_frame(&frame)),
                Ok(None) => break,
                Err(_) => panic!("synthetic replay must not fail"),
            }
        }
        events
    }

    fn events_of_kind(events: &[DetectorEvent]) -> (usize, usize, usize, usize) {
        (
            events
                .iter()
                .filter(|e| matches!(e, DetectorEvent::SessionStarted(_)))
                .count(),
            events
                .iter()
                .filter(|e| matches!(e, DetectorEvent::Lap(_)))
                .count(),
            events
                .iter()
                .filter(|e| matches!(e, DetectorEvent::PitStop(_)))
                .count(),
            events
                .iter()
                .filter(|e| matches!(e, DetectorEvent::StintClosed(_)))
                .count(),
        )
    }

    fn lap_event(event: &DetectorEvent) -> &DetectedLap {
        match event {
            DetectorEvent::Lap(lap) => lap,
            other => panic!("expected lap event, got {other:?}"),
        }
    }

    fn lap_events(events: &[DetectorEvent]) -> Vec<&DetectedLap> {
        events
            .iter()
            .filter_map(|e| match e {
                DetectorEvent::Lap(lap) => Some(lap),
                _ => None,
            })
            .collect()
    }

    /// Fixture frame for hand-built streams.
    fn fixture_frame(lap_number: i32, lap_start_et: u64, last_lap_time: f64) -> TelemetryFrame {
        TelemetryFrame {
            car_name: "Porsche 963".to_string(),
            track_name: "Sebring".to_string(),
            session_type: SessionType::Race,
            lap_number,
            lap_start_et,
            last_lap_time,
            fuel_level_l: 50.0,
            wear: [1.0; WHEEL_COUNT],
            compound: Compound::Medium,
            track_temp_c: 30.0,
            ambient_temp_c: 22.0,
            ..TelemetryFrame::default()
        }
    }

    /// Full synthetic race through the detector: lap count, fuel
    /// monotonic decrease per stint, exactly one pit stop, pit laps
    /// flagged invalid, D-12 discard behaviour, stint bookkeeping.
    #[test]
    fn synthetic_race_yields_laps_pits_and_stints_match_contract() {
        let events = run_detector_over_demo_race();
        let (sessions, laps, pit_stops, stints_closed) = events_of_kind(&events);
        assert_eq!(sessions, 1, "one stable session for the demo race");
        assert_eq!(laps, 20, "every demo lap is detected");
        assert_eq!(pit_stops, 1, "exactly one pit stop detected");
        assert_eq!(stints_closed, 1, "the opening stint closes at the stop");

        // Session event first, laps in order 1..=20.
        assert!(matches!(events[0], DetectorEvent::SessionStarted(_)));
        let laps = lap_events(&events);
        for (index, lap) in laps.iter().enumerate() {
            assert_eq!(lap.lap_number as usize, index + 1, "laps in order");
        }

        // D-12: every accepted lap is at least MIN_LAP_TIME long.
        for lap in &laps {
            assert!(
                lap.lap_time_s >= MIN_LAP_TIME,
                "lap {} below D-12 floor: {}",
                lap.lap_number,
                lap.lap_time_s
            );
        }

        // Fuel strictly decreasing within each stint, exactly one refuel
        // at the pit boundary.
        let pit_index = laps
            .iter()
            .position(|lap| lap.is_pit_in)
            .expect("pit-in lap");
        for window in laps[..pit_index + 1].windows(2) {
            assert!(
                window[1].fuel_start_l < window[0].fuel_start_l,
                "fuel monotonic decreasing in stint 1"
            );
        }
        for window in laps[pit_index + 1..].windows(2) {
            assert!(
                window[1].fuel_start_l < window[0].fuel_start_l,
                "fuel monotonic decreasing in stint 2"
            );
        }
        assert!(
            laps[pit_index + 1].fuel_start_l > laps[pit_index].fuel_start_l,
            "refuel happens exactly at the pit boundary"
        );
        assert!(laps[pit_index + 1].fuel_start_l > 100.0, "tank refilled");

        // Pit lap and out lap flagged, pit stop spans exactly those laps.
        assert!(laps[pit_index].is_pit_in && !laps[pit_index].is_pit_out);
        assert!(!laps[pit_index].valid);
        assert!(laps[pit_index + 1].is_pit_out && !laps[pit_index + 1].is_pit_in);
        assert!(!laps[pit_index + 1].valid);
        match &events
            .iter()
            .find(|e| matches!(e, DetectorEvent::PitStop(_)))
            .expect("pit stop event")
        {
            DetectorEvent::PitStop(stop) => {
                assert_eq!(stop.in_lap_number, 10);
                assert_eq!(stop.out_lap_number, 11);
                assert!(
                    stop.loss_s >= DEFAULT_PIT_LOSS,
                    "D-12 floor respected: {}",
                    stop.loss_s
                );
            }
            other => panic!("expected pit stop, got {other:?}"),
        }

        // Stint bookkeeping: stint 1 closed on laps 1..=10, stint 2 open.
        let closed = match events
            .iter()
            .find(|e| matches!(e, DetectorEvent::StintClosed(_)))
            .expect("stint event")
        {
            DetectorEvent::StintClosed(stint) => stint.clone(),
            other => panic!("expected stint, got {other:?}"),
        };
        assert_eq!(closed.number, 1);
        assert_eq!(closed.start_lap, 1);
        assert_eq!(closed.end_lap, 10);
        assert_eq!(closed.compound, Compound::Medium);

        let mut detector = LapBoundaryDetector::new();
        let mut source = SyntheticSource::new(SyntheticConfig::default());
        while let Some(frame) = source.next_frame().expect("replay must not fail") {
            detector.process_frame(&frame);
        }
        let open = detector.open_stint().expect("stint 2 open");
        assert_eq!(open.number, 2);
        assert_eq!(open.start_lap, 11);
        assert_eq!(detector.discarded_laps(), 0, "no demo lap is short");
    }

    /// Laps shorter than `MIN_LAP_TIME` are discarded: no event, counted.
    /// Covers both the reported-time path and the computed-time path.
    #[test]
    fn short_laps_are_discarded_per_d12() {
        let mut detector = LapBoundaryDetector::new();
        // First frame opens the session only.
        let events = detector.process_frame(&fixture_frame(1, 1_000, 0.0));
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], DetectorEvent::SessionStarted(_)));

        // Lap 1 completes at 15 s (reported): discarded.
        let events = detector.process_frame(&fixture_frame(2, 16_000, 15.0));
        assert!(events.is_empty());
        assert_eq!(detector.discarded_laps(), 1);

        // Lap 2 completes at 90 s: emitted.
        let events = detector.process_frame(&fixture_frame(3, 106_000, 90.0));
        assert_eq!(events.len(), 1);
        let lap = lap_event(&events[0]);
        assert_eq!(lap.lap_number, 2);
        assert!((lap.lap_time_s - 90.0).abs() < 1e-9);

        // Lap 3: reported time missing, computed time 3 s: discarded.
        let events = detector.process_frame(&fixture_frame(4, 109_000, 0.0));
        assert!(events.is_empty());
        assert_eq!(detector.discarded_laps(), 2);

        // Lap 4: reported time missing, computed 90 s (lap_start_et path): kept.
        let events = detector.process_frame(&fixture_frame(5, 199_000, 0.0));
        assert_eq!(events.len(), 1);
        let lap = lap_event(&events[0]);
        assert_eq!(lap.lap_number, 4);
        assert!((lap.lap_time_s - 90.0).abs() < 1e-9);
        assert_eq!(detector.discarded_laps(), 2);
    }

    /// Pit loss: calculated loss when clean history exists, D-12 floor
    /// (`DEFAULT_PIT_LOSS`) when the calculation would undercut it.
    #[test]
    fn pit_loss_uses_calculation_with_d12_floor() {
        // Clean 100 s laps; pit-in 130 s; pit-out 105 s.
        let mut detector = LapBoundaryDetector::new();
        detector.process_frame(&fixture_frame(1, 1_000, 0.0));
        detector.process_frame(&fixture_frame(2, 101_000, 100.0));
        // Pit-in lap 2 completes: frame reports the pit lane.
        let mut pit_in_frame = fixture_frame(3, 231_000, 130.0);
        pit_in_frame.in_pit = true;
        pit_in_frame.pit_state = PitState::Entering;
        detector.process_frame(&pit_in_frame);
        // Pit-out lap 3 completes: car back on track.
        let events = detector.process_frame(&fixture_frame(4, 336_000, 105.0));
        let stop = match events
            .iter()
            .find(|e| matches!(e, DetectorEvent::PitStop(_)))
        {
            Some(DetectorEvent::PitStop(stop)) => stop.clone(),
            other => panic!("expected pit stop, got {other:?}"),
        };
        assert_eq!(stop.in_lap_number, 2);
        assert_eq!(stop.out_lap_number, 3);
        assert!((stop.ref_lap_time_s - 100.0).abs() < 1e-9);
        // 130 + 105 - 2*100 = 35 > floor 30.
        assert!((stop.loss_s - 35.0).abs() < 1e-9);

        // Floor case: pit-in 120 s, pit-out 90 s -> 210 - 200 = 10 < 30.
        let mut detector = LapBoundaryDetector::new();
        detector.process_frame(&fixture_frame(1, 1_000, 0.0));
        detector.process_frame(&fixture_frame(2, 101_000, 100.0));
        let mut pit_in_frame = fixture_frame(3, 221_000, 120.0);
        pit_in_frame.in_pit = true;
        pit_in_frame.pit_state = PitState::Stopped;
        detector.process_frame(&pit_in_frame);
        let events = detector.process_frame(&fixture_frame(4, 311_000, 90.0));
        match events
            .iter()
            .find(|e| matches!(e, DetectorEvent::PitStop(_)))
        {
            Some(DetectorEvent::PitStop(stop)) => {
                assert!((stop.loss_s - DEFAULT_PIT_LOSS).abs() < 1e-9);
            }
            other => panic!("expected pit stop, got {other:?}"),
        }

        // Custom floor overrides the default when larger.
        let mut detector = LapBoundaryDetector::with_fallback_pit_loss(45.0);
        detector.process_frame(&fixture_frame(1, 1_000, 0.0));
        detector.process_frame(&fixture_frame(2, 101_000, 100.0));
        let mut pit_in_frame = fixture_frame(3, 221_000, 120.0);
        pit_in_frame.in_pit = true;
        detector.process_frame(&pit_in_frame);
        let events = detector.process_frame(&fixture_frame(4, 311_000, 90.0));
        match events
            .iter()
            .find(|e| matches!(e, DetectorEvent::PitStop(_)))
        {
            Some(DetectorEvent::PitStop(stop)) => {
                assert!((stop.loss_s - 45.0).abs() < 1e-9);
            }
            other => panic!("expected pit stop, got {other:?}"),
        }
    }

    /// Session lifecycle: identity change and lap-number regression both
    /// open a new session and reset stint state.
    #[test]
    fn session_changes_and_lap_regressions_reset() {
        let mut detector = LapBoundaryDetector::new();
        detector.process_frame(&fixture_frame(5, 1_000, 0.0));
        detector.process_frame(&fixture_frame(6, 91_000, 90.0));
        assert_eq!(detector.open_stint().expect("stint open").number, 1);

        // Track change: new session event.
        let mut other_track = fixture_frame(7, 181_000, 90.0);
        other_track.track_name = "Monza".to_string();
        let events = detector.process_frame(&other_track);
        assert_eq!(events.len(), 1);
        match &events[0] {
            DetectorEvent::SessionStarted(info) => {
                assert_eq!(info.track_name, "Monza");
                assert_eq!(info.session_type, SessionType::Race);
            }
            other => panic!("expected session start, got {other:?}"),
        }

        // Lap regression (race restart): new session event again.
        let events = detector.process_frame(&fixture_frame(2, 271_000, 90.0));
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], DetectorEvent::SessionStarted(_)));

        // The clean-lap history was cleared by the resets: after two more
        // laps the median ref lap reflects only post-reset laps.
        detector.process_frame(&fixture_frame(3, 361_000, 90.0));
        let events = detector.process_frame(&fixture_frame(4, 451_000, 90.0));
        assert!(events.iter().any(|e| matches!(e, DetectorEvent::Lap(_))));
        assert!(!events
            .iter()
            .any(|e| matches!(e, DetectorEvent::PitStop(_))));
    }

    /// Determinism: the same replay through two fresh detectors yields
    /// byte-identical event streams (R-09).
    #[test]
    fn detector_is_deterministic_over_the_same_stream() {
        let collect = || {
            let mut source = SyntheticSource::new(SyntheticConfig::default());
            let mut detector = LapBoundaryDetector::new();
            let mut events = Vec::new();
            while let Ok(Some(frame)) = source.next_frame() {
                events.extend(detector.process_frame(&frame));
            }
            events
        };
        let first = collect();
        let second = collect();
        assert_eq!(first, second);
        assert!(!first.is_empty());
    }

    /// The R-01 policy still floors at 50 ms: the detector never invites
    /// a busy-wait loop around it.
    #[test]
    fn pacing_policy_floor_respected() {
        let policy = crate::telemetry::frame::FrameRatePolicy::default();
        assert_eq!(policy.frame_interval(), Duration::from_millis(50));
    }
}
