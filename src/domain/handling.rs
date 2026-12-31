//! Handling analysis: per-corner grip from wear and temperature (the grip
//! circle), damper classification, phase balance (understeer / oversteer /
//! neutral) and the corner time-loss ranking.
//!
//! Rust port of the Arena golden reference `src/lib/domain/handling.ts`
//! (1:1 behaviour, checks H-1 .. H-5). The phase balance is deliberately
//! sensitive only to *differences* between the axles: a car with identical
//! axle grip and identical damper deflection reads NEUTRAL in every phase
//! (the deliberate fix carried over from the donor build).
//!
//! Pure and deterministic: no I/O, no clock.

use serde::{Deserialize, Serialize};

use crate::domain::sectors::{LapRecord, OptimalLap};
use crate::domain::trackmap::TrackMap;
use crate::domain::types::{clamp, mean, Wheels, WHEEL_LABELS};

// ---------------------------------------------------------------------------
// Grip model constants (handling.ts `GRIP`, documented in DECISIONS.md)
// ---------------------------------------------------------------------------

/// Tread fraction that still gives full mechanical grip (the grip floor).
pub const GRIP_WEAR_FLOOR: f64 = 0.35;
/// Span of the wear-to-grip map above the floor (1.0 wear maps to full grip).
pub const GRIP_WEAR_SPAN: f64 = 0.65;
/// Tyre core temperature (Celsius) that gives peak grip.
pub const GRIP_OPTIMAL_TYRE_TEMP_C: f64 = 90.0;
/// Temperature span (Celsius) over which grip falls away from the optimum.
pub const GRIP_TEMP_SPAN_C: f64 = 70.0;
/// Maximum grip penalty applied at extreme tyre temperatures.
pub const GRIP_MAX_TEMP_PENALTY: f64 = 0.5;
/// Damper stroke (mm) used to normalise the deflection reading.
pub const GRIP_STROKE_MM: f64 = 60.0;
/// Deflection ratio at or above which the damper is bottoming.
pub const GRIP_BOTTOMING_RATIO: f64 = 0.85;
/// Deflection ratio at or below which the damper is idling.
pub const GRIP_IDLE_RATIO: f64 = 0.15;
/// The "high" band starts at this fraction of the bottoming ratio (0.85*0.75).
pub const GRIP_HIGH_RATIO: f64 = GRIP_BOTTOMING_RATIO * 0.75;
/// Upper clamp of the damper ratio (allows slightly over-stroke readings).
pub const GRIP_RATIO_CLAMP_MAX: f64 = 1.2;
/// |balance| below this counts as neutral (no understeer / oversteer call).
pub const GRIP_BALANCE_THRESHOLD: f64 = 0.02;
/// Dominant-wheel grip below this triggers the "low grip" corner hint.
pub const GRIP_LOW_HINT_THRESHOLD: f64 = 0.72;
/// Corner loss below this (seconds) counts as "at reference pace".
pub const CORNER_AT_REFERENCE_S: f64 = 0.02;

// ---------------------------------------------------------------------------
// Phase sensitivity weights (handling.ts `PHASE_WEIGHTS`)
// ---------------------------------------------------------------------------

/// Entry-phase axle-grip difference sensitivity (`diff`).
pub const PHASE_DIFF_ENTRY: f64 = 1.15;
/// Entry-phase damper-load sensitivity (`load`).
pub const PHASE_LOAD_ENTRY: f64 = 0.06;
/// Apex-phase axle-grip difference sensitivity (`diff`).
pub const PHASE_DIFF_APEX: f64 = 1.00;
/// Apex-phase damper-load sensitivity (`load`).
pub const PHASE_LOAD_APEX: f64 = 0.03;
/// Exit-phase axle-grip difference sensitivity (`diff`).
pub const PHASE_DIFF_EXIT: f64 = 0.85;
/// Exit-phase damper-load sensitivity (`load`).
pub const PHASE_LOAD_EXIT: f64 = 0.08;

/// Per-phase sensitivity weights: `diff` scales the front/rear axle grip
/// difference (a car with identical axles reads neutral in every phase),
/// `load` turns the damper deflection difference into a balance offset:
/// rear deflection above front deflection means the weight sits at the
/// back, which takes bite off the front axle.
fn phase_weights(phase: PhaseName) -> (f64, f64) {
    match phase {
        PhaseName::Entry => (PHASE_DIFF_ENTRY, PHASE_LOAD_ENTRY),
        PhaseName::Apex => (PHASE_DIFF_APEX, PHASE_LOAD_APEX),
        PhaseName::Exit => (PHASE_DIFF_EXIT, PHASE_LOAD_EXIT),
    }
}

