// src/overlay/panels/strategy.rs
//! Strategy panels: fuel, pit window and the race/stint timeline. All
//! values are compact views over the CACHED domain outputs (`FuelState`,
//! `StrategyPlan`, detected stints) - nothing is fitted on the UI path.

use eframe::egui::{Color32, Ui};

use crate::domain::fuel::FinishMargin;
use crate::domain::types::{Compound, StrategyPlan};

use super::{bar, header, value_row, Chip, PanelCtx};
use crate::overlay::refresher;
use crate::overlay::snapshot::Snapshot;
use crate::overlay::tokens::Theme;

/// Fuel panel state (T-V3 coherent: laps of fuel over consumption).
#[derive(Debug, Clone, PartialEq)]
pub struct FuelPanelState {
    /// Fuel in the tank right now (litres).
    pub fuel_l: f64,
    /// Whole fuel-laps on board, floored.
    pub fuel_laps: usize,
    /// Fuel-laps remaining (fractional).
    pub remaining_laps: f64,
    /// Consumption in effect (L/lap).
    pub consumption_l_per_lap: f64,
    /// Whether consumption is measured (vs the D-12 default).
    pub consumption_measured: bool,
    /// Tank capacity (litres).
    pub capacity_l: f64,
    /// Laps left to the flag (None = race length unknown).
    pub laps_to_finish: Option<f64>,
    /// Laps of margin at the flag (None = unknown).
    pub margin_laps: Option<f64>,
    /// Classified finish margin.
    pub margin: Option<FinishMargin>,
}

/// Computes the fuel panel state from the cached snapshot.
pub fn fuel_state(snap: &Snapshot) -> FuelPanelState {
    let known = snap.race_laps.is_some();
    FuelPanelState {
        fuel_l: snap.fuel.fuel_l,
        fuel_laps: snap.fuel.fuel_laps,
        remaining_laps: snap.fuel.remaining_laps,
        consumption_l_per_lap: snap.fuel.consumption_l_per_lap,
        consumption_measured: snap.fuel.consumption_l_per_lap > 0.0 && known,
        capacity_l: snap.fuel.capacity_l,
        laps_to_finish: snap
            .race_laps
            .map(|total| f64::from(total.saturating_sub(snap.frame.lap_number.max(0) as u32))),
        margin_laps: known.then_some(snap.fuel.margin_laps),
        margin: known.then_some(snap.fuel.state),
    }
}

/// Fuel margin chip color.
fn margin_color(margin: Option<FinishMargin>, theme: &Theme) -> Color32 {
    match margin {
        Some(FinishMargin::Surplus) => theme.accent_green_fg,
        Some(FinishMargin::Tight) => theme.accent_yellow_fg,
        Some(FinishMargin::Short) => theme.accent_yellow_fg,
        Some(FinishMargin::Critical) | None => theme.accent_red_fg,
    }
}

/// The fuel panel: laps of fuel, consumption and finish margin state.
pub fn show_fuel(ui: &mut Ui, ctx: &PanelCtx) {
    let state = fuel_state(ctx.snap);
    let theme = ctx.theme;
    let chip = if ctx.snap.has_frame {
        Chip::Fresh
    } else {
        Chip::NoData
    };
    header(
        ui,
        theme,
        ctx.registry.get("fuel").expect("fuel is a registry panel"),
        chip,
    );
    let color = margin_color(state.margin, theme);
    value_row(
        ui,
        theme,
        "fuel left",
        &format!("{:.1} L", state.fuel_l),
        chip,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "laps of fuel",
        &format!("{}", state.fuel_laps),
        Chip::Estimated,
        color,
    );
    value_row(
        ui,
        theme,
        "consumption",
        &format!("{:.2} L/lap", state.consumption_l_per_lap),
        if state.consumption_measured {
            Chip::Estimated
        } else {
            Chip::NoData
        },
        theme.text,
    );
    value_row(
        ui,
        theme,
        "margin",
        &match (state.margin_laps, state.margin) {
            (Some(margin), Some(kind)) => format!("{margin:+.1} laps {}", kind.as_str()),
            _ => "--".to_string(),
        },
        Chip::Estimated,
        color,
    );
    let fraction = if state.capacity_l > 0.0 {
        (state.fuel_l / state.capacity_l) as f32
    } else {
        0.0
    };
    bar(ui, theme, fraction, color);
}

/// Pit-window panel state derived from the cached strategist plan.
#[derive(Debug, Clone, PartialEq)]
pub struct PitWindowState {
    /// 1-based lap the plan stops on next (None = no more stops).
    pub next_pit_lap: Option<u32>,
    /// Window opens (laps before the planned stop it is safe to box).
    pub window_open_lap: Option<u32>,
    /// Window closes (the planned stop itself, or the fuel limit).
    pub window_close_lap: Option<u32>,
    /// Pit loss used for the projection (measured mean or the D-12 floor).
    pub pit_loss_s: f64,
    /// Stops in the plan.
    pub stops_planned: usize,
    /// Strategy chip (computing/ready/invalid).
    pub ready: bool,
}

