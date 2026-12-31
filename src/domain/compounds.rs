//! Tyre compound behaviour table and compound recommender.
//!
//! Ports the v1 donor modules 1:1:
//! - `analysis/compounds.py` — compound catalogue, vendor-name normalisation,
//!   stint-window/pace/wear scoring, per-stint compound plans.
//! - `analysis/classes.py` — car-class mapping and parameters (fuel burn, pit
//!   loss, class wear rate, average speed), plus cross-class traffic penalty
//!   factors. They live here because the Wave-1 module tree has no separate
//!   `classes` module (see `domain/mod.rs`).
//!
//! Canonical compound names follow the v1 catalogue strings
//! (`"Soft"`, `"Medium"`, `"Hard"`, `"Inter"`, `"Wet"`); `canonical_compound`
//! maps them onto the shared `types::Compound` enum for interop.
//! All functions are pure and deterministic; sorting ties keep candidate
//! order (stable sort, matching the Python donor).

use serde::{Deserialize, Serialize};

use crate::domain::sectors::{lap_time, median, LapRecord};
use crate::domain::types::Compound;

// ── Compound catalogue (compounds.py `COMPOUND_PROFILES`, verbatim) ────────

/// Stint-window/pace profile of one compound.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CompoundProfile {
    /// DRY compounds for dry stints, WET compounds for wet stints.
    pub compound_type: CompoundType,
    /// Shortest stint length the compound is built for, laps.
    pub short_stint: u32,
    /// Longest stint length the compound is built for, laps.
    pub long_stint: u32,
    /// Relative pace factor vs the baseline compound (1.000); lower = faster.
    pub pace_factor: f64,
}

/// Wet/dry family of a compound (v1 `"DRY"`/`"WET"` tokens).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CompoundType {
    /// Dry-weather slicks.
    #[serde(rename = "DRY")]
    Dry,
    /// Wet-weather treaded tyres.
    #[serde(rename = "WET")]
    Wet,
}

impl CompoundType {
    /// v1 token of the family ("DRY"/"WET").
    pub fn as_str(self) -> &'static str {
        match self {
            CompoundType::Dry => "DRY",
            CompoundType::Wet => "WET",
        }
    }
}

/// Canonical compound names in catalogue order (v1 dict order).
pub const CANONICAL_COMPOUNDS: [&str; 5] = ["Soft", "Medium", "Hard", "Inter", "Wet"];

/// Grip ordering, fastest to slowest (equals ascending pace factor).
pub const GRIP_ORDER: [&str; 5] = ["Soft", "Medium", "Hard", "Inter", "Wet"];

/// Catalogue lookup by canonical name; `None` for unknown names.
pub fn compound_profile(name: &str) -> Option<&'static CompoundProfile> {
    match name {
        "Soft" => Some(&SOFT_PROFILE),
        "Medium" => Some(&MEDIUM_PROFILE),
        "Hard" => Some(&HARD_PROFILE),
        "Inter" => Some(&INTER_PROFILE),
        "Wet" => Some(&WET_PROFILE),
        _ => None,
    }
}

/// Soft: qualifying / short stints, fastest of the range.
pub const SOFT_PROFILE: CompoundProfile = CompoundProfile {
    compound_type: CompoundType::Dry,
    short_stint: 0,
    long_stint: 10,
    pace_factor: 0.997,
};
/// Medium: the standard stint compound, baseline pace.
pub const MEDIUM_PROFILE: CompoundProfile = CompoundProfile {
    compound_type: CompoundType::Dry,
    short_stint: 8,
    long_stint: 22,
    pace_factor: 1.000,
};
/// Hard: long-run compound, slowest slick.
pub const HARD_PROFILE: CompoundProfile = CompoundProfile {
    compound_type: CompoundType::Dry,
    short_stint: 18,
    long_stint: 40,
    pace_factor: 1.004,
};
/// Intermediate: light-rain cross tyre.
pub const INTER_PROFILE: CompoundProfile = CompoundProfile {
    compound_type: CompoundType::Wet,
    short_stint: 0,
    long_stint: 30,
    pace_factor: 1.020,
};
/// Full wet: heavy-rain tyre.
pub const WET_PROFILE: CompoundProfile = CompoundProfile {
    compound_type: CompoundType::Wet,
    short_stint: 0,
    long_stint: 40,
    pace_factor: 1.040,
};

/// D-03 base wear rates, tread fraction per lap.
pub const WEAR_RATE_SOFT: f64 = 0.10;
/// D-03 wear rate for Medium.
pub const WEAR_RATE_MEDIUM: f64 = 0.065;
/// D-03 wear rate for Hard.
pub const WEAR_RATE_HARD: f64 = 0.04;
/// D-03 wear rate for Wet.
pub const WEAR_RATE_WET: f64 = 0.08;
/// D-03 wear rate for Intermediate.
pub const WEAR_RATE_INTERMEDIATE: f64 = 0.07;

/// D-03 base wear rate by canonical name; unknown names fall back to Medium.
pub fn base_wear_rate(name: &str) -> f64 {
    match name {
        "Soft" => WEAR_RATE_SOFT,
        "Hard" => WEAR_RATE_HARD,
        "Wet" => WEAR_RATE_WET,
        "Inter" => WEAR_RATE_INTERMEDIATE,
        _ => WEAR_RATE_MEDIUM, // D-03: unknown -> Medium
    }
}

/// Maps a canonical v1 name onto the shared `types::Compound` enum
/// (v1 "Inter" is the enum's "Intermediate").
pub fn canonical_compound(name: &str) -> Option<Compound> {
    match name {
        "Soft" => Some(Compound::Soft),
        "Medium" => Some(Compound::Medium),
        "Hard" => Some(Compound::Hard),
        "Inter" => Some(Compound::Intermediate),
        "Wet" => Some(Compound::Wet),
        _ => None,
    }
}

/// Grip rank of a compound, 0 = most grip; `None` for unknown names.
pub fn grip_rank(name: &str) -> Option<usize> {
    GRIP_ORDER.iter().position(|c| *c == name)
}

/// Pace factor of a compound; `None` for unknown names.
pub fn pace_factor(name: &str) -> Option<f64> {
    compound_profile(name).map(|p| p.pace_factor)
}

// ── D-04 temperature factors and D-07 windows ──────────────────────────────