// ---------------------------------------------------------------------------
// Grip per corner
// ---------------------------------------------------------------------------

/// Grip contribution of the worn tread fraction:
/// `GRIP_WEAR_FLOOR + GRIP_WEAR_SPAN * wear`, clamped to 0..1.
pub fn wear_grip(wear: f64) -> f64 {
    clamp(GRIP_WEAR_FLOOR + GRIP_WEAR_SPAN * wear, 0.0, 1.0)
}

/// Grip contribution of the tyre temperature: 1 at the optimal temperature,
/// falling away by `|t - optimal| / span` up to the maximum penalty.
pub fn temp_grip(tyre_temp_c: f64) -> f64 {
    let penalty = clamp(
        (tyre_temp_c - GRIP_OPTIMAL_TYRE_TEMP_C).abs() / GRIP_TEMP_SPAN_C,
        0.0,
        GRIP_MAX_TEMP_PENALTY,
    );
    1.0 - penalty
}

/// Per-corner grip: the product of the wear and temperature contributions,
/// clamped to 0..1.
pub fn corner_grip(wear: f64, tyre_temp_c: f64) -> f64 {
    clamp(wear_grip(wear) * temp_grip(tyre_temp_c), 0.0, 1.0)
}

/// One wheel of the grip circle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CornerGrip {
    /// Wheel index in the fixed order (FL, FR, RL, RR).
    pub wheel: usize,
    /// Human wheel label ("FL", "FR", ...).
    pub label: String,
    /// Tread fraction, 1.0 = new.
    pub wear: f64,
    /// Tyre core temperature, Celsius.
    pub temp_c: f64,
    /// Combined grip, 0..1.
    pub grip: f64,
    /// Wear contribution to the grip.
    pub wear_grip: f64,
    /// Temperature contribution to the grip.
    pub temp_grip: f64,
}

// ---------------------------------------------------------------------------
// Damper classification
// ---------------------------------------------------------------------------

/// Damper working range verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DamperState {
    /// At or above `GRIP_BOTTOMING_RATIO` of the stroke.
    Bottoming,
    /// Close to bottoming (the 0.75*bottoming band).
    High,
    /// Inside the normal working range.
    Working,
    /// At or below `GRIP_IDLE_RATIO` of the stroke: barely working.
    Idle,
}

impl DamperState {
    /// ASCII label, matching the TS string union.
    pub fn as_str(self) -> &'static str {
        match self {
            DamperState::Bottoming => "bottoming",
            DamperState::High => "high",
            DamperState::Working => "working",
            DamperState::Idle => "idle",
        }
    }
}

/// Classification of one damper reading.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DamperVerdict {
    /// Wheel index in the fixed order (FL, FR, RL, RR).
    pub wheel: usize,
    /// Human wheel label ("FL", "FR", ...).
    pub label: String,
    /// Raw deflection reading, mm.
    pub deflection_mm: f64,
    /// Deflection over stroke, clamped to 0..1.2.
    pub ratio: f64,
    /// The band the reading falls into.
    pub state: DamperState,
    /// Human-readable hint for the overlay / voice layer.
    pub hint: String,
}

/// Human label for a wheel index (`WHEEL_LABELS[i]`, or `W{i}` out of range).
fn wheel_label(wheel: usize) -> String {
    match WHEEL_LABELS.get(wheel) {
        Some(label) => (*label).to_string(),
        None => format!("W{wheel}"),
    }
}

