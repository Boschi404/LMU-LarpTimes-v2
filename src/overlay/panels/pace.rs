// src/overlay/panels/pace.rs
//! Pace panels: delta to the reference lap, live gaps and the
//! micro-sector strip over the composed optimal lap.

use eframe::egui;
use eframe::egui::{Ui, Vec2};

use super::{fmt_delta_s, fmt_lap_time, header, value_row, Chip, PanelCtx};
use crate::overlay::snapshot::Snapshot;

/// Delta panel state (lap-level delta vs the best reference; the live
/// in-lap delta needs the sector stream and lands with the SHM adapter).
#[derive(Debug, Clone, PartialEq)]
pub struct DeltaPanelState {
    /// Delta of the last lap vs the best lap (None = no reference yet).
    pub delta_to_best_s: Option<f64>,
    /// Current 0-based sector index.
    pub sector_index: i32,
    /// Elapsed time of the lap in progress.
    pub current_lap_time_s: f64,
    /// Best lap of the session.
    pub best_lap_s: Option<f64>,
    /// Last completed lap.
    pub last_lap_s: Option<f64>,
}

/// Computes the delta state from the cached snapshot.
pub fn delta_state(snap: &Snapshot) -> DeltaPanelState {
    let last = (snap.frame.last_lap_time > 0.0).then_some(snap.frame.last_lap_time);
    DeltaPanelState {
        delta_to_best_s: last.zip(snap.best_lap_s).map(|(last, best)| last - best),
        sector_index: snap.frame.sector_index,
        current_lap_time_s: snap.frame.current_lap_time,
        best_lap_s: snap.best_lap_s,
        last_lap_s: last,
    }
}

/// The delta panel: delta vs best, sector, live lap time.
pub fn show_delta(ui: &mut Ui, ctx: &PanelCtx) {
    let state = delta_state(ctx.snap);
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
            .get("delta")
            .expect("delta is a registry panel"),
        chip,
    );
    let (delta_color, delta_chip) = match state.delta_to_best_s {
        Some(delta) if delta <= 0.05 => (theme.accent_green_fg, Chip::Estimated),
        Some(delta) if delta <= 0.5 => (theme.accent_yellow_fg, Chip::Estimated),
        Some(_) => (theme.accent_red_fg, Chip::Estimated),
        None => (theme.muted, Chip::NoData),
    };
    value_row(
        ui,
        theme,
        "vs best",
        &fmt_delta_of(state.delta_to_best_s),
        delta_chip,
        delta_color,
    );
    value_row(
        ui,
        theme,
        "sector",
        &format!("{}", state.sector_index + 1),
        chip,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "lap time",
        &fmt_lap_time(state.current_lap_time_s),
        chip,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "best",
        &fmt_lap_of(state.best_lap_s),
        Chip::Fresh,
        theme.accent_green_fg,
    );
}

fn fmt_delta_of(delta: Option<f64>) -> String {
    delta.map(fmt_delta_s).unwrap_or_else(|| "--".to_string())
}

fn fmt_lap_of(seconds: Option<f64>) -> String {
    seconds
        .map(fmt_lap_time)
        .unwrap_or_else(|| "--".to_string())
}

/// Gap panel state: position plus gaps (real gap data lands with the SHM
/// traffic adapter; the chip must say NO DATA until then).
#[derive(Debug, Clone, PartialEq)]
pub struct GapPanelState {
    /// 1-based race position (0 = unknown).
    pub position: u32,
    /// Gap to the car ahead (None until a traffic source exists).
    pub gap_ahead_s: Option<f64>,
    /// Gap to the car behind (None until a traffic source exists).
    pub gap_behind_s: Option<f64>,
    /// Whether a slower car ahead is blocking.
    pub in_traffic: Option<bool>,
    /// Human advice from the traffic report, when cars exist.
    pub advice: Option<String>,
}

