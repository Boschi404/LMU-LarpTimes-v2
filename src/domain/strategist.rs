// src/domain/strategist.rs
//! D-08 pit-stop strategy dynamic program and D-09 time-based race distance.
//!
//! DP states (lap index, laps run in the current stint, stops used) with
//! fuel-in-laps per stint derived from the stint length. At the end of each
//! lap the car either stays out (consumes one fuel-lap), pits after the lap
//! (adds `pit_loss` and refuels to a full tank) or is forced to pit when the
//! fuel-laps or the stint limit make another lap illegal - the "forced" path
//! is simply the stay option becoming infeasible.
//!
//! Rules encoded here (D-08 + DECISIONS.md sections 3 and 4):
//! - `L_fuel = fuel_capacity // consumption` (integer floor, T-V3).
//! - The formation lap consumes one fuel-lap before lap 1 (default on).
//! - A lap is legal only with at least one fuel-lap left and
//!   `laps_in_stint < max_stint_laps` (0 = unlimited).
//! - The tyre-life ceiling for the first stint is
//!   `max(fresh life, current age + 1)`: a set already past its fresh life
//!   must still finish the lap it is on, so the DP answers "box this lap"
//!   instead of "no plan".
//! - Pitting on the final lap is never allowed; ties prefer staying (fewer
//!   stops). Alternatives are the optimal plan per other feasible stop count,
//!   sorted by total time.
//! - Infeasible races return no plan (Option), never a panic.

use std::cmp::Ordering;

use crate::domain::fuel::{DEFAULT_CAPACITY_L, DEFAULT_CONSUMPTION_L_PER_LAP};
use crate::domain::types::{
    Compound, DegradationModelFit, StintPlan, StrategyPlan, CLIFF_THRESHOLD, DEFAULT_PIT_LOSS,
};
use crate::domain::tyre::wear_rate;

/// D-08: default stop budget.
pub const DEFAULT_MAX_STOPS: usize = 3;
/// D-09: fallback pace (s) when no model or an invalid pace is available.
pub const FALLBACK_PACE_S: f64 = 100.0;
/// Seconds in one hour (D-09 race-distance conversion).
const SECONDS_PER_HOUR: f64 = 3600.0;
/// Safety factor on compound life when covering a stint (v1 parity: 5%).
const COMPOUND_LIFE_SAFETY: f64 = 1.05;
/// Wetness above this selects full wet compounds first.
const WET_WETNESS_THRESHOLD: f64 = 0.6;
/// Wetness above this selects intermediate compounds first.
const DAMP_WETNESS_THRESHOLD: f64 = 0.25;
/// Floor for a predicted lap time inside the DP (guards degenerate models).
const MIN_PREDICTED_LAP_S: f64 = 1.0;
/// Consumption floor (L/lap) guarding division in the fuel-laps conversion.
const CONSUMPTION_FLOOR_L: f64 = 1e-6;

/// Inputs for the D-08 strategy solve.
#[derive(Debug)]
pub struct StrategyInput {
    /// Race distance in laps (minimum 1).
    pub total_laps: usize,
    /// Tank capacity in litres.
    pub fuel_capacity_l: f64,
    /// Consumption in litres per lap.
    pub consumption_l_per_lap: f64,
    /// Time lost per pit stop (seconds), on top of the laps driven.
    pub pit_loss_s: f64,
    /// Stop budget (D-08 default 3).
    pub max_stops: usize,
    /// Maximum laps a stint may run (tyre life from D-05/D-06); 0 = unlimited.
    pub max_stint_laps: usize,
    /// Degradation model driving the per-lap pace (D-01).
    pub model: DegradationModelFit,
    /// Tyre age already on the car when the plan starts (default 0).
    pub start_tyre_age: Option<f64>,
    /// Fuel in the tank at the start (default: full tank minus formation).
    pub start_fuel_l: Option<f64>,
    /// D-08: the formation lap consumes one fuel-lap up front (default true).
    pub formation_lap: bool,
    /// Preferred compound for every stint (default: choose per stint).
    pub compound: Option<Compound>,
}

