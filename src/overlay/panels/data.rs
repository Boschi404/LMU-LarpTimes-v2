// src/overlay/panels/data.rs
//! Archive table panel: the recent-lap mini-table over the store page
//! (or the detected-lap fallback), newest first.

use eframe::egui;
use eframe::egui::Ui;

use super::{fmt_lap_time, header, value_row, Chip, PanelCtx};
use crate::overlay::snapshot::Snapshot;

/// Archive panel state (compact view of the store archive).
#[derive(Debug, Clone, PartialEq)]
pub struct ArchivePanelState {
    /// Recent rows (lap, time, fuel used, compound, valid).
    pub rows: Vec<(u32, Option<f64>, Option<f64>, Option<String>, bool)>,
    /// Total archived laps visible to the view.
    pub total: u64,
    /// Page descriptor ("1 / N" style) for the footer.
    pub page_label: String,
}

/// Computes the archive state from the cached mini-table.
pub fn archive_state(snap: &Snapshot) -> ArchivePanelState {
    let rows = snap
        .archive_rows
        .iter()
        .map(|row| {
            (
                row.lap_number,
                row.lap_time_s,
                row.fuel_used_l,
                row.compound.clone(),
                row.valid,
            )
        })
        .collect();
    let shown = snap.archive_rows.len().max(1) as u64;
    let pages = (snap.archive_total / shown.max(1)).max(1);
    ArchivePanelState {
        rows,
        total: snap.archive_total,
        page_label: format!("1 / {pages}"),
    }
}

/// The archive-table panel.
pub fn show_archive_table(ui: &mut Ui, ctx: &PanelCtx) {
    let state = archive_state(ctx.snap);
    let theme = ctx.theme;
    let chip = if state.total > 0 {
        Chip::Fresh
    } else {
        Chip::NoData
    };
    header(
        ui,
        theme,
        ctx.registry
            .get("archive-table")
            .expect("archive-table is a registry panel"),
        chip,
    );
    value_row(
        ui,
        theme,
        "archived laps",
        &format!("{}", state.total),
        chip,
        theme.text,
    );
    if state.rows.is_empty() {
        ui.label(
            egui::RichText::new("no laps stored yet")
                .size(9.5)
                .color(theme.muted),
        );
        return;
    }
    egui::Grid::new("archive-grid")
        .num_columns(4)
        .spacing([8.0, 2.0])
        .show(ui, |ui| {
            for (lap, time, fuel, compound, valid) in &state.rows {
                let color = if *valid {
                    theme.text_soft
                } else {
                    theme.accent_red_fg
                };
                ui.label(
                    egui::RichText::new(format!("L{lap}"))
                        .size(10.0)
                        .monospace()
                        .color(color),
                );
                ui.label(
                    egui::RichText::new(time.map(fmt_lap_time).unwrap_or_else(|| "--".to_string()))
                        .size(10.0)
                        .monospace()
                        .color(color),
                );
                ui.label(
                    egui::RichText::new(
                        fuel.map(|f| format!("-{f:.1} L"))
                            .unwrap_or_else(|| "--".to_string()),
                    )
                    .size(10.0)
                    .monospace()
                    .color(color),
                );
                ui.label(
                    egui::RichText::new(compound.clone().unwrap_or_else(|| "-".to_string()))
                        .size(10.0)
                        .color(theme.muted),
                );
                ui.end_row();
            }
        });
    ui.label(
        egui::RichText::new(format!("page {}", state.page_label))
            .size(9.0)
            .color(theme.muted),
    );
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::test_support::synthetic_snapshot;

    /// Over the synthetic replay the mini-table mirrors the newest laps
    /// (fallback source; the store page is wired in run_overlay).
    #[test]
    fn archive_mirrors_recent_laps() {
        let snap = synthetic_snapshot(20);
        let state = archive_state(&snap);
        assert_eq!(state.total, 20, "fallback total = detected laps");
        assert!(!state.rows.is_empty());
        assert!(state.rows.len() <= 8);
        assert_eq!(state.rows[0].0, 20, "newest first");
        assert!(state
            .rows
            .iter()
            .all(|(_, _, _, compound, _)| compound.is_some()));
        let laps: Vec<u32> = state.rows.iter().map(|(lap, _, _, _, _)| *lap).collect();
        let mut sorted = laps.clone();
        sorted.sort_by(|a, b| b.cmp(a));
        assert_eq!(laps, sorted);
    }

    /// Empty snapshots keep the panel computable (NO DATA).
    #[test]
    fn archive_handles_empty_snapshots() {
        let state = archive_state(&Snapshot::default());
        assert_eq!(state.total, 0);
        assert!(state.rows.is_empty());
        assert_eq!(state.page_label, "1 / 1");
    }
}