/// D-04 factor above 40 °C.
pub const TEMP_FACTOR_ABOVE_40: f64 = 1.30;
/// D-04 threshold "very hot", Celsius.
pub const TEMP_HOT_EXTREME_C: f64 = 40.0;
/// D-04 factor above 35 °C.
pub const TEMP_FACTOR_ABOVE_35: f64 = 1.15;
/// D-04 threshold "hot", Celsius.
pub const TEMP_HOT_C: f64 = 35.0;
/// D-04 factor below 10 °C.
pub const TEMP_FACTOR_BELOW_10: f64 = 0.75;
/// D-04 threshold "very cold", Celsius.
pub const TEMP_COLD_EXTREME_C: f64 = 10.0;
/// D-04 factor below 15 °C.
pub const TEMP_FACTOR_BELOW_15: f64 = 0.85;
/// D-04 threshold "cold", Celsius.
pub const TEMP_COLD_C: f64 = 15.0;
/// D-04 neutral factor.
pub const TEMP_FACTOR_NEUTRAL: f64 = 1.0;

/// D-04 track temperature factor (thresholds checked in the frozen order
/// >40, >35, <10, <15 — see types.ts `TEMP_FACTORS`).
pub fn temp_factor(track_temp_c: f64) -> f64 {
    if track_temp_c > TEMP_HOT_EXTREME_C {
        TEMP_FACTOR_ABOVE_40
    } else if track_temp_c > TEMP_HOT_C {
        TEMP_FACTOR_ABOVE_35
    } else if track_temp_c < TEMP_COLD_EXTREME_C {
        TEMP_FACTOR_BELOW_10
    } else if track_temp_c < TEMP_COLD_C {
        TEMP_FACTOR_BELOW_15
    } else {
        TEMP_FACTOR_NEUTRAL
    }
}

/// D-07 optimal-window lower bound in laps for Soft.
pub const TEMP_WINDOW_SOFT: (u32, u32) = (2, 3);
/// D-07 window for Medium.
pub const TEMP_WINDOW_MEDIUM: (u32, u32) = (2, 4);
/// D-07 window for Hard.
pub const TEMP_WINDOW_HARD: (u32, u32) = (2, 5);
/// D-07 window for Intermediate (v1 "others (2,3)").
pub const TEMP_WINDOW_INTERMEDIATE: (u32, u32) = (2, 3);
/// D-07 window for Wet ("others").
pub const TEMP_WINDOW_WET: (u32, u32) = (2, 3);

/// D-07 temperature status window `(low, high)` in laps by canonical name;
/// unknown names take the "others (2,3)" window.
pub fn temp_window(name: &str) -> (u32, u32) {
    match name {
        "Soft" => TEMP_WINDOW_SOFT,
        "Medium" => TEMP_WINDOW_MEDIUM,
        "Hard" => TEMP_WINDOW_HARD,
        "Inter" => TEMP_WINDOW_INTERMEDIATE,
        _ => TEMP_WINDOW_WET,
    }
}

// ── Vendor-name normalisation (compounds.py `_normalise_compound`) ─────────

/// Maps vendor-specific compound names to the canonical catalogue.
/// Returns `"Unknown"` when nothing matches. Ported 1:1 from the v1 donor,
/// including its check order; note the v1 comment mentions "C5" but the v1
/// code has no rule for it, so `"C5"` normalises to `"Unknown"` (behaviour
/// wins over comment).
pub fn normalize_compound_name(raw: Option<&str>) -> &'static str {
    let Some(s) = raw else {
        return "Unknown";
    };
    let s = s.trim().to_lowercase();
    if s.is_empty() {
        return "Unknown";
    }
    if s.starts_with('s')
        || s.contains("soft")
        || s.contains("supersoft")
        || s.contains("hypersoft")
        || s.contains("ultrasoft")
    {
        return "Soft";
    }
    if s.starts_with('m') || s.contains("medium") {
        return "Medium";
    }
    if s.starts_with('h') || s.contains("hard") {
        return "Hard";
    }
    if s.contains("inter") {
        return "Inter";
    }
    if s.contains("wet") || s.contains("full wet") {
        return "Wet";
    }
    "Unknown"
}

/// Raw compound string of a lap, normalised (donor key `compound_front`).
pub fn lap_compound(lap: &LapRecord) -> &'static str {
    normalize_compound_name(lap.compound.as_deref())
}

// ── Weather condition helper (compounds.py `_is_wet`) ──────────────────────

/// Rain intensity at/above which the track counts as wet.
pub const RAIN_INTENSITY_WET_THRESHOLD: f64 = 0.1;
/// Weather states that force a WET compound.
pub const WET_STATE_TOKENS: [&str; 3] = ["WET", "RAIN", "DRIZZLE"];

/// True when the stint must run a WET compound (donor `_is_wet`):
/// the state token matches or the rain intensity exceeds the threshold.
pub fn is_wet_condition(weather_state: Option<&str>, rain_intensity: f64) -> bool {
    match weather_state {
        None => rain_intensity > RAIN_INTENSITY_WET_THRESHOLD,
        Some(state) => {
            WET_STATE_TOKENS.contains(&state.to_uppercase().as_str())
                || rain_intensity > RAIN_INTENSITY_WET_THRESHOLD
        }
    }
}

/// Candidate compounds for a dry stint, in scoring order (stable ties).
pub const DRY_CANDIDATES: [&str; 3] = ["Soft", "Medium", "Hard"];
/// Candidate compounds for a wet stint (Wet preferred over Inter for heavy
/// rain; both are options, matching the donor order).
pub const WET_CANDIDATES: [&str; 2] = ["Wet", "Inter"];

// ── Stint arithmetic (compounds.py `_expected_stint_length`) ───────────────

/// Stint lengths in laps for a pit plan: boundaries [0] + sorted pit laps +
/// [total], each stint the distance between neighbours. No pits -> one stint
/// of `total_laps`.
pub fn expected_stint_length(pit_laps_relative: &[u32], total_laps: u32) -> Vec<u32> {
    if pit_laps_relative.is_empty() {
        return vec![total_laps];
    }
    let mut boundaries: Vec<u32> = pit_laps_relative.to_vec();
    boundaries.sort_unstable();
    let mut all: Vec<u32> = Vec::with_capacity(boundaries.len() + 2);
    all.push(0);
    all.extend(boundaries);
    all.push(total_laps);
    (0..all.len() - 1).map(|i| all[i + 1] - all[i]).collect()
}

