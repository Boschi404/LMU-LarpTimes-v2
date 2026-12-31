// src/overlay/panels/tyres.rs
//! Tyre panels: cliff/wear (per-corner wear bars + remaining + cliff lap)
//! and compound (fitted set, age within the D-07 window, wet advice).

use eframe::egui;
use eframe::egui::{Color32, Ui, Vec2};

use crate::domain::types::Compound;
use crate::domain::tyre::{temp_status, TempStatus};
use crate::domain::weather_radar::recommended_wet_compound;

use super::{bar, header, value_row, Chip, PanelCtx};
use crate::overlay::snapshot::Snapshot;
use crate::overlay::tokens::Theme;

/// Cliff/wear panel state over the D-05/D-06 projection.
#[derive(Debug, Clone, PartialEq)]
pub struct CliffPanelState {
    /// Mean tread remaining (0-1).
    pub avg_wear: f64,
    /// Per-corner tread remaining, FL FR RL RR.
    pub wear: [f64; 4],
    /// Adjusted wear rate (tread fraction per lap).
    pub adjusted_rate: f64,
    /// Whether the rate is measured (recent laps) or the base model.
    pub rate_measured: bool,
    /// Laps of life left before the cliff.
    pub remaining_laps: usize,
    /// Effective cliff lap (D-06).
    pub cliff_lap: f64,
    /// Laps from now until the cliff.
    pub cliff_laps_from_now: f64,
}

/// Computes the cliff state from the cached tyre projection.
pub fn cliff_state(snap: &Snapshot) -> CliffPanelState {
    CliffPanelState {
        avg_wear: snap.tyre.avg_wear,
        wear: snap.frame.wear,
        adjusted_rate: snap.tyre.adjusted_rate,
        rate_measured: snap.tyre.rate_source == crate::domain::tyre::RateSource::Recent,
        remaining_laps: snap.tyre.remaining_laps,
        cliff_lap: snap.tyre.cliff_lap,
        cliff_laps_from_now: snap.tyre.cliff_laps_from_now,
    }
}

/// Wear bar color: green when fresh, yellow near the cliff, red past it.
fn wear_color(avg_wear: f64, theme: &Theme) -> Color32 {
    if avg_wear <= crate::domain::types::CLIFF_THRESHOLD {
        theme.accent_red_fg
    } else if avg_wear <= 0.55 {
        theme.accent_yellow_fg
    } else {
        theme.accent_green_fg
    }
}

/// The cliff panel: per-corner wear bars, remaining laps, cliff lap.
pub fn show_cliff(ui: &mut Ui, ctx: &PanelCtx) {
    let state = cliff_state(ctx.snap);
    let theme = ctx.theme;
    let chip = if ctx.snap.has_frame {
        Chip::Fresh
    } else {
        Chip::NoData
    };
    header(
        ui,
        theme,
        ctx.registry
            .get("cliff")
            .expect("cliff is a registry panel"),
        chip,
    );
    let color = wear_color(state.avg_wear, theme);
    // Four mini wear bars (FL FR RL RR).
    ui.horizontal(|ui| {
        for (index, wear) in state.wear.iter().enumerate() {
            let label = crate::domain::types::WHEEL_LABELS[index];
            ui.allocate_ui(Vec2::new(44.0, 26.0), |ui| {
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(label).size(9.0).color(theme.muted));
                    bar(ui, theme, *wear as f32, color);
                });
            });
        }
    });
    value_row(
        ui,
        theme,
        "avg wear",
        &format!("{:.0}%", state.avg_wear * 100.0),
        chip,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "rate",
        &format!(
            "{:.3}/lap {}",
            state.adjusted_rate,
            if state.rate_measured { "meas" } else { "base" }
        ),
        Chip::Estimated,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "remaining",
        &format!("{} laps", state.remaining_laps),
        Chip::Estimated,
        color,
    );
    value_row(
        ui,
        theme,
        "cliff",
        &if state.cliff_lap >= 999.0 {
            "none".to_string()
        } else {
            format!("{:.0} laps from now", state.cliff_laps_from_now)
        },
        Chip::Estimated,
        color,
    );
}

/// Compound panel state: fitted set, D-07 age window and wet advice.
#[derive(Debug, Clone, PartialEq)]
pub struct CompoundPanelState {
    /// Fitted compound.
    pub compound: Compound,
    /// Tyre age in laps (stint laps so far).
    pub tyre_age_laps: f64,
    /// D-07 temperature status of the set.
    pub temp_status: TempStatus,
    /// The compound's optimal window (low, high) in laps.
    pub window: (u32, u32),
    /// Wet-weather recommendation (None = stay on the fitted set).
    pub recommended: Option<Compound>,
}