/// Classify one damper reading by its deflection ratio over the 60 mm stroke:
/// >= 85% bottoming, >= 63.75% high, <= 15% idle, else working.
pub fn classify_damper(wheel: usize, deflection_mm: f64) -> DamperVerdict {
    let ratio = clamp(deflection_mm / GRIP_STROKE_MM, 0.0, GRIP_RATIO_CLAMP_MAX);
    let state = if ratio >= GRIP_BOTTOMING_RATIO {
        DamperState::Bottoming
    } else if ratio <= GRIP_IDLE_RATIO {
        DamperState::Idle
    } else if ratio >= GRIP_HIGH_RATIO {
        DamperState::High
    } else {
        DamperState::Working
    };
    let label = wheel_label(wheel);
    let percent = ratio * 100.0;
    let hint = match state {
        DamperState::Bottoming => format!(
            "{label} is bottoming ({percent:.0}% of stroke): raise ride height or stiffen the spring"
        ),
        DamperState::High => format!(
            "{label} is close to bottoming ({percent:.0}% of stroke): watch kerb strikes"
        ),
        DamperState::Idle => format!(
            "{label} is barely working ({percent:.0}% of stroke): damper may be too stiff"
        ),
        DamperState::Working => {
            format!("{label} is working in its range ({percent:.0}% of stroke)")
        }
    };
    DamperVerdict {
        wheel,
        label,
        deflection_mm,
        ratio,
        state,
        hint,
    }
}

// ---------------------------------------------------------------------------
// Phase balance (grip circle)
// ---------------------------------------------------------------------------

/// Corner phase of the balance read-out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PhaseName {
    /// Corner entry (turn-in).
    Entry,
    /// Mid-corner apex.
    Apex,
    /// Corner exit (on the throttle).
    Exit,
}

impl PhaseName {
    /// ASCII label, matching the TS string union.
    pub fn as_str(self) -> &'static str {
        match self {
            PhaseName::Entry => "entry",
            PhaseName::Apex => "apex",
            PhaseName::Exit => "exit",
        }
    }
}

/// Balance verdict for one phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PhaseBalance {
    /// Front axle loses grip first: the car runs wide.
    Understeer,
    /// Rear axle loses grip first: the car rotates too much.
    Oversteer,
    /// Within `GRIP_BALANCE_THRESHOLD` of zero.
    Neutral,
}

impl PhaseBalance {
    /// ASCII label, matching the TS string union.
    pub fn as_str(self) -> &'static str {
        match self {
            PhaseBalance::Understeer => "understeer",
            PhaseBalance::Oversteer => "oversteer",
            PhaseBalance::Neutral => "neutral",
        }
    }
}

/// Whole-car balance summary: the per-phase verdicts folded into one call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BalanceSummary {
    /// At least two phases read understeer.
    Understeer,
    /// At least two phases read oversteer.
    Oversteer,
    /// Every phase reads neutral (identical axles and dampers).
    Balanced,
}

impl BalanceSummary {
    /// ASCII label, matching the TS string union.
    pub fn as_str(self) -> &'static str {
        match self {
            BalanceSummary::Understeer => "understeer",
            BalanceSummary::Oversteer => "oversteer",
            BalanceSummary::Balanced => "balanced",
        }
    }
}

/// Balance verdict for one phase, with the numbers behind it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhaseVerdict {
    /// The phase this verdict belongs to.
    pub phase: PhaseName,
    /// Raw balance value (positive = oversteer side).
    pub balance: f64,
    /// Classification against the threshold.
    pub verdict: PhaseBalance,
    /// Mean front-axle grip used for the computation.
    pub front_grip: f64,
    /// Mean rear-axle grip used for the computation.
    pub rear_grip: f64,
    /// Damper deflection contribution to the balance.
    pub load_term: f64,
}

/// Full grip circle: per-wheel grip and dampers, per-phase balance and the
/// whole-car summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GripCircle {
    /// Per-wheel grip contributions (order FL, FR, RL, RR).
    pub corners: Vec<CornerGrip>,
    /// Per-wheel damper verdicts (order FL, FR, RL, RR).
    pub dampers: Vec<DamperVerdict>,
    /// Per-phase balance verdicts (entry, apex, exit).
    pub phases: Vec<PhaseVerdict>,
    /// Mean front-axle grip.
    pub front_avg: f64,
    /// Mean rear-axle grip.
    pub rear_avg: f64,
    /// Mean left-side grip.
    pub left_avg: f64,
    /// Mean right-side grip.
    pub right_avg: f64,
    /// Whole-car axle grip difference (front - rear).
    pub balance: f64,
    /// Mean grip across all four wheels.
    pub total: f64,
    /// Folded summary of the per-phase verdicts.
    pub summary: BalanceSummary,
    /// Index of the weakest wheel in `corners`.
    pub worst_corner: usize,
}