/// Computes the gap state (traffic gaps only when the report has cars).
pub fn gap_state(snap: &Snapshot) -> GapPanelState {
    GapPanelState {
        position: snap.frame.position,
        gap_ahead_s: snap.traffic.ahead.as_ref().map(|car| car.gap_s),
        gap_behind_s: snap.traffic.behind.as_ref().map(|car| car.gap_s),
        in_traffic: (!snap.traffic.cars.is_empty()).then_some(snap.traffic.in_traffic),
        advice: (!snap.traffic.cars.is_empty()).then_some(snap.traffic.advice.clone()),
    }
}

/// The gap panel: position + gaps with honest NO DATA chips.
pub fn show_gap(ui: &mut Ui, ctx: &PanelCtx) {
    let state = gap_state(ctx.snap);
    let theme = ctx.theme;
    let chip = if ctx.snap.has_frame {
        Chip::Fresh
    } else {
        Chip::NoData
    };
    header(
        ui,
        theme,
        ctx.registry.get("gap").expect("gap is a registry panel"),
        chip,
    );
    value_row(
        ui,
        theme,
        "position",
        &if state.position > 0 {
            format!("P{}", state.position)
        } else {
            "--".to_string()
        },
        chip,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "ahead",
        &fmt_delta_of(state.gap_ahead_s),
        Chip::NoData,
        theme.muted,
    );
    value_row(
        ui,
        theme,
        "behind",
        &fmt_delta_of(state.gap_behind_s),
        Chip::NoData,
        theme.muted,
    );
    if let Some(advice) = state.advice {
        ui.label(egui::RichText::new(advice).size(9.5).color(theme.text_soft));
    } else {
        ui.label(
            egui::RichText::new("gap data lands with the SHM traffic adapter")
                .size(9.5)
                .color(theme.muted),
        );
    }
}

/// Micro-sector strip state: per-index delta of the last valid lap against
/// the composed optimal lap (ESTIMATED until real sector streams exist).
#[derive(Debug, Clone, PartialEq)]
pub struct SectorsPanelState {
    /// Number of micro-sectors on the map.
    pub count: usize,
    /// Composed optimal lap time (sum of best micro-sectors).
    pub optimal_lap_s: Option<f64>,
    /// Positive-delta sum of the last valid lap vs the optimal.
    pub time_lost_s: Option<f64>,
    /// Per-index deltas (index, delta seconds) for the strip.
    pub deltas: Vec<(usize, f64)>,
    /// Whether the optimal lap spans more than one lap (unattainable).
    pub composed: bool,
}

/// Computes the sector strip state.
pub fn sectors_state(snap: &Snapshot) -> SectorsPanelState {
    let Some(optimal) = snap.optimal.as_ref() else {
        return SectorsPanelState {
            count: snap.map.micro_sectors,
            optimal_lap_s: None,
            time_lost_s: None,
            deltas: Vec::new(),
            composed: false,
        };
    };
    let last = snap.laps.iter().rev().find(|lap| lap.valid);
    let deltas: Vec<(usize, f64)> = last
        .and_then(|lap| lap.sector_times.ms.as_ref())
        .map(|ms| {
            ms.iter()
                .enumerate()
                .map(|(index, &t)| {
                    let best = optimal.best.get(index).copied().unwrap_or(t);
                    (index, t - best)
                })
                .collect()
        })
        .unwrap_or_default();
    let time_lost = deltas.iter().map(|(_, delta)| delta.max(0.0)).sum::<f64>();
    SectorsPanelState {
        count: optimal.best.len(),
        optimal_lap_s: Some(optimal.theoretical_best_s),
        time_lost_s: (!deltas.is_empty()).then_some(time_lost),
        deltas,
        composed: optimal.composed,
    }
}