impl StrategyInput {
    /// Sensible defaults for a race from the grid: full tank, 3 stops,
    /// unlimited stint, formation lap on, compounds chosen per stint.
    pub fn new(model: DegradationModelFit, total_laps: usize) -> Self {
        StrategyInput {
            total_laps,
            fuel_capacity_l: DEFAULT_CAPACITY_L,
            consumption_l_per_lap: DEFAULT_CONSUMPTION_L_PER_LAP,
            pit_loss_s: DEFAULT_PIT_LOSS,
            max_stops: DEFAULT_MAX_STOPS,
            max_stint_laps: 0,
            model,
            start_tyre_age: None,
            start_fuel_l: None,
            formation_lap: true,
            compound: None,
        }
    }
}

/// Result of the D-08 solve: the optimal plan (None when the race is
/// infeasible inside the stop budget) plus one alternative per other feasible
/// stop count, sorted by total time.
#[derive(Debug)]
pub struct StrategyResult {
    /// Cheapest feasible plan, or None when no plan exists.
    pub optimal: Option<StrategyPlan>,
    /// Optimal plans for every other feasible stop count, cheapest first.
    pub alternatives: Vec<StrategyPlan>,
    /// `L_fuel`: whole fuel-laps of a full tank (T-V3).
    pub fuel_laps: usize,
    /// Race distance actually planned (laps).
    pub laps: usize,
}

/// D-09 helper: laps from a duration and a pace, floored at one.
/// A non-positive pace falls back to `FALLBACK_PACE_S`.
pub fn race_laps_from_pace(hours: f64, pace_s: f64) -> usize {
    let pace = if pace_s.is_finite() && pace_s > 0.0 {
        pace_s
    } else {
        FALLBACK_PACE_S
    };
    ((hours * SECONDS_PER_HOUR) / pace).floor().max(1.0) as usize
}

/// D-09: pace = model prediction at half tank on fresh tyres; falls back to
/// `FALLBACK_PACE_S` when the model does not produce a usable number.
pub fn race_pace(model: &DegradationModelFit, fuel_capacity_l: f64) -> f64 {
    let pace = model.predict(0.0, fuel_capacity_l / 2.0);
    if pace.is_finite() && pace > 0.0 {
        pace
    } else {
        FALLBACK_PACE_S
    }
}

/// D-09: race distance for a time-format event from the fitted model.
pub fn time_based_laps(hours: f64, model: &DegradationModelFit, fuel_capacity_l: f64) -> usize {
    race_laps_from_pace(hours, race_pace(model, fuel_capacity_l))
}

/// Laps a compound can run before the D-05 cliff threshold, from a full tread.
pub fn compound_life_laps(compound: Compound) -> usize {
    ((1.0 - CLIFF_THRESHOLD) / wear_rate(compound))
        .floor()
        .max(0.0) as usize
}

/// Compound plan per stint: the fastest compound whose life (with a small
/// safety margin) covers the stint. Dry order Soft -> Medium -> Hard; full
/// wet above 0.6 wetness, intermediate-first between 0.25 and 0.6. A
/// preferred compound always wins.
pub fn choose_compound(stint_laps: usize, wetness: f64, preferred: Option<Compound>) -> Compound {
    if let Some(compound) = preferred {
        return compound;
    }
    const DRY_ORDER: [Compound; 3] = [Compound::Soft, Compound::Medium, Compound::Hard];
    const WET_ORDER: [Compound; 4] = [
        Compound::Wet,
        Compound::Intermediate,
        Compound::Medium,
        Compound::Hard,
    ];
    const DAMP_ORDER: [Compound; 4] = [
        Compound::Intermediate,
        Compound::Wet,
        Compound::Medium,
        Compound::Hard,
    ];
    let order: &[Compound] = if wetness > WET_WETNESS_THRESHOLD {
        &WET_ORDER
    } else if wetness > DAMP_WETNESS_THRESHOLD {
        &DAMP_ORDER
    } else {
        &DRY_ORDER
    };
    for &compound in order {
        if compound_life_laps(compound) as f64 * COMPOUND_LIFE_SAFETY >= stint_laps as f64 {
            return compound;
        }
    }
    // Nothing covers the stint: default to the wet-appropriate all-rounder.
    if wetness > DAMP_WETNESS_THRESHOLD {
        Compound::Intermediate
    } else {
        Compound::Hard
    }
}

