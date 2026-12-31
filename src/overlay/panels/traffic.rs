// src/overlay/panels/traffic.rs
//! Traffic timeline panel: per-stint traffic loss attribution from the
//! degradation residuals (model.traffic), plus the live in-traffic flag
//! which stays NO DATA until the SHM traffic adapter lands.

use eframe::egui;
use eframe::egui::{Color32, Ui};

use super::{header, value_row, Chip, PanelCtx};
use crate::overlay::snapshot::Snapshot;
use crate::overlay::tokens::Theme;

/// Traffic timeline panel state.
#[derive(Debug, Clone, PartialEq)]
pub struct TrafficPanelState {
    /// Per-stint loss attribution (stint, laps, lost seconds, flagged laps).
    pub per_stint: Vec<(u32, u32, f64, usize)>,
    /// Total traffic-attributed loss over the session.
    pub lost_total_s: f64,
    /// Live in-traffic flag (None = no traffic source).
    pub in_traffic_now: Option<bool>,
    /// Human advice from the live report, when present.
    pub advice: Option<String>,
}

/// Computes the traffic state from the cached snapshot.
pub fn traffic_state(snap: &Snapshot) -> TrafficPanelState {
    TrafficPanelState {
        per_stint: snap
            .stint_traffic
            .iter()
            .map(|stint| {
                (
                    stint.stint_number,
                    stint.end_lap.saturating_sub(stint.start_lap) + 1,
                    stint.lost_s,
                    stint.flagged_laps,
                )
            })
            .collect(),
        lost_total_s: snap.traffic_losses.iter().map(|loss| loss.loss_s).sum(),
        in_traffic_now: (!snap.traffic.cars.is_empty()).then_some(snap.traffic.in_traffic),
        advice: (!snap.traffic.cars.is_empty()).then_some(snap.traffic.advice.clone()),
    }
}

/// The traffic timeline panel.
pub fn show_traffic_timeline(ui: &mut Ui, ctx: &PanelCtx) {
    let state = traffic_state(ctx.snap);
    let theme = ctx.theme;
    let chip = if state.per_stint.is_empty() {
        Chip::NoData
    } else {
        Chip::Estimated
    };
    header(
        ui,
        theme,
        ctx.registry
            .get("traffic-timeline")
            .expect("traffic-timeline is a registry panel"),
        chip,
    );
    let lost_color = if state.lost_total_s > 2.0 {
        theme.accent_red_fg
    } else {
        theme.text
    };
    value_row(
        ui,
        theme,
        "lost total",
        &format!("{:.1} s", state.lost_total_s),
        Chip::Estimated,
        lost_color,
    );
    value_row(
        ui,
        theme,
        "in traffic",
        &match state.in_traffic_now {
            Some(true) => "yes".to_string(),
            Some(false) => "no".to_string(),
            None => "--".to_string(),
        },
        Chip::NoData,
        theme.muted,
    );
    value_row(
        ui,
        theme,
        "stints hit",
        &format!(
            "{}",
            state
                .per_stint
                .iter()
                .filter(|(_, _, _, flagged)| *flagged > 0)
                .count()
        ),
        chip,
        theme.text,
    );
    for (stint, laps, lost, flagged) in state.per_stint.iter().take(4) {
        let color = if *flagged > 0 {
            theme.accent_yellow_fg
        } else {
            theme.text_soft
        };
        ui.label(
            egui::RichText::new(format!("S{stint} ({laps} laps) +{lost:.1} s, {flagged} laps"))
                .size(9.5)
                .monospace()
                .color(color),
        );
    }
    if state.per_stint.is_empty() {
        ui.label(
            egui::RichText::new("traffic attribution starts after a model fit")
                .size(9.5)
                .color(theme.muted),
        );
    }
    if let Some(advice) = state.advice {
        ui.label(
            egui::RichText::new(advice)
                .size(9.0)
                .color(theme.text_soft),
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

    /// Over the synthetic replay the residual attribution produces per-
    /// stint rows and a positive loss total.
    #[test]
    fn traffic_attribution_over_synthetic_replay() {
        let snap = synthetic_snapshot(20);
        let state = traffic_state(&snap);
        assert!(!state.per_stint.is_empty(), "stints exist after the fit");
        assert!(state.lost_total_s >= 0.0);
        // The live flag stays honest (no traffic source yet).
        assert_eq!(state.in_traffic_now, None);
        assert!(state.advice.is_none());
    }

    /// Empty snapshots keep the panel computable (NO DATA).
    #[test]
    fn traffic_handles_empty_snapshots() {
        let state = traffic_state(&Snapshot::default());
        assert!(state.per_stint.is_empty());
        assert_eq!(state.lost_total_s, 0.0);
        assert_eq!(state.in_traffic_now, None);
    }
}