/// The micro-sector strip panel: 24 segments colored by delta.
pub fn show_sectors(ui: &mut Ui, ctx: &PanelCtx) {
    let state = sectors_state(ctx.snap);
    let theme = ctx.theme;
    let chip = if state.optimal_lap_s.is_some() {
        Chip::Estimated
    } else {
        Chip::NoData
    };
    header(
        ui,
        theme,
        ctx.registry
            .get("sectors")
            .expect("sectors is a registry panel"),
        chip,
    );
    // The strip: one segment per micro-sector, green/red by delta.
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 10.0), egui::Sense::hover());
    let painter = ui.painter();
    if state.deltas.is_empty() {
        painter.rect_filled(rect, 2.0, theme.hairline);
    } else {
        let count = state.deltas.len().max(1) as f32;
        let segment_w = rect.width() / count;
        for (index, delta) in &state.deltas {
            let color = if *delta <= 0.0 {
                theme.accent_green_fg
            } else if *delta <= 0.05 {
                theme.accent_yellow_fg
            } else {
                theme.accent_red_fg
            };
            let min = egui::Pos2::new(rect.min.x + *index as f32 * segment_w, rect.min.y);
            let size = Vec2::new((segment_w - 1.0).max(1.0), rect.height());
            painter.rect_filled(egui::Rect::from_min_size(min, size), 1.0, color);
        }
    }
    value_row(
        ui,
        theme,
        "micro sectors",
        &format!("{}", state.count),
        chip,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "optimal",
        &state
            .optimal_lap_s
            .map(fmt_lap_time)
            .unwrap_or_else(|| "--".to_string()),
        Chip::Estimated,
        theme.accent_green_fg,
    );
    value_row(
        ui,
        theme,
        "lost",
        &state
            .time_lost_s
            .map(|lost| fmt_delta_s(lost))
            .unwrap_or_else(|| "--".to_string()),
        Chip::Estimated,
        theme.accent_red_fg,
    );
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::test_support::synthetic_snapshot;

    /// Delta state over the synthetic replay: a best reference exists and
    /// the last-lap delta is small (consistent synthetic pace).
    #[test]
    fn delta_state_over_synthetic_replay() {
        let snap = synthetic_snapshot(20);
        let state = delta_state(&snap);
        assert!(state.best_lap_s.is_some());
        assert!(state.last_lap_s.is_some());
        let delta = state.delta_to_best_s.expect("reference exists");
        assert!(delta.abs() < 3.0, "consistent pace, got {delta}");
        assert!((0..=2).contains(&state.sector_index));
    }

    /// Gap state is honest: position fresh, gaps NO DATA.
    #[test]
    fn gap_state_is_honest_without_a_traffic_source() {
        let snap = synthetic_snapshot(20);
        let state = gap_state(&snap);
        assert!(state.position > 0);
        assert_eq!(state.gap_ahead_s, None);
        assert_eq!(state.gap_behind_s, None);
        assert_eq!(state.in_traffic, None);
        assert!(state.advice.is_none());
    }

    /// Sector strip composes from the estimated micro-sectors and sums the
    /// positive deltas of the last valid lap.
    #[test]
    fn sector_strip_composes_and_sums_losses() {
        let snap = synthetic_snapshot(20);
        let state = sectors_state(&snap);
        assert_eq!(state.count, 24, "the Sarthe map has 24 micro-sectors");
        assert!(state.optimal_lap_s.is_some());
        assert!(state.deltas.len() == 24);
        assert!(state.time_lost_s.is_some());
        assert!(state.time_lost_s.unwrap() >= 0.0);
        assert!(state.composed, "best sectors span laps");
    }

    /// Empty snapshots keep the pace panels computable.
    #[test]
    fn pace_states_handle_empty_snapshots() {
        let snap = Snapshot::default();
        assert_eq!(delta_state(&snap).delta_to_best_s, None);
        assert_eq!(gap_state(&snap).position, 0);
        let sectors = sectors_state(&snap);
        assert_eq!(sectors.optimal_lap_s, None);
        assert!(sectors.deltas.is_empty());
    }
}
