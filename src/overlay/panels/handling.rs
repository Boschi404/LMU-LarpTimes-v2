// src/overlay/panels/handling.rs
//! Handling panels: the 4-corner grip circle (drawn as egui Painter
//! vectors with understeer/oversteer classification) and the corner
//! time-loss ranking with coaching hints.

use eframe::egui;
use eframe::egui::{Color32, Ui, Vec2};

use super::{header, value_row, Chip, PanelCtx};
use crate::domain::handling::{BalanceSummary, CornerLoss, GripCircle, PhaseVerdict};
use crate::overlay::snapshot::Snapshot;
use crate::overlay::tokens::Theme;

/// Grip circle panel state (already computed by the refresher; this is
/// the compact view projection).
#[derive(Debug, Clone, PartialEq)]
pub struct GripPanelState {
    /// Per-corner grip (0-1), FL FR RL RR order.
    pub corner_grip: [f64; 4],
    /// Corner labels.
    pub labels: [&'static str; 4],
    /// Per-phase balance verdicts.
    pub phases: Vec<PhaseVerdict>,
    /// Whole-car balance (front minus rear grip).
    pub balance: f64,
    /// Folded summary (understeer/oversteer/balanced).
    pub summary: BalanceSummary,
    /// Mean grip across corners.
    pub total: f64,
    /// Index of the weakest corner.
    pub worst_corner: usize,
}

/// Computes the grip panel state from the cached circle.
pub fn grip_state(snap: &Snapshot) -> GripPanelState {
    let circle = &snap.circle;
    let mut corner_grip = [0.0; 4];
    for (slot, corner) in corner_grip.iter_mut().zip(&circle.corners) {
        *slot = corner.grip;
    }
    let mut labels = ["FL", "FR", "RL", "RR"];
    for (slot, corner) in labels.iter_mut().zip(&circle.corners) {
        *slot = corner.label.as_str();
    }
    GripPanelState {
        corner_grip,
        labels,
        phases: circle.phases.clone(),
        balance: circle.balance,
        summary: circle.summary,
        total: circle.total,
        worst_corner: circle.worst_corner,
    }
}

/// Grip value color: red at low grip, yellow mid, green at high grip.
fn grip_color(grip: f64, theme: &Theme) -> Color32 {
    if grip < 0.72 {
        theme.accent_red_fg
    } else if grip < 0.88 {
        theme.accent_yellow_fg
    } else {
        theme.accent_green_fg
    }
}

/// Draws the 4-corner grip circle: wheels around a car silhouette, circle
/// radius proportional to grip, axle lines and the balance classification.
fn draw_circle(ui: &mut Ui, theme: &Theme, state: &GripPanelState) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), 108.0),
        egui::Sense::hover(),
    );
    let painter = ui.painter();
    let center = rect.center();
    let radius_x = rect.width().min(150.0) * 0.30;
    let radius_y = 34.0;

    // Car silhouette (rounded rectangle, hairline).
    let body = egui::Rect::from_center_size(
        center,
        Vec2::new(radius_x * 2.0 + 18.0, radius_y * 2.0 - 8.0),
    );
    painter.rect_stroke(
        body,
        6.0,
        egui::Stroke::new(1.0, theme.hairline),
        egui::StrokeKind::Inside,
    );

    // Wheel layout: FL FR top, RL RR bottom (x mirrors the car).
    let positions = [
        (-radius_x, -radius_y),
        (radius_x, -radius_y),
        (-radius_x, radius_y),
        (radius_x, radius_y),
    ];
    for (index, (dx, dy)) in positions.iter().enumerate() {
        let grip = state.corner_grip[index] as f32;
        let pos = egui::Pos2::new(center.x + dx, center.y + dy);
        let radius = 7.0 + 5.0 * grip;
        let color = grip_color(state.corner_grip[index], theme);
        painter.circle_filled(pos, radius, color.gamma_multiply(0.35));
        painter.circle_stroke(pos, radius, egui::Stroke::new(1.5, color));
        painter.label(
            pos + egui::vec2(0.0, radius + 8.0),
            egui::RichText::new(format!(
                "{} {:.2}",
                state.labels[index], state.corner_grip[index]
            ))
            .size(8.5)
            .monospace()
            .color(theme.text_soft)
            .into(),
        );
    }
}

/// The grip circle panel: corner gauges + phase verdicts + summary.
pub fn show_grip_circle(ui: &mut Ui, ctx: &PanelCtx) {
    let state = grip_state(ctx.snap);
    let theme = ctx.theme;
    let chip = if ctx.snap.has_frame { Chip::Fresh } else { Chip::NoData };
    header(
        ui,
        theme,
        ctx.registry
            .get("grip-circle")
            .expect("grip-circle is a registry panel"),
        chip,
    );
    draw_circle(ui, theme, &state);
    let summary_color = match state.summary {
        BalanceSummary::Understeer => theme.accent_blue_fg,
        BalanceSummary::Oversteer => theme.accent_yellow_fg,
        BalanceSummary::Balanced => theme.accent_green_fg,
    };
    value_row(
        ui,
        theme,
        "balance",
        &format!("{:.3} {}", state.balance, state.summary.as_str()),
        Chip::Estimated,
        summary_color,
    );
    value_row(
        ui,
        theme,
        "total grip",
        &format!("{:.2}", state.total),
        Chip::Estimated,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "worst",
        &format!("{} {:.2}", state.labels[state.worst_corner], state.corner_grip[state.worst_corner]),
        Chip::Estimated,
        grip_color(state.corner_grip[state.worst_corner], theme),
    );
    for phase in &state.phases {
        let color = match phase.verdict {
            crate::domain::handling::PhaseBalance::Understeer => theme.accent_blue_fg,
            crate::domain::handling::PhaseBalance::Oversteer => theme.accent_yellow_fg,
            crate::domain::handling::PhaseBalance::Neutral => theme.text_soft,
        };
        ui.label(
            egui::RichText::new(format!(
                "{} {:+.3} {}",
                phase.phase.as_str(),
                phase.balance,
                phase.verdict.as_str()
            ))
            .size(9.5)
            .monospace()
            .color(color),
        );
    }
}