/// Build the grip circle from per-wheel wear, tyre temperature and damper
/// deflection vectors (order FL, FR, RL, RR).
///
/// With identical axle wear/temperature and identical damper deflection the
/// balance is exactly zero, so every phase reads neutral and the summary is
/// `balanced` - the grip model never invents an imbalance from symmetric
/// inputs.
pub fn grip_circle(wear: Wheels, temp: Wheels, damper: Wheels) -> GripCircle {
    let corners: Vec<CornerGrip> = wear
        .iter()
        .enumerate()
        .map(|(i, &w)| {
            let wg = wear_grip(w);
            let tg = temp_grip(temp[i]);
            CornerGrip {
                wheel: i,
                label: wheel_label(i),
                wear: w,
                temp_c: temp[i],
                grip: clamp(wg * tg, 0.0, 1.0),
                wear_grip: wg,
                temp_grip: tg,
            }
        })
        .collect();
    let dampers: Vec<DamperVerdict> = damper
        .iter()
        .enumerate()
        .map(|(i, &d)| classify_damper(i, d))
        .collect();

    let front_grip = mean(&[corners[0].grip, corners[1].grip]);
    let rear_grip = mean(&[corners[2].grip, corners[3].grip]);
    let front_defl = mean(&[damper[0], damper[1]]);
    let rear_defl = mean(&[damper[2], damper[3]]);

    let phases: Vec<PhaseVerdict> = [PhaseName::Entry, PhaseName::Apex, PhaseName::Exit]
        .iter()
        .map(|&phase| {
            let (diff, load) = phase_weights(phase);
            let load_term = (-load * (rear_defl - front_defl)) / GRIP_STROKE_MM;
            let balance = diff * (front_grip - rear_grip) + load_term;
            let verdict = if balance < -GRIP_BALANCE_THRESHOLD {
                PhaseBalance::Understeer
            } else if balance > GRIP_BALANCE_THRESHOLD {
                PhaseBalance::Oversteer
            } else {
                PhaseBalance::Neutral
            };
            PhaseVerdict {
                phase,
                balance,
                verdict,
                front_grip,
                rear_grip,
                load_term,
            }
        })
        .collect();

    let balance = front_grip - rear_grip;
    let mut under_count = 0usize;
    let mut over_count = 0usize;
    for p in &phases {
        match p.verdict {
            PhaseBalance::Understeer => under_count += 1,
            PhaseBalance::Oversteer => over_count += 1,
            PhaseBalance::Neutral => {}
        }
    }
    let summary = if under_count >= 2 {
        BalanceSummary::Understeer
    } else if over_count >= 2 {
        BalanceSummary::Oversteer
    } else if under_count + over_count == 0 {
        BalanceSummary::Balanced
    } else if balance < 0.0 {
        BalanceSummary::Understeer
    } else {
        BalanceSummary::Oversteer
    };

    let worst_corner = corners
        .iter()
        .enumerate()
        .min_by(|a, b| {
            a.1.grip
                .partial_cmp(&b.1.grip)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(i, _)| i)
        .unwrap_or(0);

    let grips: Vec<f64> = corners.iter().map(|c| c.grip).collect();
    let left_avg = mean(&[corners[0].grip, corners[2].grip]);
    let right_avg = mean(&[corners[1].grip, corners[3].grip]);
    GripCircle {
        corners,
        dampers,
        phases,
        front_avg: front_grip,
        rear_avg: rear_grip,
        left_avg,
        right_avg,
        balance,
        total: mean(&grips),
        summary,
        worst_corner,
    }
}

// ---------------------------------------------------------------------------
// Corner time-loss ranking
// ---------------------------------------------------------------------------

/// One corner's time against the optimal-lap reference, with a hint derived
/// from the grip circle on the corner's dominant wheel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CornerLoss {
    /// Corner display name from the track map.
    pub name: String,
    /// First micro-sector index of the corner.
    pub from_ms: usize,
    /// Last micro-sector index actually summed (clamped to the lap length).
    pub to_ms: usize,
    /// Lap time spent in the corner, seconds.
    pub time_s: f64,
    /// Optimal-lap reference time for the same indices, seconds.
    pub reference_s: f64,
    /// Time lost against the reference, floored at zero.
    pub loss_s: f64,
    /// Dominant load wheel index for this corner.
    pub dominant_wheel: usize,
    /// Grip of the dominant wheel (0.0 without a grip circle).
    pub dominant_grip: f64,
    /// Damper state of the dominant wheel ("working" without a circle).
    pub damper_state: DamperState,
    /// Human-readable hint for the overlay / voice layer.
    pub hint: String,
}