// ── History aggregates (compounds.py `_avg_pace_for_compound` et al.) ──────

/// Fraction-to-percent conversion for wear deltas (v1 stored percent points).
pub const WEAR_FRACTION_TO_PERCENT: f64 = 100.0;
/// FL wheel index used by the v1 wear-rate aggregate.
pub const WEAR_WHEEL_INDEX_FL: usize = 0;

/// Mean lap time of the clean laps driven on this exact compound
/// (valid, non-pit laps); `None` without samples.
pub fn avg_pace_for_compound(laps: &[LapRecord], compound: &str) -> Option<f64> {
    let samples: Vec<f64> = laps
        .iter()
        .filter(|l| lap_compound(l) == compound && l.valid && !l.is_pit_in_lap && !l.is_pit_out_lap)
        .filter_map(lap_time)
        .collect();
    if samples.is_empty() {
        return None;
    }
    Some(samples.iter().sum::<f64>() / samples.len() as f64)
}

/// Mean %-points of tyre wear consumed per lap on this compound, read from
/// the FL-wheel start/end pair; `None` without valid measurements.
/// Lower is better (lasts longer before the cliff).
///
/// The v2 record stores tread *fraction remaining* (1.0 = new, D-10), so a
/// valid measurement has `start > end` and the consumed delta is
/// `(start - end) * 100`. The v1 donor stored wear-percent-used and compared
/// `end > start` — the net behaviour (mean %-points worn per lap) is
/// identical.
pub fn avg_wear_rate_for_compound(laps: &[LapRecord], compound: &str) -> Option<f64> {
    let mut deltas: Vec<f64> = Vec::new();
    for lap in laps {
        if lap_compound(lap) != compound {
            continue;
        }
        let (Some(start), Some(end)) = (lap.wear_start_fl, lap.wear_end_fl) else {
            continue;
        };
        if start > end {
            deltas.push((start - end) * WEAR_FRACTION_TO_PERCENT);
        }
    }
    if deltas.is_empty() {
        return None;
    }
    Some(deltas.iter().sum::<f64>() / deltas.len() as f64)
}

// ── Scoring constants (compounds.py `recommend_compound`) ──────────────────

/// Window score when the stint length fits the compound window.
pub const WINDOW_SCORE_MATCH: f64 = 0.0;
/// Window score when the compound is too hard for the stint (slow).
pub const WINDOW_SCORE_OVERBUILT: f64 = 0.3;
/// Window score when the compound is too soft (will cliff).
pub const WINDOW_SCORE_TOO_SOFT: f64 = 0.6;
/// Pace score per second of delta vs the dataset median.
pub const PACE_SCORE_PER_SECOND: f64 = 0.5;
/// Pace score cap.
pub const PACE_SCORE_CAP: f64 = 2.0;
/// Pace score when the dataset has no pace history at all.
pub const PACE_SCORE_NO_PACE_DATA: f64 = 0.5;
/// Pace score when this compound has no laps of its own.
pub const PACE_SCORE_NO_COMPOUND_DATA: f64 = 0.4;
/// Wear score per %-point of wear per lap (10%/lap -> 0.5).
pub const WEAR_SCORE_PER_PERCENT: f64 = 0.05;
/// Wear score cap (reached at 20%/lap).
pub const WEAR_SCORE_CAP: f64 = 1.0;
/// Wear score when no wear history exists.
pub const WEAR_SCORE_NO_HISTORY: f64 = 0.3;
/// Extra score for Soft on a very hot track.
pub const SOFT_HOT_TRACK_PENALTY: f64 = 0.4;
/// Extra score for Hard on a cold track.
pub const HARD_COLD_TRACK_PENALTY: f64 = 0.2;

/// Rounds to `decimals` places (display rounding; halves go away from zero,
/// the Python donor's banker rounding only differs on exact half values).
pub(crate) fn round_to(value: f64, decimals: i32) -> f64 {
    let factor = 10_f64.powi(decimals);
    (value * factor).round() / factor
}

/// One alternative in a recommendation, lowest score first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompoundAlternative {
    /// Canonical compound name.
    pub compound: &'static str,
    /// Wet/dry family.
    pub compound_type: CompoundType,
    /// Total score, lower is better, rounded to 3 decimals.
    pub score: f64,
}

/// Recommendation for a single stint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompoundRecommendation {
    /// Best compound (canonical name).
    pub compound: &'static str,
    /// Wet/dry family of the best compound.
    pub compound_type: CompoundType,
    /// Its total score, lower is better.
    pub score: f64,
    /// Human-readable reasoning (v1 wording).
    pub reasoning: String,
    /// All candidates sorted by score (the best is also alternatives[0]).
    pub alternatives: Vec<CompoundAlternative>,
}