/// Corner time-loss panel state: the ranked losses with hints.
#[derive(Debug, Clone, PartialEq)]
pub struct CornerLossState {
    /// Ranked corner losses (already sorted by the domain, loss desc).
    pub ranking: Vec<CornerLoss>,
    /// Reference lap the ranking came from.
    pub reference_lap: Option<u32>,
}

/// Computes the corner-loss state (top 4 kept for the compact view).
pub fn corner_loss_state(snap: &Snapshot) -> CornerLossState {
    CornerLossState {
        ranking: snap.corner_losses.iter().take(4).cloned().collect(),
        reference_lap: snap
            .laps
            .iter()
            .rev()
            .find(|lap| lap.valid)
            .map(|lap| lap.lap_number),
    }
}

/// The corner time-loss panel: ranked list with truncated hints.
pub fn show_corner_time_loss(ui: &mut Ui, ctx: &PanelCtx) {
    let state = corner_loss_state(ctx.snap);
    let theme = ctx.theme;
    let chip = if state.ranking.is_empty() {
        Chip::NoData
    } else {
        Chip::Estimated
    };
    header(
        ui,
        theme,
        ctx.registry
            .get("corner-time-loss")
            .expect("corner-time-loss is a registry panel"),
        chip,
    );
    if let Some(lap) = state.reference_lap {
        ui.label(
            egui::RichText::new(format!("vs lap {lap}"))
                .size(9.0)
                .color(theme.muted),
        );
    }
    if state.ranking.is_empty() {
        ui.label(
            egui::RichText::new("no valid lap with sector data yet")
                .size(9.5)
                .color(theme.muted),
        );
        return;
    }
    egui::Grid::new("corner-loss-grid")
        .num_columns(3)
        .spacing([8.0, 2.0])
        .show(ui, |ui| {
            for loss in &state.ranking {
                let color = if loss.loss_s <= 0.05 {
                    theme.accent_green_fg
                } else if loss.loss_s <= 0.4 {
                    theme.accent_yellow_fg
                } else {
                    theme.accent_red_fg
                };
                ui.label(
                    egui::RichText::new(&loss.name)
                        .size(10.5)
                        .color(theme.text),
                );
                ui.label(
                    egui::RichText::new(format!("+{:.2} s", loss.loss_s))
                        .size(10.5)
                        .monospace()
                        .color(color),
                );
                ui.label(
                    egui::RichText::new(shorten(&loss.hint, 34))
                        .size(9.0)
                        .color(theme.text_soft)
                        .into(),
                )
                .on_hover_text(&loss.hint);
                ui.end_row();
            }
        });
}

/// Shortens a hint for the compact row (full text on hover).
fn shorten(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let cut: String = text.chars().take(max_chars).collect();
    format!("{cut}...")
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::test_support::synthetic_snapshot;

    /// Grip circle state mirrors the domain circle (order, phases, worst).
    #[test]
    fn grip_state_mirrors_the_domain_circle() {
        let snap = synthetic_snapshot(20);
        let state = grip_state(&snap);
        assert_eq!(state.corner_grip.len(), 4);
        assert_eq!(state.labels, ["FL", "FR", "RL", "RR"]);
        assert_eq!(state.phases.len(), 3);
        assert!(state.total > 0.0 && state.total <= 1.0);
        assert!(state.worst_corner < 4);
        assert!(state.summary != BalanceSummary::Understeer || state.balance < 0.0);
    }

    /// Corner ranking surfaces the highest-loss corner first with hints.
    #[test]
    fn corner_ranking_is_sorted_with_hints() {
        let snap = synthetic_snapshot(20);
        let state = corner_loss_state(&snap);
        assert!(!state.ranking.is_empty());
        assert!(state.reference_lap.is_some());
        for pair in state.ranking.windows(2) {
            assert!(
                pair[0].loss_s >= pair[1].loss_s,
                "ranking must be loss-descending"
            );
        }
        assert!(state.ranking.iter().all(|loss| !loss.hint.is_empty()));
        assert!(state.ranking.len() <= 4, "compact view keeps the top 4");
    }

    /// The hint shortener keeps short text intact and truncates long text.
    #[test]
    fn hint_shortening() {
        assert_eq!(shorten("short", 10), "short");
        let long = "a".repeat(50);
        let cut = shorten(&long, 10);
        assert!(cut.ends_with("..."));
        assert_eq!(cut.chars().count(), 13);
    }

    /// Empty snapshots keep the handling panels computable.
    #[test]
    fn handling_states_handle_empty_snapshots() {
        let snap = Snapshot::default();
        let grip = grip_state(&snap);
        assert!((grip.total - 1.0).abs() < 1e-9, "fresh tyres full grip");
        assert_eq!(grip.summary, BalanceSummary::Balanced);
        assert!(corner_loss_state(&snap).ranking.is_empty());
    }
}