/// Frozen problem data shared by the DP runs (one per stop-count target).
struct DpContext<'a> {
    model: &'a DegradationModelFit,
    total_laps: usize,
    fuel_laps: usize,
    first_stint_fuel: usize,
    first_stint_ceiling: usize,
    max_stops: usize,
    max_stint: usize,
    start_age: f64,
    pit_loss_s: f64,
    consumption: f64,
    compound: Option<Compound>,
}

impl<'a> DpContext<'a> {
    /// Fuel-laps available in the stint that follows `stops_used` stops
    /// (stop zero starts on the tank the plan started with).
    fn stint_fuel_laps(&self, stops_used: usize) -> usize {
        if stops_used == 0 {
            self.first_stint_fuel
        } else {
            self.fuel_laps
        }
    }

    /// Tyre age at the start of a stint with `stops_used` stops behind it.
    fn stint_base_age(&self, stops_used: usize) -> f64 {
        if stops_used == 0 {
            self.start_age
        } else {
            0.0
        }
    }

    /// Tyre-age ceiling for the stint: the first stint uses the D-08 ceiling
    /// rule max(fresh life, current age + 1), later stints the fresh life.
    fn stint_ceiling(&self, stops_used: usize) -> usize {
        if stops_used == 0 {
            self.first_stint_ceiling
        } else {
            self.max_stint
        }
    }