/// Computes the compound state from the live frame and the open stint.
pub fn compound_state(snap: &Snapshot) -> CompoundPanelState {
    let compound = snap.frame.compound;
    let age = stint_age_laps(snap);
    CompoundPanelState {
        compound,
        tyre_age_laps: age,
        temp_status: temp_status(compound, age),
        window: crate::domain::tyre::temp_window(compound),
        recommended: recommended_wet_compound(snap.frame.wetness),
    }
}

/// Tyre age in laps: laps since the current stint started (or the last
/// detected lap's age when no stint is open).
fn stint_age_laps(snap: &Snapshot) -> f64 {
    if let Some(stint) = snap.open_stint.as_ref() {
        let laps = stint.end_lap.saturating_sub(stint.start_lap) + 1;
        return f64::from(laps);
    }
    snap.laps
        .last()
        .map(|lap| f64::from(lap.tyre_age))
        .unwrap_or(0.0)
}

/// D-07 status color.
fn status_color(status: TempStatus, theme: &Theme) -> Color32 {
    match status {
        TempStatus::Cold => theme.accent_blue_fg,
        TempStatus::Optimal => theme.accent_green_fg,
        TempStatus::Hot => theme.accent_yellow_fg,
        TempStatus::Degraded => theme.accent_red_fg,
    }
}

/// The compound panel: fitted set, age vs window, temp status, advice.
pub fn show_compound(ui: &mut Ui, ctx: &PanelCtx) {
    let state = compound_state(ctx.snap);
    let theme = ctx.theme;
    let chip = if ctx.snap.has_frame {
        Chip::Fresh
    } else {
        Chip::NoData
    };
    header(
        ui,
        theme,
        ctx.registry
            .get("compound")
            .expect("compound is a registry panel"),
        chip,
    );
    let color = status_color(state.temp_status, theme);
    value_row(
        ui,
        theme,
        "fitted",
        state.compound.as_str(),
        chip,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "age",
        &format!("{:.0} laps", state.tyre_age_laps),
        chip,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "window",
        &format!("{}-{} laps", state.window.0, state.window.1),
        Chip::Estimated,
        color,
    );
    value_row(
        ui,
        theme,
        "status",
        state.temp_status.as_str(),
        Chip::Estimated,
        color,
    );
    if let Some(recommended) = state.recommended {
        value_row(
            ui,
            theme,
            "advice",
            &format!("box to {}", recommended.as_str()),
            Chip::Estimated,
            theme.accent_blue_fg,
        );
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::test_support::synthetic_snapshot;

    /// Cliff state over the synthetic replay: worn set, measured rate,
    /// positive remaining life.
    #[test]
    fn cliff_state_over_synthetic_replay() {
        let snap = synthetic_snapshot(20);
        let state = cliff_state(&snap);
        assert!(state.avg_wear < 1.0 && state.avg_wear > 0.0);
        assert!(state.rate_measured, "recent laps give a measured rate");
        assert!(state.adjusted_rate > 0.0);
        assert!(state.remaining_laps > 0, "the race ends before the cliff");
        assert_eq!(state.wear.len(), 4);
    }

    /// Compound state tracks the fitted set and the D-07 window.
    #[test]
    fn compound_state_tracks_the_window() {
        let snap = synthetic_snapshot(20);
        let state = compound_state(&snap);
        assert_eq!(state.compound, snap.frame.compound);
        assert_eq!(
            state.window,
            crate::domain::tyre::temp_window(snap.frame.compound)
        );
        assert!(state.tyre_age_laps >= 0.0);
        assert!(
            state.recommended.is_none(),
            "dry demo race needs no wet advice"
        );
    }

    /// Empty snapshots degrade to fresh-set defaults (no panic).
    #[test]
    fn tyre_states_handle_empty_snapshots() {
        let snap = Snapshot::default();
        let cliff = cliff_state(&snap);
        assert!((cliff.avg_wear - 1.0).abs() < 1e-9);
        assert!(!cliff.rate_measured);
        let compound = compound_state(&snap);
        assert_eq!(compound.compound, Compound::Medium);
        assert_eq!(
            compound.temp_status,
            TempStatus::Optimal,
            "age 0 >= window low"
        );
    }
}