/// Recommend the best compound for one stint given conditions and stint
/// length (donor `recommend_compound`, scoring order and constants intact).
pub fn recommend_compound(
    laps_history: &[LapRecord],
    weather_state: Option<&str>,
    rain_intensity: f64,
    track_temp_c: Option<f64>,
    stint_length_laps: u32,
) -> CompoundRecommendation {
    let wet = is_wet_condition(weather_state, rain_intensity);
    let candidates: &[&str] = if wet {
        &WET_CANDIDATES
    } else {
        &DRY_CANDIDATES
    };

    // Median pace of all clean laps in the dataset (valid, non-pit).
    let all_paces: Vec<f64> = laps_history
        .iter()
        .filter(|l| l.valid && !l.is_pit_in_lap && !l.is_pit_out_lap)
        .filter_map(lap_time)
        .collect();

    let mut scored: Vec<(&'static str, f64, String)> = Vec::new();
    for &c in candidates {
        let profile = compound_profile(c).unwrap_or(&MEDIUM_PROFILE);
        let stint = stint_length_laps as f64;

        // Window score: how well the compound's stint window matches.
        let (window_score, window_reason) =
            if stint >= profile.short_stint as f64 && stint <= profile.long_stint as f64 {
                (
                    WINDOW_SCORE_MATCH,
                    format!("stint length {stint_length_laps} within {c} window"),
                )
            } else if stint < profile.short_stint as f64 {
                (
                    WINDOW_SCORE_OVERBUILT,
                    format!("{c} overbuilt for {stint_length_laps}-lap stint"),
                )
            } else {
                (
                    WINDOW_SCORE_TOO_SOFT,
                    format!("{c} will degrade over {stint_length_laps}-lap stint"),
                )
            };

        // Pace score vs the dataset median.
        let pace = avg_pace_for_compound(laps_history, c);
        let (pace_score, pace_reason) = if let Some(pace) = pace {
            if !all_paces.is_empty() {
                let median_pace = median(&all_paces);
                let delta = (pace - median_pace).abs();
                (
                    (delta * PACE_SCORE_PER_SECOND).min(PACE_SCORE_CAP),
                    format!("historical pace {pace:.2}s vs median {median_pace:.2}s"),
                )
            } else {
                (PACE_SCORE_NO_PACE_DATA, "no pace history".to_string())
            }
        } else {
            (
                PACE_SCORE_NO_COMPOUND_DATA,
                "no historical data for this compound".to_string(),
            )
        };

        // Wear score: lower wear rate is better for long stints.
        let wear = avg_wear_rate_for_compound(laps_history, c);
        let (wear_score, wear_reason) = if let Some(wear) = wear {
            (
                (wear * WEAR_SCORE_PER_PERCENT).min(WEAR_SCORE_CAP),
                format!("avg wear {wear:.1}%/lap"),
            )
        } else {
            (WEAR_SCORE_NO_HISTORY, "no wear history".to_string())
        };

        // Track-temp adjustment: very hot hurts Soft, cold hurts Hard.
        let mut temp_penalty = 0.0;
        if track_temp_c.is_some() && !wet {
            let temp = track_temp_c.unwrap_or(f64::NAN);
            if temp > TEMP_HOT_EXTREME_C && c == "Soft" {
                temp_penalty = SOFT_HOT_TRACK_PENALTY;
            } else if temp < TEMP_COLD_C && c == "Hard" {
                temp_penalty = HARD_COLD_TRACK_PENALTY;
            }
        }

        let total = window_score + pace_score + wear_score + temp_penalty;
        let mut reason = format!("{c}: {window_reason}; {pace_reason}; {wear_reason}");
        // v1 quirk kept: the suffix says "hot-track" even for the cold-Hard case.
        if temp_penalty > 0.0 {
            reason.push_str(&format!("; hot-track penalty for {c}"));
        }
        scored.push((c, total, reason));
    }

    // Stable ascending sort: ties keep the candidate order (Python parity).
    scored.sort_by(|a, b| a.1.total_cmp(&b.1));
    let best = scored.first();
    let Some((best_name, best_score, best_reason)) = best else {
        // Unreachable with the fixed candidate lists, kept total-free.
        return CompoundRecommendation {
            compound: "Medium",
            compound_type: CompoundType::Dry,
            score: 0.0,
            reasoning: String::new(),
            alternatives: Vec::new(),
        };
    };
    CompoundRecommendation {
        compound: best_name,
        compound_type: compound_profile(best_name).map_or(CompoundType::Dry, |p| p.compound_type),
        score: round_to(*best_score, 3),
        reasoning: best_reason.clone(),
        alternatives: scored
            .iter()
            .map(|(c, s, _)| CompoundAlternative {
                compound: c,
                compound_type: compound_profile(c).map_or(CompoundType::Dry, |p| p.compound_type),
                score: round_to(*s, 3),
            })
            .collect(),
    }
}

/// Weather input for one stint of a plan (v1 `{weather_state, rain_intensity}`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StintWeather {
    /// Weather state token (e.g. "DRY"/"WET"); `None` = unknown.
    pub weather_state: Option<String>,
    /// Rain intensity 0.0-1.0.
    pub rain_intensity: f64,
}

/// Compound plan for one stint (v1 `plan_compounds` row).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StintCompoundPlan {
    /// 1-based stint index.
    pub stint: u32,
    /// Stint length in laps.
    pub laps: u32,
    /// Recommended compound (canonical name).
    pub compound: &'static str,
    /// Wet/dry family.
    pub compound_type: CompoundType,
    /// Weather state the stint was planned against.
    pub weather: String,
    /// Rain intensity the stint was planned against.
    pub rain_intensity: f64,
    /// Human-readable reasoning.
    pub reasoning: String,
    /// Scored alternatives.
    pub alternatives: Vec<CompoundAlternative>,
}

/// Recommended compound per stint of a pit plan (donor `plan_compounds`).
/// Without per-stint weather, every stint uses the last known weather from
/// the history (or DRY when there is no history).
pub fn plan_compounds(
    pit_laps_relative: &[u32],
    total_laps: u32,
    laps_history: &[LapRecord],
    weather_per_stint: Option<&[StintWeather]>,
    track_temp_c: Option<f64>,
) -> Vec<StintCompoundPlan> {
    let stint_lengths = expected_stint_length(pit_laps_relative, total_laps);
    let mut results: Vec<StintCompoundPlan> = Vec::new();
    for (i, &length) in stint_lengths.iter().enumerate() {
        let supplied = weather_per_stint.and_then(|w| w.get(i));
        let (weather, rain) = match supplied {
            Some(ws) => (
                ws.weather_state
                    .clone()
                    .unwrap_or_else(|| "DRY".to_string()),
                ws.rain_intensity,
            ),
            None => {
                // Soft fallback: last known weather from the history.
                let last = laps_history.last();
                match last {
                    Some(lap) => (
                        lap.weather_state
                            .clone()
                            .filter(|w| !w.is_empty())
                            .unwrap_or_else(|| "DRY".to_string()),
                        lap.rain_intensity.unwrap_or(0.0),
                    ),
                    None => ("DRY".to_string(), 0.0),
                }
            }
        };
        let rec = recommend_compound(laps_history, Some(&weather), rain, track_temp_c, length);
        results.push(StintCompoundPlan {
            stint: i as u32 + 1,
            laps: length,
            compound: rec.compound,
            compound_type: rec.compound_type,
            weather,
            rain_intensity: rain,
            reasoning: rec.reasoning,
            alternatives: rec.alternatives,
        });
    }
    results
}

// ── Car classes (classes.py, ported 1:1) ───────────────────────────────────