    /// D-08 solve for one stop-count target (None = unconstrained optimum).
    /// Returns (total time, 1-based pit laps) or None when infeasible.
    ///
    /// Deviation from the v1 TypeScript, deliberate: the stop-count target is
    /// enforced at the flag. The v1 code checked the target only in the base
    /// layer, which the flag-shortcut never reaches - so every targeted run
    /// silently returned the unconstrained optimum and `alternatives` came
    /// out empty. Here a targeted run must finish the race having made
    /// exactly `target` stops.
    fn run(&self, target: Option<usize>) -> Option<(f64, Vec<usize>)> {
        let stride_s = self.max_stint + 2;
        let stride_k = (self.max_stops + 1) * stride_s;
        let size = (self.total_laps + 2) * stride_k;
        let mut cost = vec![f64::INFINITY; size];
        let mut choice = vec![0_u8; size];
        let idx = |k: usize, s: usize, u: usize| k * stride_k + u * stride_s + s;

        // Base layer at the virtual lap total_laps + 1: finishing is free only
        // when the stop budget matches the target (unconstrained: always).
        for u in 0..=self.max_stops {
            let finish_free = target.is_none_or(|t| u == t);
            for s in 0..stride_s {
                cost[idx(self.total_laps + 1, s, u)] =
                    if finish_free { 0.0 } else { f64::INFINITY };
            }
        }

        // Layers from the flag backwards: f(k, s, u) depends only on layer k+1.
        for k in (1..=self.total_laps).rev() {
            for u in 0..=self.max_stops {
                let stint_fuel_laps = self.stint_fuel_laps(u);
                let base_age = self.stint_base_age(u);
                let ceiling = self.stint_ceiling(u) as f64;
                for s in 0..=self.max_stint {
                    let fuel_for_this = stint_fuel_laps as f64 - s as f64;
                    let age_for_lap = base_age + s as f64;
                    let key = idx(k, s, u);
                    if !(fuel_for_this >= 1.0 && age_for_lap < ceiling) {
                        continue; // stays INFINITY: this lap is not legal
                    }
                    let fuel_l = fuel_for_this.max(0.0) * self.consumption;
                    let here = self
                        .model
                        .predict(age_for_lap, fuel_l)
                        .max(MIN_PREDICTED_LAP_S);
                    // Staying on the final lap is the flag; a targeted run
                    // must arrive there with exactly `target` stops made.
                    // Otherwise the next state must be reachable (fuel and
                    // stint limit).
                    let stay = if k == self.total_laps {
                        if target.is_none_or(|t| u == t) {
                            0.0
                        } else {
                            f64::INFINITY
                        }
                    } else if stint_fuel_laps >= s + 2 && base_age + ((s + 1) as f64) < ceiling {
                        cost[idx(k + 1, s + 1, u)]
                    } else {
                        f64::INFINITY
                    };
                    // Pitting on the final lap is never allowed.
                    let pit = if k < self.total_laps && u < self.max_stops {
                        self.pit_loss_s + cost[idx(k + 1, 0, u + 1)]
                    } else {
                        f64::INFINITY
                    };
                    // Ties prefer staying: fewer stops, cheaper plan.
                    if stay <= pit && stay.is_finite() {
                        cost[key] = here + stay;
                        choice[key] = 1;
                    } else if pit.is_finite() {
                        cost[key] = here + pit;
                        choice[key] = 2;
                    }
                }
            }
        }

        let total = cost[idx(1, 0, 0)];
        if !total.is_finite() {
            return None;
        }

        // Walk the recorded choices forward to recover the 1-based pit laps.
        let mut pit_laps = Vec::new();
        let (mut k, mut s, mut u) = (1_usize, 0_usize, 0_usize);
        while k <= self.total_laps {
            if choice[idx(k, s, u)] == 2 {
                pit_laps.push(k);
                u += 1;
                s = 0;
            } else {
                s += 1;
            }
            k += 1;
        }
        Some((total, pit_laps))
    }

    /// Assemble the published plan (stints with compounds) from a DP outcome.
    fn build_plan(&self, total_time_s: f64, pit_laps: Vec<usize>) -> StrategyPlan {
        let mut stints = Vec::with_capacity(pit_laps.len() + 1);
        let mut start_lap = 1_usize;
        // Intermediary stints end where the car pits; the last runs to the flag.
        let boundaries: Vec<usize> = pit_laps
            .iter()
            .copied()
            .chain(std::iter::once(self.total_laps))
            .collect();
        for (i, &end_lap) in boundaries.iter().enumerate() {
            let laps = end_lap - start_lap + 1;
            stints.push(StintPlan {
                number: (i + 1) as u32,
                compound: choose_compound(laps, 0.0, self.compound),
                start_lap: start_lap as u32,
                end_lap: end_lap as u32,
            });
            start_lap = end_lap + 1;
        }
        StrategyPlan {
            total_laps: self.total_laps as u32,
            total_time_s,
            pit_laps: pit_laps.iter().map(|&p| p as u32).collect(),
            stints,
            stops: pit_laps.len(),
            fuel_laps: self.fuel_laps,
        }
    }
}