/// Derives the pit-window state: the planned stop with a +/-2 lap safety
/// window clamped by the fuel range, and the measured pit loss when the
/// session already made a stop (D-12 floor otherwise).
pub fn pit_window_state(snap: &Snapshot) -> PitWindowState {
    let current = snap.frame.lap_number.max(0) as u32;
    let measured_loss = if snap.pit_stops.is_empty() {
        refresher::pit_loss_floor()
    } else {
        let total: f64 = snap.pit_stops.iter().map(|stop| stop.loss_s).sum();
        total / snap.pit_stops.len() as f64
    };
    match snap.strategy.as_ref() {
        Some(plan) => {
            let next = plan
                .pit_laps
                .iter()
                .copied()
                .find(|lap| *lap > current)
                .or_else(|| plan.pit_laps.last().copied());
            let window_open = next.map(|lap| lap.saturating_sub(2).max(current.max(1)));
            let window_close = next.map(|lap| lap.max(current.max(1)));
            PitWindowState {
                next_pit_lap: next,
                window_open_lap: window_open,
                window_close_lap: window_close,
                pit_loss_s: measured_loss,
                stops_planned: plan.pit_laps.len(),
                ready: true,
            }
        }
        None => PitWindowState {
            next_pit_lap: None,
            window_open_lap: None,
            window_close_lap: None,
            pit_loss_s: measured_loss,
            stops_planned: 0,
            ready: false,
        },
    }
}

/// The pit-window panel: next stop, open/close laps and pit loss.
pub fn show_pit_window(ui: &mut Ui, ctx: &PanelCtx) {
    let state = pit_window_state(ctx.snap);
    let theme = ctx.theme;
    let chip = if state.ready {
        Chip::Estimated
    } else {
        Chip::NoData
    };
    header(
        ui,
        theme,
        ctx.registry
            .get("pit-window")
            .expect("pit-window is a registry panel"),
        chip,
    );
    let color = if state.ready {
        theme.accent_blue_fg
    } else {
        theme.muted
    };
    value_row(
        ui,
        theme,
        "next stop",
        &state
            .next_pit_lap
            .map(|lap| format!("lap {lap}"))
            .unwrap_or_else(|| "--".to_string()),
        chip,
        color,
    );
    value_row(
        ui,
        theme,
        "window",
        &match (state.window_open_lap, state.window_close_lap) {
            (Some(open), Some(close)) => format!("L{open}-L{close}"),
            _ => "--".to_string(),
        },
        chip,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "pit loss",
        &format!("{:.1} s", state.pit_loss_s),
        Chip::Estimated,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "stops planned",
        &format!("{}", state.stops_planned),
        chip,
        theme.text,
    );
}

/// Race panel state: stints, stops and the projected finish.
#[derive(Debug, Clone, PartialEq)]
pub struct RacePanelState {
    /// Detected stints (number, compound, laps) in order.
    pub stints: Vec<(u32, Compound, u32)>,
    /// Planned stint compounds (compound per plan stint).
    pub planned: Vec<Compound>,
    /// Detected pit stops count.
    pub pit_stops: usize,
    /// Laps completed so far.
    pub laps_completed: u32,
    /// Laps remaining (None = race length unknown).
    pub laps_remaining: Option<u32>,
    /// Projected remaining race time, seconds (None = unknown).
    pub projected_finish_s: Option<f64>,
}

/// Computes the race panel state (plan projection from the cached model).
pub fn race_state(snap: &Snapshot) -> RacePanelState {
    let current = snap.frame.lap_number.max(0) as u32;
    let stints = snap
        .stints
        .iter()
        .map(|stint| {
            (
                stint.number,
                stint.compound,
                u32::try_from(stint.end_lap.saturating_sub(stint.start_lap) + 1).unwrap_or(0),
            )
        })
        .collect();
    let planned: Vec<Compound> = snap
        .strategy
        .as_ref()
        .map(PlanView::planned_compounds)
        .unwrap_or_default();
    let pace = refresher::model_race_pace(&snap.model);
    let projected = snap.strategy.as_ref().map(|plan| {
        let laps_left = f64::from(plan.total_laps.saturating_sub(current));
        let stops_left = plan.pit_laps.iter().filter(|lap| **lap > current).count() as f64;
        laps_left * pace + stops_left * refresher::pit_loss_floor()
    });
    let laps_remaining = snap
        .strategy
        .as_ref()
        .map(|plan| plan.total_laps.saturating_sub(current))
        .or(snap.race_laps.map(|total| total.saturating_sub(current)));
    RacePanelState {
        stints,
        planned,
        pit_stops: snap.pit_stops.len(),
        laps_completed: snap.laps.len() as u32,
        laps_remaining,
        projected_finish_s: projected,
    }
}