/// Known car-to-class mapping for LMU, in v1 insertion order
/// (first substring match wins in `detect_class`).
pub const CAR_CLASSES: &[(&str, &str)] = &[
    // ── Hypercar / GTP ──
    ("Ferrari 499P", "Hypercar"),
    ("Ferrari 499P LMH", "Hypercar"),
    ("Toyota GR010", "Hypercar"),
    ("Toyota GR010 Hybrid", "Hypercar"),
    ("Porsche 963", "Hypercar"),
    ("Cadillac V-Series.R", "Hypercar"),
    ("Cadillac V-LMDh", "Hypercar"),
    ("BMW M Hybrid V8", "Hypercar"),
    ("Peugeot 9X8", "Hypercar"),
    ("Alpine A424", "Hypercar"),
    ("Lamborghini SC63", "Hypercar"),
    ("Aston Martin Valkyrie", "Hypercar"),
    ("Acura ARX-06", "Hypercar"),
    ("Vanwall Vandervell 680", "Hypercar"),
    ("Glickenhaus 007", "Hypercar"),
    ("Isotta Fraschini Tipo 6", "Hypercar"),
    ("Dallara LMP1", "Hypercar"),
    ("Rebellion R13", "Hypercar"),
    ("Audi R18", "Hypercar"),
    ("Toyota TS050", "Hypercar"),
    ("Porsche 919", "Hypercar"),
    // ── LMP2 ──
    ("Oreca 07", "LMP2"),
    ("Ligier JS P217", "LMP2"),
    ("Aurus 01", "LMP2"),
    ("Riley Mk30", "LMP2"),
    ("Dallara P217", "LMP2"),
    ("Oreca 05", "LMP2"),
    ("Ligier JS P2", "LMP2"),
    ("Gibson", "LMP2"),
    // ── GT3 ──
    ("Ferrari 296 GT3", "GT3"),
    ("Porsche 911 GT3 R", "GT3"),
    ("Porsche 992 GT3 R", "GT3"),
    ("Lamborghini Huracan GT3", "GT3"),
    ("Lamborghini Huracán GT3", "GT3"),
    ("Lamborghini Huracan ST", "GT3"),
    ("Mercedes AMG GT3", "GT3"),
    ("Mercedes-AMG GT3", "GT3"),
    ("BMW M4 GT3", "GT3"),
    ("McLaren 720S GT3", "GT3"),
    ("Aston Martin Vantage GT3", "GT3"),
    ("Audi R8 LMS GT3", "GT3"),
    ("Audi R8 LMS Evo GT3", "GT3"),
    ("Audi R8 LMS GT2", "GT3"),
    ("Ford Mustang GT3", "GT3"),
    ("Corvette Z06 GT3", "GT3"),
    ("Corvette C8 GT3", "GT3"),
    ("Lexus RC F GT3", "GT3"),
    ("Acura NSX GT3", "GT3"),
    ("Nissan GT-R NISMO GT3", "GT3"),
    ("Honda NSX GT3", "GT3"),
    ("Porsche 911 GT3", "GT3"),
    ("Ferrari 488 GT3", "GT3"),
];

/// Default class for unknown cars — GT3 is the most populous class in LMU.
pub const DEFAULT_CAR_CLASS: &str = "GT3";

/// Strategy parameters per class (v1 `CLASS_PARAMS`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ClassParams {
    /// Average fuel burn, litres per lap.
    pub fuel_consumption_l_per_lap: f64,
    /// Time lost per pit stop, seconds.
    pub pit_loss_seconds: f64,
    /// Soft-compound wear rate, tread fraction per lap (class scaling base).
    pub soft_tyre_wear_rate: f64,
    /// Average race speed, km/h (traffic heuristic input).
    pub avg_speed_kmh: f64,
    /// UI display name.
    pub display_name: &'static str,
    /// UI accent colour.
    pub color: &'static str,
    /// UI accent background.
    pub color_bg: &'static str,
    /// UI badge CSS class.
    pub badge_class: &'static str,
}

/// Hypercar parameters (v1 verbatim).
pub const HYPERCAR_PARAMS: ClassParams = ClassParams {
    fuel_consumption_l_per_lap: 4.5,
    pit_loss_seconds: 35.0,
    soft_tyre_wear_rate: 0.08,
    avg_speed_kmh: 220.0,
    display_name: "Hypercar",
    color: "#ff6b6b",
    color_bg: "rgba(255,107,107,0.15)",
    badge_class: "badge-hypercar",
};
/// LMP2 parameters (v1 verbatim).
pub const LMP2_PARAMS: ClassParams = ClassParams {
    fuel_consumption_l_per_lap: 3.2,
    pit_loss_seconds: 32.0,
    soft_tyre_wear_rate: 0.065,
    avg_speed_kmh: 195.0,
    display_name: "LMP2",
    color: "#4a9eff",
    color_bg: "rgba(74,158,255,0.15)",
    badge_class: "badge-lmp2",
};
/// GT3 parameters (v1 verbatim); also the fallback for unknown classes.
pub const GT3_PARAMS: ClassParams = ClassParams {
    fuel_consumption_l_per_lap: 2.8,
    pit_loss_seconds: 28.0,
    soft_tyre_wear_rate: 0.055,
    avg_speed_kmh: 170.0,
    display_name: "GT3",
    color: "#2ea043",
    color_bg: "rgba(46,160,67,0.15)",
    badge_class: "badge-gt3",
};

/// Class parameters by name, falling back to the GT3 defaults
/// (v1 `get_class_params`).
pub fn class_params(car_class: &str) -> &'static ClassParams {
    match car_class {
        "Hypercar" => &HYPERCAR_PARAMS,
        "LMP2" => &LMP2_PARAMS,
        _ => &GT3_PARAMS,
    }
}

/// Detects the class of a car from its name via case-insensitive substring
/// matching over `CAR_CLASSES` in order; unknown cars default to GT3
/// (v1 `detect_class`).
pub fn detect_class(car_name: Option<&str>) -> &'static str {
    let Some(name) = car_name else {
        return DEFAULT_CAR_CLASS;
    };
    let name_lower = name.to_lowercase();
    for (known, class) in CAR_CLASSES {
        if name_lower.contains(&known.to_lowercase()) {
            // Const slice values are 'static class tokens.
            return match *class {
                "Hypercar" => "Hypercar",
                "LMP2" => "LMP2",
                _ => "GT3",
            };
        }
    }
    DEFAULT_CAR_CLASS
}