/// D-08: solve the pit strategy. Deterministic; returns the optimal plan
/// (None when the race is infeasible) and one alternative per other feasible
/// stop count, sorted by total time.
pub fn solve_strategy(input: &StrategyInput) -> StrategyResult {
    let total_laps = input.total_laps.max(1);
    let consumption = input.consumption_l_per_lap.max(CONSUMPTION_FLOOR_L);
    let fuel_laps = (input.fuel_capacity_l.max(0.0) / consumption).floor() as usize;
    let formation_laps = usize::from(input.formation_lap);
    // A plan "from now" starts on the fuel actually in the tank; a plan from
    // the grid starts on a full tank minus the formation lap (D-08).
    let first_stint_fuel = match input.start_fuel_l {
        Some(fuel) => (fuel.max(0.0) / consumption).floor() as usize,
        None => ((fuel_laps as f64 - formation_laps as f64).max(1.0)) as usize,
    };
    let max_stops = input.max_stops;
    let max_stint = if input.max_stint_laps > 0 {
        input.max_stint_laps.min(total_laps)
    } else {
        total_laps
    };
    let start_age = input.start_tyre_age.map_or(0.0, |a| a.max(0.0).floor());
    // D-08 tyre-life ceiling (DECISIONS.md section 4): a set already past its
    // fresh life must still complete the lap it is on, so the effective
    // first-stint ceiling is max(fresh life, current age + 1). This turns
    // "no plan" into "box this lap".
    let first_stint_ceiling = max_stint.max(start_age as usize + 1);

    let ctx = DpContext {
        model: &input.model,
        total_laps,
        fuel_laps,
        first_stint_fuel,
        first_stint_ceiling,
        max_stops,
        max_stint,
        start_age,
        pit_loss_s: input.pit_loss_s,
        consumption,
        compound: input.compound,
    };

    let optimal = ctx
        .run(None)
        .map(|(total, pit_laps)| ctx.build_plan(total, pit_laps));

    let mut alternatives = Vec::new();
    if let Some(optimal_plan) = optimal.as_ref() {
        for target in 0..=max_stops {
            if let Some((total, pit_laps)) = ctx.run(Some(target)) {
                let same_as_optimal = pit_laps.len() == optimal_plan.pit_laps.len()
                    && pit_laps
                        .iter()
                        .zip(optimal_plan.pit_laps.iter())
                        .all(|(&a, &b)| a as u32 == b);
                if same_as_optimal {
                    continue; // same plan as the optimum is not an alternative
                }
                alternatives.push(ctx.build_plan(total, pit_laps));
            }
        }
        alternatives.sort_by(|a, b| {
            a.total_time_s
                .partial_cmp(&b.total_time_s)
                .unwrap_or(Ordering::Equal)
        });
    }

    StrategyResult {
        optimal,
        alternatives,
        fuel_laps,
        laps: total_laps,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Constant-pace model: every lap costs `base` seconds regardless of
    /// fuel and tyre age.
    fn flat_model(base_time: f64) -> DegradationModelFit {
        DegradationModelFit {
            base_time,
            alpha: 0.0,
            beta_1: 0.0,
            beta_2: 0.0,
            cliff_lap: 999.0,
        }
    }

    /// T-V4: a 6.0 h race at pace 95.0 s -> 227 laps (floor(21600 / 95)).
    #[test]
    fn tv4_time_based_laps() {
        assert_eq!(race_laps_from_pace(6.0, 95.0), 227);
        // Non-positive pace falls back to 100.0 s -> floor(21600 / 100) = 216.
        assert_eq!(race_laps_from_pace(6.0, 0.0), 216);
        // Shorter than one lap still plans a single lap.
        assert_eq!(race_laps_from_pace(0.001, 95.0), 1);
    }

    #[test]
    fn race_pace_predicts_half_tank_fresh_tyres() {
        let model = DegradationModelFit {
            base_time: 95.0,
            alpha: 0.04,
            beta_1: 0.05,
            beta_2: 0.0,
            cliff_lap: 999.0,
        };
        let pace = race_pace(&model, 110.0);
        assert!((pace - 97.2).abs() < 1e-9, "pace = {pace}");
        let laps = time_based_laps(6.0, &model, 110.0);
        assert_eq!(laps, ((6.0 * 3600.0) / pace).floor() as usize);
    }

    /// T-V5 (DECISIONS.md section 3 reading): a 20-lap race, max stint 10
    /// laps, pace 90 s, consumption 3.0 L/lap, pit loss 28 s, capacity 40 L
    /// (L_fuel = 13, minus one formation lap) -> exactly one stop at the end
    /// of lap 10, total 1828.0 s = 20 * 90 + 28.
    #[test]
    fn tv5_single_stop_on_lap_10() {
        let input = StrategyInput {
            total_laps: 20,
            fuel_capacity_l: 40.0,
            consumption_l_per_lap: 3.0,
            pit_loss_s: 28.0,
            max_stops: 3,
            max_stint_laps: 10,
            model: flat_model(90.0),
            start_tyre_age: None,
            start_fuel_l: None,
            formation_lap: true,
            compound: None,
        };
        let result = solve_strategy(&input);
        let plan = result.optimal.expect("T-V5 plan must be feasible");
        assert_eq!(plan.pit_laps, vec![10]);
        assert!(
            (plan.total_time_s - 1828.0).abs() < 1e-9,
            "total = {}",
            plan.total_time_s
        );
        assert_eq!(result.fuel_laps, 13);
        assert_eq!(result.laps, 20);

        // Alternatives: one per other feasible stop count, sorted by total
        // time and strictly worse than the optimum.
        assert!(!result.alternatives.is_empty());
        for pair in result.alternatives.windows(2) {
            assert!(pair[0].total_time_s <= pair[1].total_time_s);
        }
        for alt in &result.alternatives {
            assert!(alt.total_time_s > plan.total_time_s);
            assert_ne!(alt.pit_laps, plan.pit_laps);
        }
    }

    #[test]
    fn infeasible_race_returns_no_plan_without_panicking() {
        // Tank smaller than one lap of consumption: only the very first lap
        // can run, the rest of the race has no fuel.
        let no_fuel = StrategyInput {
            total_laps: 20,
            fuel_capacity_l: 1.0,
            consumption_l_per_lap: 3.0,
            pit_loss_s: 30.0,
            max_stops: 3,
            max_stint_laps: 0,
            model: flat_model(90.0),
            start_tyre_age: None,
            start_fuel_l: None,
            formation_lap: true,
            compound: None,
        };
        let result = solve_strategy(&no_fuel);
        assert!(result.optimal.is_none());
        assert!(result.alternatives.is_empty());

        // Stop budget too small for the stint limit: 3-lap stints, 1 stop,
        // 20 laps -> at most 6 laps coverable.
        let tight = StrategyInput {
            total_laps: 20,
            fuel_capacity_l: 110.0,
            consumption_l_per_lap: 3.0,
            pit_loss_s: 30.0,
            max_stops: 1,
            max_stint_laps: 3,
            model: flat_model(90.0),
            start_tyre_age: None,
            start_fuel_l: None,
            formation_lap: true,
            compound: None,
        };
        assert!(solve_strategy(&tight).optimal.is_none());
    }

    #[test]
    fn forced_pit_when_fuel_runs_out() {
        // 24 L at 3.0 L/lap = 8 fuel-laps; the formation lap consumes one, so
        // the first stint can run 7 laps. Tyres would last the whole race, but
        // fuel forces a single stop after lap 7 (ties prefer staying: latest
        // legal pit).
        let input = StrategyInput {
            total_laps: 15,
            fuel_capacity_l: 24.0,
            consumption_l_per_lap: 3.0,
            pit_loss_s: 30.0,
            max_stops: 3,
            max_stint_laps: 0,
            model: flat_model(90.0),
            start_tyre_age: None,
            start_fuel_l: None,
            formation_lap: true,
            compound: None,
        };
        let result = solve_strategy(&input);
        let plan = result.optimal.expect("forced-stop plan must exist");
        assert_eq!(plan.pit_laps, vec![7]);
        assert!((plan.total_time_s - (15.0 * 90.0 + 30.0)).abs() < 1e-9);
    }

    #[test]
    fn formation_lap_consumes_one_fuel_lap() {
        let make = |formation: bool| StrategyInput {
            total_laps: 13,
            fuel_capacity_l: 40.0,
            consumption_l_per_lap: 3.0,
            pit_loss_s: 30.0,
            max_stops: 0,
            max_stint_laps: 0,
            model: flat_model(90.0),
            start_tyre_age: None,
            start_fuel_l: None,
            formation_lap: formation,
            compound: None,
        };
        // 40/3 = 13 fuel-laps; with the formation lap only 12 remain, so a
        // zero-stop plan cannot cover 13 laps.
        let with_formation = solve_strategy(&make(true));
        assert!(with_formation.optimal.is_none());
        // Without the formation lap the race is exactly makeable.
        let without = solve_strategy(&make(false));
        let plan = without.optimal.expect("13 fuel-laps cover 13 laps");
        assert!(plan.pit_laps.is_empty());
        assert!((plan.total_time_s - 13.0 * 90.0).abs() < 1e-9);
    }

    #[test]
    fn tyre_ceiling_boxes_a_worn_set_this_lap() {
        // A 12-lap-old set with a 10-lap stint limit: the ceiling rule
        // max(fresh life, age + 1) lets the car finish its current lap and
        // box, instead of reporting "no plan".
        let make = |start_age: f64| StrategyInput {
            total_laps: 13,
            fuel_capacity_l: 110.0,
            consumption_l_per_lap: 3.0,
            pit_loss_s: 30.0,
            max_stops: 3,
            max_stint_laps: 10,
            model: flat_model(90.0),
            start_tyre_age: Some(start_age),
            start_fuel_l: None,
            formation_lap: false,
            compound: None,
        };
        let result = solve_strategy(&make(12.0));
        let plan = result
            .optimal
            .expect("ceiling rule must keep the race feasible");
        assert_eq!(plan.pit_laps, vec![1, 11]);
        assert!((plan.total_time_s - (13.0 * 90.0 + 60.0)).abs() < 1e-9);

        // Fresh set, same race: one stop when the 10-lap stint limit bites.
        let fresh = solve_strategy(&make(0.0));
        let fresh_plan = fresh.optimal.expect("fresh set covers the race");
        assert_eq!(fresh_plan.pit_laps, vec![10]);
    }

    #[test]
    fn choose_compound_prefers_fastest_covering_compound() {
        // Dry: Soft life 6 (x1.05 = 6.3), Medium 10 (10.5), Hard 17 (17.85).
        assert_eq!(choose_compound(5, 0.0, None), Compound::Soft);
        assert_eq!(choose_compound(8, 0.0, None), Compound::Medium);
        assert_eq!(choose_compound(20, 0.0, None), Compound::Hard); // fallback
                                                                    // Full wet above 0.6: Wet life 8 (8.4) covers short stints.
        assert_eq!(choose_compound(3, 0.7, None), Compound::Wet);
        assert_eq!(choose_compound(20, 0.7, None), Compound::Intermediate); // fallback
                                                                            // Damp band (0.25, 0.6]: Intermediate first; life 9 (9.45) covers 9.
        assert_eq!(choose_compound(9, 0.4, None), Compound::Intermediate);
        // An explicit preference always wins.
        assert_eq!(choose_compound(4, 0.0, Some(Compound::Wet)), Compound::Wet);
    }

    #[test]
    fn compound_life_laps_follow_d03_rates() {
        // f64 note (matching the v1 TS exactly): 0.7 / 0.10 = 6.999... and
        // 0.7 / 0.07 = 9.999..., so Soft and Intermediate floor one below the
        // mathematical value.
        assert_eq!(compound_life_laps(Compound::Soft), 6);
        assert_eq!(compound_life_laps(Compound::Medium), 10); // 0.70 / 0.065
        assert_eq!(compound_life_laps(Compound::Hard), 17); // 0.70 / 0.04
        assert_eq!(compound_life_laps(Compound::Wet), 8); // 0.70 / 0.08
        assert_eq!(compound_life_laps(Compound::Intermediate), 9);
    }
}