/// Rank the track's corners by time lost: group the lap's micro-sectors per
/// corner via the map, subtract the optimal-lap reference and attach a hint
/// from the dominant wheel's grip and damper state. Sorted by loss
/// descending, ties broken by earlier track position.
pub fn rank_corners(
    lap: &LapRecord,
    optimal: Option<&OptimalLap>,
    map: &TrackMap,
    circle: Option<&GripCircle>,
) -> Vec<CornerLoss> {
    let Some(ms) = lap.sector_times.ms.as_ref().filter(|m| !m.is_empty()) else {
        return Vec::new();
    };
    let mut rows: Vec<CornerLoss> = Vec::new();
    for corner in &map.corners {
        let to = corner.to_ms.min(ms.len() - 1);
        if corner.from_ms > to {
            continue;
        }
        let mut time_s = 0.0;
        let mut reference_s = 0.0;
        for (offset, &t) in ms[corner.from_ms..=to].iter().enumerate() {
            let i = corner.from_ms + offset;
            time_s += t;
            reference_s += optimal.and_then(|o| o.best.get(i)).copied().unwrap_or(t);
        }
        let loss_s = f64::max(0.0, time_s - reference_s);
        let dominant_grip = circle
            .and_then(|c| c.corners.get(corner.dominant_wheel))
            .map_or(0.0, |c| c.grip);
        let damper_state = circle
            .and_then(|c| c.dampers.get(corner.dominant_wheel))
            .map_or(DamperState::Working, |d| d.state);
        let hint = if loss_s < CORNER_AT_REFERENCE_S {
            "At reference pace: nothing to recover here".to_string()
        } else if damper_state == DamperState::Bottoming {
            format!(
                "Bottoming on {}: raise ride height, then re-check the {} minimum speed",
                wheel_label(corner.dominant_wheel),
                corner.name
            )
        } else if dominant_grip < GRIP_LOW_HINT_THRESHOLD {
            format!(
                "Low {} grip ({dominant_grip:.2}): protect the tyre temperature and brake 3 m earlier to rotate the car",
                wheel_label(corner.dominant_wheel)
            )
        } else {
            format!(
                "Grip is available ({dominant_grip:.2}): carry more entry speed into {} and get on the throttle earlier",
                corner.name
            )
        };
        rows.push(CornerLoss {
            name: corner.name.clone(),
            from_ms: corner.from_ms,
            to_ms: to,
            time_s,
            reference_s,
            loss_s,
            dominant_wheel: corner.dominant_wheel,
            dominant_grip,
            damper_state,
            hint,
        });
    }
    rows.sort_by(|a, b| {
        b.loss_s
            .partial_cmp(&a.loss_s)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.from_ms.cmp(&b.from_ms))
    });
    rows
}