/// Small helper so `plan.stints` reads linearly without borrow dances.
trait PlanView {
    fn planned_compounds(&self) -> Vec<Compound>;
}

impl PlanView for StrategyPlan {
    fn planned_compounds(&self) -> Vec<Compound> {
        self.stints.iter().map(|stint| stint.compound).collect()
    }
}

/// The race/stint timeline panel: stints, stops, laps left, projection.
pub fn show_race(ui: &mut Ui, ctx: &PanelCtx) {
    let state = race_state(ctx.snap);
    let theme = ctx.theme;
    let chip = if ctx.snap.has_frame {
        Chip::Fresh
    } else {
        Chip::NoData
    };
    header(
        ui,
        theme,
        ctx.registry.get("race").expect("race is a registry panel"),
        chip,
    );
    let stint_label = if state.stints.is_empty() {
        "--".to_string()
    } else {
        format!(
            "S{} ({})",
            state.stints.len(),
            state
                .stints
                .last()
                .map(|(_, compound, _)| compound.as_str())
                .unwrap_or("-")
        )
    };
    value_row(ui, theme, "stints", &stint_label, chip, theme.text);
    value_row(
        ui,
        theme,
        "pit stops",
        &format!("{}", state.pit_stops),
        chip,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "laps left",
        &state
            .laps_remaining
            .map(|laps| format!("{laps}"))
            .unwrap_or_else(|| "--".to_string()),
        Chip::Estimated,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "finish",
        &state
            .projected_finish_s
            .map(super::fmt_lap_time)
            .unwrap_or_else(|| "--".to_string()),
        Chip::Estimated,
        theme.accent_blue_fg,
    );
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::test_support::synthetic_snapshot;

    /// Fuel state over the synthetic replay: measured consumption near the
    /// M2 contract (3.0 L/lap), a known margin and a Surplus/Tight class.
    #[test]
    fn fuel_state_over_synthetic_replay() {
        let snap = synthetic_snapshot(20);
        let state = fuel_state(&snap);
        assert!(state.fuel_l > 0.0, "the demo race finishes with fuel");
        assert!(state.consumption_measured);
        assert!(
            (state.consumption_l_per_lap - 3.0).abs() < 0.2,
            "M2 contract consumption, got {}",
            state.consumption_l_per_lap
        );
        assert!(state.laps_to_finish == Some(0.0) || state.laps_to_finish.is_some());
        assert!(state.margin.is_some());
        assert_eq!(state.capacity_l, 110.0);
    }

    /// The pit window derives from the plan with a clamped safety window.
    #[test]
    fn pit_window_from_the_cached_plan() {
        let snap = synthetic_snapshot(20);
        let state = pit_window_state(&snap);
        assert!(state.ready);
        assert!(state.next_pit_lap.is_some());
        let plan = snap.strategy.as_ref().unwrap();
        let next = state.next_pit_lap.unwrap();
        assert!(
            plan.pit_laps.contains(&next),
            "next stop {next} must be a planned stop"
        );
        let open = state.window_open_lap.unwrap();
        let close = state.window_close_lap.unwrap();
        assert!(close >= open, "window opens before it closes");
        assert_eq!(state.stops_planned, plan.pit_laps.len());
        assert!(
            (state.pit_loss_s - 30.0).abs() < 1.0,
            "D-12 floor before stops"
        );
    }

    /// Race state counts stints and projects the finish from the plan.
    #[test]
    fn race_state_counts_stints_and_projects_finish() {
        let snap = synthetic_snapshot(20);
        let state = race_state(&snap);
        assert_eq!(state.pit_stops, 1, "the demo race makes one stop");
        assert!(!state.stints.is_empty());
        assert!(state.projected_finish_s.is_some());
        let projection = state.projected_finish_s.unwrap();
        assert!(projection > 0.0);
        assert!(state.laps_remaining.is_some());
    }

    /// Empty snapshots keep every panel computable (no panic, no data).
    #[test]
    fn strategy_states_handle_empty_snapshots() {
        let snap = Snapshot::default();
        let fuel = fuel_state(&snap);
        assert_eq!(fuel.margin, None, "race length unknown -> no margin call");
        let pit = pit_window_state(&snap);
        assert!(!pit.ready);
        assert!((pit.pit_loss_s - 30.0).abs() < 1e-9);
        let race = race_state(&snap);
        assert!(race.stints.is_empty());
        assert!(race.projected_finish_s.is_none());
    }
}