/// Display rank for class ordering: Hypercar 0, LMP2 1, GT3 2, else 99
/// (v1 `get_available_classes` sort key).
pub fn class_display_rank(car_class: &str) -> u8 {
    match car_class {
        "Hypercar" => 0,
        "LMP2" => 1,
        "GT3" => 2,
        _ => 99,
    }
}

/// Sorted list of unique car classes present in the laps
/// (v1 `get_available_classes`).
pub fn available_classes(laps: &[LapRecord]) -> Vec<&'static str> {
    let mut classes: Vec<&'static str> = Vec::new();
    for lap in laps {
        let class = detect_class(Some(lap.car.as_str()));
        if !classes.contains(&class) {
            classes.push(class);
        }
    }
    classes.sort_by_key(|c| class_display_rank(c));
    classes
}

/// Compound wear rate scaled into a car class: the class rate is defined for
/// Soft, so other compounds scale by their D-03 ratio against Soft
/// ("wear deltas per compound within class").
pub fn class_compound_wear_rate(car_class: &str, compound: &str) -> f64 {
    let class_soft = class_params(car_class).soft_tyre_wear_rate;
    class_soft * (base_wear_rate(compound) / WEAR_RATE_SOFT)
}

// ── Cross-class traffic factors (classes.py) ───────────────────────────────

/// Baseline traffic penalty, seconds per lap, keyed (faster class, slower
/// class); same-class racing costs nothing.
pub const TRAFFIC_BASE_PENALTIES: &[((&str, &str), f64)] = &[
    (("Hypercar", "GT3"), 2.0),
    (("Hypercar", "LMP2"), 0.5),
    (("LMP2", "GT3"), 1.0),
    (("Hypercar", "Hypercar"), 0.0),
    (("LMP2", "LMP2"), 0.0),
    (("GT3", "GT3"), 0.0),
];

/// Density scaling factor applied to the base penalty.
pub const TRAFFIC_DENSITY_FACTOR: f64 = 1.5;
/// Hard cap of the estimated traffic penalty, seconds.
pub const TRAFFIC_PENALTY_CAP_S: f64 = 5.0;
/// Default track length for the speed-difference heuristic, km.
pub const DEFAULT_TRACK_LENGTH_KM: f64 = 5.0;
/// Default traffic density (0 none .. 1 heavy).
pub const DEFAULT_TRAFFIC_DENSITY: f64 = 0.5;
/// Floor for the speed difference in the heuristic denominator, km/h.
pub const SPEED_DIFF_FLOOR_KMH: f64 = 1.0;

/// Estimated lap-time penalty from slower-class traffic with default track
/// length and density (v1 `estimate_traffic_penalty` defaults).
pub fn estimate_traffic_penalty(own_class: &str, traffic_class: &str) -> f64 {
    estimate_traffic_penalty_with(
        own_class,
        traffic_class,
        DEFAULT_TRACK_LENGTH_KM,
        DEFAULT_TRAFFIC_DENSITY,
    )
}

/// Estimated lap-time penalty (seconds) caused by traffic from a slower
/// class: baseline table first (either ordering), else a speed-difference
/// heuristic; result capped at `TRAFFIC_PENALTY_CAP_S` and rounded to 2
/// decimals.
pub fn estimate_traffic_penalty_with(
    own_class: &str,
    traffic_class: &str,
    track_length_km: f64,
    traffic_density: f64,
) -> f64 {
    if own_class == traffic_class {
        return 0.0;
    }
    let base = TRAFFIC_BASE_PENALTIES
        .iter()
        .find(|(pair, _)| pair.0 == own_class && pair.1 == traffic_class)
        .or_else(|| {
            TRAFFIC_BASE_PENALTIES
                .iter()
                .find(|(pair, _)| pair.0 == traffic_class && pair.1 == own_class)
        })
        .map(|(_, penalty)| *penalty);
    let base = match base {
        Some(b) => b,
        None => {
            // Speed-difference fallback over the class parameter table.
            let own_speed = class_params(own_class).avg_speed_kmh;
            let traffic_speed = class_params(traffic_class).avg_speed_kmh;
            let diff = own_speed - traffic_speed;
            if diff <= 0.0 {
                return 0.0;
            }
            (track_length_km / diff.max(SPEED_DIFF_FLOOR_KMH)) * 2.0
        }
    };
    round_to(
        (base * traffic_density * TRAFFIC_DENSITY_FACTOR).min(TRAFFIC_PENALTY_CAP_S),
        2,
    )
}

/// Lap time adjusted upward by the summed traffic penalties of every slower
/// class present (v1 `compute_traffic_adjusted_pace`, default track length).
pub fn compute_traffic_adjusted_pace(
    lap_time_s: f64,
    own_class: &str,
    slower_classes_present: &[&str],
    traffic_density: f64,
) -> f64 {
    compute_traffic_adjusted_pace_with(
        lap_time_s,
        own_class,
        slower_classes_present,
        traffic_density,
        DEFAULT_TRACK_LENGTH_KM,
    )
}