// ---------------------------------------------------------------------------
// Tests (checks H-1 .. H-5 with the exact Arena fixture numbers)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::sectors::SectorTimes;
    use crate::domain::trackmap::track_map;
    use crate::domain::types::{WHEEL_FL, WHEEL_FR};

    /// H-1 tolerance on the derived fixture balance, absolute.
    const FIXTURE_TOLERANCE: f64 = 1e-9;

    /// H-1 fixture: front axles worn and hot, rear axles fresh and cool,
    /// rear dampers softer than the front.
    #[test]
    fn h1_front_limited_wear_reads_understeer_in_all_phases() {
        let circle = grip_circle(
            [0.55, 0.55, 0.92, 0.92],
            [106.0, 105.0, 88.0, 87.0],
            [30.0, 30.0, 26.0, 26.0],
        );
        assert_eq!(circle.summary, BalanceSummary::Understeer);
        for p in &circle.phases {
            assert_eq!(p.verdict, PhaseBalance::Understeer, "phase {:?}", p.phase);
        }
        // Arena H-1 detail: balance = -0.363 (front grip 0.55084 vs rear 0.91414).
        assert!(
            (circle.balance - (-0.363_303_571_428_571_4)).abs() < FIXTURE_TOLERANCE,
            "balance = {}",
            circle.balance
        );
        // Entry: 1.15 * diff + 0.06 * (front-rear defl)/60.
        assert!(
            (circle.phases[0].balance - (-0.413_799_107_142_857_1)).abs() < FIXTURE_TOLERANCE,
            "entry balance = {}",
            circle.phases[0].balance
        );
        assert!(
            (circle.phases[1].balance - (-0.361_303_571_428_571_4)).abs() < FIXTURE_TOLERANCE,
            "apex balance = {}",
            circle.phases[1].balance
        );
        assert!(
            (circle.phases[2].balance - (-0.303_474_702_380_952_4)).abs() < FIXTURE_TOLERANCE,
            "exit balance = {}",
            circle.phases[2].balance
        );
        assert!(circle.worst_corner <= 1);
    }

    /// H-2 fixture: rear axles worn and hot, front fresh: oversteer.
    #[test]
    fn h2_rear_limited_wear_reads_oversteer() {
        let circle = grip_circle(
            [0.95, 0.95, 0.6, 0.6],
            [88.0, 88.0, 102.0, 103.0],
            [22.0, 22.0, 40.0, 42.0],
        );
        assert_eq!(circle.summary, BalanceSummary::Oversteer);
        assert!(
            circle
                .phases
                .iter()
                .all(|p| p.verdict == PhaseBalance::Oversteer),
            "phases = {:?}",
            circle.phases.iter().map(|p| p.verdict).collect::<Vec<_>>()
        );
        // Arena H-2 detail: balance = 0.332.
        assert!(
            (circle.balance - 0.332).abs() < FIXTURE_TOLERANCE,
            "balance = {}",
            circle.balance
        );
    }

    /// H-3: a balanced car with working dampers reads neutral in every phase
    /// (identical axles and identical dampers never invent an imbalance).
    #[test]
    fn h3_balanced_car_with_working_dampers_is_neutral() {
        let circle = grip_circle(
            [0.85, 0.85, 0.85, 0.85],
            [90.0, 90.0, 90.0, 90.0],
            [30.0, 30.0, 30.0, 30.0],
        );
        assert!(
            circle
                .phases
                .iter()
                .all(|p| p.verdict == PhaseBalance::Neutral),
            "phases = {:?}",
            circle.phases.iter().map(|p| p.verdict).collect::<Vec<_>>()
        );
        assert_eq!(circle.summary, BalanceSummary::Balanced);
        assert_eq!(circle.balance, 0.0);
        assert_eq!(circle.front_avg, circle.rear_avg);
        assert_eq!(circle.total, circle.front_avg);
    }

    /// H-4: damper threshold bands at 60 mm stroke: 55 mm bottoming,
    /// 50 mm high, 30 mm working, 5 mm idle - with the exact hint wording.
    #[test]
    fn h4_damper_threshold_bands() {
        let states: Vec<DamperState> = [55.0, 50.0, 30.0, 5.0]
            .iter()
            .map(|&mm| classify_damper(0, mm).state)
            .collect();
        assert_eq!(
            states,
            vec![
                DamperState::Bottoming,
                DamperState::High,
                DamperState::Working,
                DamperState::Idle
            ]
        );
        let bottom = classify_damper(WHEEL_FL, 55.0);
        assert_eq!(
            bottom.hint,
            "FL is bottoming (92% of stroke): raise ride height or stiffen the spring"
        );
        let high = classify_damper(WHEEL_FL, 50.0);
        assert_eq!(
            high.hint,
            "FL is close to bottoming (83% of stroke): watch kerb strikes"
        );
        assert!((high.ratio - GRIP_HIGH_RATIO).abs() > FIXTURE_TOLERANCE);
        let working = classify_damper(WHEEL_FL, 30.0);
        assert_eq!(working.hint, "FL is working in its range (50% of stroke)");
        let idle = classify_damper(WHEEL_FL, 5.0);
        assert_eq!(
            idle.hint,
            "FL is barely working (8% of stroke): damper may be too stiff"
        );
    }

    /// H-5 fixture: 24 micro-sectors at 8.9 s with a loss at indices 16/17
    /// (Porsche Curves 1, FR dominant). The ranking must put that corner on
    /// top with a 1.20 s loss and a low-FR-grip hint (grip 0.59).
    #[test]
    fn h5_corner_ranking_puts_fr_limited_corner_on_top() {
        let mut ms = vec![8.9; 24];
        ms[16] = 9.6;
        ms[17] = 9.4; // Porsche Curves 1 (FR dominant)
        let slow_lap = LapRecord {
            lap_number: 12,
            lap_time_s: Some(215.0),
            valid: true,
            tyre_age: 3,
            sector_times: SectorTimes {
                s1: 71.2,
                s2: 71.2,
                s3: 72.6,
                ms: Some(ms),
                speed: None,
            },
            ..LapRecord::default()
        };
        let reference = vec![8.9; 24];
        let optimal = OptimalLap {
            best: reference.clone(),
            owners: vec![1; 24],
            theoretical_best_s: reference.iter().sum(),
            laps: 5,
            composed: true,
        };
        let circle = grip_circle(
            [0.9, 0.6, 0.9, 0.9],
            [88.0, 104.0, 88.0, 88.0],
            [28.0, 30.0, 26.0, 24.0],
        );
        let ranking = rank_corners(
            &slow_lap,
            Some(&optimal),
            &track_map("Circuit de la Sarthe"),
            Some(&circle),
        );
        assert_eq!(ranking.len(), 9);
        let top = &ranking[0];
        assert_eq!(top.name, "Porsche Curves 1");
        assert!(
            (top.loss_s - 1.20).abs() < FIXTURE_TOLERANCE,
            "loss = {}",
            top.loss_s
        );
        assert!(top.loss_s > 0.5);
        assert_eq!(top.dominant_wheel, WHEEL_FR);
        assert!(
            (top.dominant_grip - 0.592).abs() < FIXTURE_TOLERANCE,
            "grip = {}",
            top.dominant_grip
        );
        assert_eq!(top.damper_state, DamperState::Working);
        assert!(
            top.hint.contains("Low FR grip (0.59)"),
            "hint = {}",
            top.hint
        );
        // Every other corner is exactly at reference pace.
        for row in &ranking[1..] {
            assert_eq!(row.loss_s, 0.0, "corner {}", row.name);
            assert_eq!(row.hint, "At reference pace: nothing to recover here");
        }
    }

    /// Ranking without micro-sector data yields no rows.
    #[test]
    fn rank_corners_without_micro_sectors_is_empty() {
        let lap = LapRecord {
            lap_number: 1,
            lap_time_s: Some(215.0),
            valid: true,
            ..LapRecord::default()
        };
        let map = track_map("Circuit de la Sarthe");
        assert!(rank_corners(&lap, None, &map, None).is_empty());
    }

    /// Ranking without an optimal lap references the lap itself: no loss.
    #[test]
    fn rank_corners_without_optimal_self_references() {
        let mut ms = vec![8.9; 24];
        ms[16] = 9.6;
        let lap = LapRecord {
            lap_number: 1,
            lap_time_s: Some(215.0),
            valid: true,
            sector_times: SectorTimes {
                ms: Some(ms),
                ..SectorTimes::default()
            },
            ..LapRecord::default()
        };
        let map = track_map("Circuit de la Sarthe");
        let rows = rank_corners(&lap, None, &map, None);
        assert_eq!(rows.len(), 9);
        assert!(rows.iter().all(|r| r.loss_s == 0.0));
        assert_eq!(rows[0].damper_state, DamperState::Working);
        assert_eq!(rows[0].dominant_grip, 0.0);
    }

    /// Grip helper functions reproduce the model constants.
    #[test]
    fn grip_helpers_match_the_model() {
        assert!((wear_grip(1.0) - 1.0).abs() < FIXTURE_TOLERANCE);
        assert!((wear_grip(0.0) - GRIP_WEAR_FLOOR).abs() < FIXTURE_TOLERANCE);
        assert!((wear_grip(0.55) - 0.7075).abs() < FIXTURE_TOLERANCE);
        assert!((temp_grip(90.0) - 1.0).abs() < FIXTURE_TOLERANCE);
        assert!((temp_grip(160.0) - (1.0 - GRIP_MAX_TEMP_PENALTY)).abs() < FIXTURE_TOLERANCE);
        assert!((temp_grip(104.0) - 0.8).abs() < FIXTURE_TOLERANCE);
        assert!((corner_grip(0.6, 104.0) - 0.592).abs() < FIXTURE_TOLERANCE);
        assert!((corner_grip(1.0, 90.0) - 1.0).abs() < FIXTURE_TOLERANCE);
    }
}