/// `compute_traffic_adjusted_pace` with an explicit track length.
pub fn compute_traffic_adjusted_pace_with(
    lap_time_s: f64,
    own_class: &str,
    slower_classes_present: &[&str],
    traffic_density: f64,
    track_length_km: f64,
) -> f64 {
    let mut penalty = 0.0;
    for tc in slower_classes_present {
        penalty += estimate_traffic_penalty_with(own_class, tc, track_length_km, traffic_density);
    }
    lap_time_s + penalty
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::sectors::SectorTimes;

    /// A valid, non-pit lap on `compound` with an optional wear pair.
    fn history_lap(
        compound: &str,
        t: f64,
        wear_start: Option<f64>,
        wear_end: Option<f64>,
    ) -> LapRecord {
        LapRecord {
            lap_time_s: Some(t),
            valid: true,
            compound: Some(compound.to_string()),
            wear_start_fl: wear_start,
            wear_end_fl: wear_end,
            sector_times: SectorTimes::default(),
            ..LapRecord::default()
        }
    }

    #[test]
    fn normalizer_maps_vendor_names() {
        assert_eq!(normalize_compound_name(None), "Unknown");
        assert_eq!(normalize_compound_name(Some("")), "Unknown");
        assert_eq!(normalize_compound_name(Some("Soft")), "Soft");
        assert_eq!(normalize_compound_name(Some(" s ")), "Soft");
        assert_eq!(normalize_compound_name(Some("supersoft")), "Soft");
        assert_eq!(normalize_compound_name(Some("C5")), "Unknown"); // v1 behaviour
        assert_eq!(normalize_compound_name(Some("medium")), "Medium");
        assert_eq!(normalize_compound_name(Some("HARD")), "Hard");
        assert_eq!(normalize_compound_name(Some(" inter ")), "Inter");
        assert_eq!(normalize_compound_name(Some("Full Wet")), "Wet");
        // The v1 normaliser has no rule for "rain" (that is a weather state,
        // not a compound name).
        assert_eq!(normalize_compound_name(Some("rain tyre")), "Unknown");
        assert_eq!(normalize_compound_name(Some("grooved")), "Unknown");
    }

    #[test]
    fn grip_order_matches_pace_factors() {
        for pair in GRIP_ORDER.windows(2) {
            let a = pace_factor(pair[0]).expect("catalogue name");
            let b = pace_factor(pair[1]).expect("catalogue name");
            assert!(a < b, "{} should be quicker than {}", pair[0], pair[1]);
        }
        assert_eq!(grip_rank("Soft"), Some(0));
        assert_eq!(grip_rank("Wet"), Some(4));
        assert_eq!(grip_rank("Unknown"), None);
        assert_eq!(canonical_compound("Inter"), Some(Compound::Intermediate));
        assert_eq!(canonical_compound("Nope"), None);
    }

    #[test]
    fn d04_temp_factors_follow_frozen_thresholds() {
        assert!((temp_factor(41.0) - 1.30).abs() < 1e-12);
        assert!((temp_factor(36.0) - 1.15).abs() < 1e-12);
        assert!((temp_factor(9.0) - 0.75).abs() < 1e-12);
        assert!((temp_factor(12.0) - 0.85).abs() < 1e-12);
        assert!((temp_factor(25.0) - 1.0).abs() < 1e-12);
        // Boundary values are strict inequalities: 40 and 35 are "not above".
        assert!((temp_factor(40.0) - 1.15).abs() < 1e-12);
        assert!((temp_factor(15.0) - 1.0).abs() < 1e-12);
        assert_eq!(temp_window("Medium"), (2, 4));
        assert_eq!(temp_window("Inter"), (2, 3));
        assert_eq!(base_wear_rate("Mystery"), WEAR_RATE_MEDIUM); // D-03 unknown
    }

    #[test]
    fn recommend_defaults_to_medium_without_history() {
        let rec = recommend_compound(&[], Some("DRY"), 0.0, Some(25.0), 15);
        assert_eq!(rec.compound, "Medium");
        assert!((rec.score - 0.7).abs() < 1e-9, "score = {}", rec.score);
        let names: Vec<&str> = rec.alternatives.iter().map(|a| a.compound).collect();
        assert_eq!(names, vec!["Medium", "Hard", "Soft"]);
        assert!((rec.alternatives[1].score - 1.0).abs() < 1e-9); // Hard overbuilt
        assert!((rec.alternatives[2].score - 1.3).abs() < 1e-9); // Soft too soft
        assert!(rec.reasoning.contains("within Medium window"));
    }

    #[test]
    fn wet_candidates_prefer_wet_on_ties() {
        let rec = recommend_compound(&[], None, 0.5, Some(25.0), 15);
        assert_eq!(rec.compound, "Wet");
        assert_eq!(rec.compound_type, CompoundType::Wet);
        assert_eq!(rec.alternatives.len(), 2);
        assert_eq!(rec.alternatives[1].compound, "Inter");
        assert!((rec.alternatives[0].score - rec.alternatives[1].score).abs() < 1e-9);
    }

    #[test]
    fn history_pace_and_wear_change_the_ranking() {
        let mut laps: Vec<LapRecord> = Vec::new();
        for _ in 0..6 {
            laps.push(history_lap("Soft", 100.0, Some(1.00), Some(0.99)));
        }
        let rec = recommend_compound(&laps, Some("DRY"), 0.0, Some(25.0), 15);
        // Soft: window 0.6 + pace 0.0 + wear 0.05 = 0.65 beats Medium 0.7.
        assert_eq!(rec.compound, "Soft");
        assert!((rec.score - 0.65).abs() < 1e-9, "score = {}", rec.score);
        assert!(rec
            .reasoning
            .contains("historical pace 100.00s vs median 100.00s"));
        assert!(rec.reasoning.contains("avg wear 1.0%/lap"));
    }

    #[test]
    fn pace_score_is_capped_at_two_seconds() {
        let mut laps: Vec<LapRecord> = Vec::new();
        for _ in 0..6 {
            laps.push(history_lap("Soft", 100.0, None, None));
        }
        for _ in 0..6 {
            laps.push(history_lap("Hard", 112.0, None, None));
        }
        let rec = recommend_compound(&laps, Some("DRY"), 0.0, Some(25.0), 15);
        // Median pace 106 s: both Soft and Hard sit 6 s off -> capped 2.0.
        let hard = rec
            .alternatives
            .iter()
            .find(|a| a.compound == "Hard")
            .expect("Hard is a candidate");
        assert!(
            (hard.score - 2.6).abs() < 1e-9,
            "Hard score = {}",
            hard.score
        ); // 0.3 + 2.0 + 0.3
    }

    #[test]
    fn wear_score_clamps_at_one() {
        let mut laps: Vec<LapRecord> = Vec::new();
        for _ in 0..4 {
            laps.push(history_lap("Soft", 100.0, Some(1.0), Some(0.75))); // 25 %/lap
        }
        let rec = recommend_compound(&laps, Some("DRY"), 0.0, Some(25.0), 5);
        // Soft: window 0 + pace 0 + wear 1.0 (clamped) = 1.0;
        // Medium: 0.3 overbuilt + 0.4 pace + 0.3 wear = 1.0 -> stable tie keeps Soft.
        assert_eq!(rec.compound, "Soft");
        assert!((rec.score - 1.0).abs() < 1e-9);
        assert!(rec.reasoning.contains("avg wear 25.0%/lap"));
    }

    #[test]
    fn hot_track_penalises_soft_and_cold_penalises_hard() {
        // Stint of 5 laps: Soft fits its window at 25 C and wins.
        let mild = recommend_compound(&[], Some("DRY"), 0.0, Some(25.0), 5);
        assert_eq!(mild.compound, "Soft");
        // At 45 C the Soft penalty (+0.4) hands the win to Medium.
        let hot = recommend_compound(&[], Some("DRY"), 0.0, Some(45.0), 5);
        assert_eq!(hot.compound, "Medium");
        assert!((hot.score - 1.0).abs() < 1e-9, "score = {}", hot.score);
        assert!(!hot.reasoning.contains("hot-track")); // best is unpenalised

        // Long cold stint: Hard fits its window and wins with the +0.2 penalty.
        let cold = recommend_compound(&[], Some("DRY"), 0.0, Some(12.0), 25);
        assert_eq!(cold.compound, "Hard");
        // Hard total: window 0 + pace 0.4 + wear 0.3 + penalty 0.2 = 0.9.
        assert!((cold.score - 0.9).abs() < 1e-9, "score = {}", cold.score);
        // v1 quirk: the suffix literally says "hot-track" for the cold case too.
        assert!(cold.reasoning.contains("hot-track penalty for Hard"));
    }

    #[test]
    fn stint_lengths_from_pit_plan() {
        assert_eq!(expected_stint_length(&[], 45), vec![45]);
        assert_eq!(expected_stint_length(&[20], 45), vec![20, 25]);
        assert_eq!(expected_stint_length(&[25, 10], 45), vec![10, 15, 20]);
    }

    #[test]
    fn plan_compounds_falls_back_to_last_known_weather() {
        let mut last = history_lap("Medium", 100.0, None, None);
        last.weather_state = Some("WET".to_string());
        last.rain_intensity = Some(0.5);
        let plans = plan_compounds(&[20], 45, &[last], None, Some(25.0));
        assert_eq!(plans.len(), 2);
        assert_eq!(plans[0].stint, 1);
        assert_eq!(plans[0].laps, 20);
        assert_eq!(plans[0].weather, "WET");
        assert!((plans[0].rain_intensity - 0.5).abs() < 1e-9);
        assert_eq!(plans[0].compound, "Wet");
        assert_eq!(plans[1].stint, 2);
        assert_eq!(plans[1].laps, 25);
    }

    #[test]
    fn plan_compounds_without_history_defaults_dry() {
        let plans = plan_compounds(&[], 30, &[], None, None);
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].laps, 30);
        assert_eq!(plans[0].weather, "DRY");
        // 30 laps: only Hard fits its window (18..40); Soft and Medium will
        // both be scored as degrading.
        assert_eq!(plans[0].compound, "Hard");
    }

    #[test]
    fn detect_class_fuzzy_matches_and_defaults_gt3() {
        assert_eq!(detect_class(Some("Ferrari 499P Pro")), "Hypercar");
        assert_eq!(detect_class(Some("porsche 963 (team)")), "Hypercar");
        assert_eq!(detect_class(Some("Oreca 07 Gibsons")), "LMP2");
        assert_eq!(detect_class(Some("Lamborghini Huracán GT3 #63")), "GT3");
        assert_eq!(detect_class(Some("Totally Unknown Car")), DEFAULT_CAR_CLASS);
        assert_eq!(detect_class(None), DEFAULT_CAR_CLASS);
        assert_eq!(detect_class(Some("")), DEFAULT_CAR_CLASS);
    }

    #[test]
    fn available_classes_are_rank_ordered() {
        let mut gt3 = history_lap("Medium", 100.0, None, None);
        gt3.car = "BMW M4 GT3".to_string();
        let mut hyper = history_lap("Medium", 100.0, None, None);
        hyper.car = "Toyota GR010 Hybrid".to_string();
        let mut lmp2 = history_lap("Medium", 100.0, None, None);
        lmp2.car = "Oreca 07".to_string();
        let classes = available_classes(&[gt3, hyper.clone(), lmp2, hyper]);
        assert_eq!(classes, vec!["Hypercar", "LMP2", "GT3"]);
        assert_eq!(available_classes(&[]), Vec::<&str>::new());
    }

    #[test]
    fn class_wear_rate_scales_by_d03_ratio() {
        // GT3 Soft rate 0.055 * Medium ratio 0.65 = 0.03575.
        let rate = class_compound_wear_rate("GT3", "Medium");
        assert!((rate - 0.03575).abs() < 1e-12, "rate = {}", rate);
        let soft = class_compound_wear_rate("Hypercar", "Soft");
        assert!((soft - 0.08).abs() < 1e-12);
        assert_eq!(class_params("Mystery"), &GT3_PARAMS); // unknown falls back
    }

    #[test]
    fn traffic_penalties_use_table_then_heuristic() {
        assert!((estimate_traffic_penalty("Hypercar", "GT3") - 1.5).abs() < 1e-12);
        assert!((estimate_traffic_penalty("GT3", "Hypercar") - 1.5).abs() < 1e-12); // reversed lookup
                                                                                    // 0.5 * 0.5 * 1.5 = 0.375 -> rounded to 2 decimals = 0.38.
        assert!((estimate_traffic_penalty("Hypercar", "LMP2") - 0.38).abs() < 1e-12);
        assert_eq!(estimate_traffic_penalty("GT3", "GT3"), 0.0);
        // Cap: Hypercar vs GT3 at density 1.0 -> min(3.0, 5.0) = 3.0.
        assert!((estimate_traffic_penalty_with("Hypercar", "GT3", 5.0, 1.0) - 3.0).abs() < 1e-12);
        // Unknown class pair -> speed-difference heuristic falls back to 0
        // because unknown classes resolve to GT3 parameters on both sides.
        assert_eq!(estimate_traffic_penalty("GT3", "Mystery Class"), 0.0);
    }

    #[test]
    fn traffic_adjusted_pace_sums_penalties() {
        let pace = compute_traffic_adjusted_pace(90.0, "Hypercar", &["GT3", "LMP2"], 0.5);
        // 90 + 1.5 + 0.38 = 91.88 (each penalty pre-rounded, v1 parity).
        assert!((pace - 91.88).abs() < 1e-9, "pace = {}", pace);
        assert_eq!(compute_traffic_adjusted_pace(90.0, "GT3", &[], 0.5), 90.0);
    }
}
