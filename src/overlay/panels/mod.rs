// src/overlay/panels/mod.rs
//! Panel views: compact 3-4 value surfaces over the cached snapshot,
//! dispatched from the parsed registry (no hard-coded panel list in the
//! shell). Every value carries a data-quality chip (docs/UI-ARCH.md
//! section 2: FRESH/STALE/ESTIMATED/INVALID/NO DATA) and the header
//! carries the 16 px Lucide glyph + state dot.

use eframe::egui;
pub mod analysis;
pub mod conditions;
pub mod data;
pub mod handling;
pub mod pace;
pub mod session;
pub mod strategy;
pub mod tyres;
pub mod traffic;

use eframe::egui::{Color32, Ui, Vec2};

use super::icons;
use super::registry::{PanelDef, PanelRegistry};
use super::snapshot::Snapshot;
use super::tokens::Theme;

/// View context handed to every panel renderer.
pub struct PanelCtx<'a> {
    /// The cached snapshot (read-only; the UI never fits).
    pub snap: &'a Snapshot,
    /// Overlay theme (dark tokens subset).
    pub theme: &'a Theme,
    /// The parsed registry (drill-down labels, sizes).
    pub registry: &'a PanelRegistry,
}

/// Data-quality chip per the state flow in docs/UI-ARCH.md section 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chip {
    /// Live value, frame < 2 s old.
    Fresh,
    /// Cached value awaiting a refresh.
    Stale,
    /// Model output or estimated input.
    Estimated,
    /// Flagged lap / missing sensor.
    Invalid,
    /// Never observed.
    NoData,
}

impl Chip {
    /// Chip label (ASCII, per the contract tokens).
    pub fn label(self) -> &'static str {
        match self {
            Chip::Fresh => "FRESH",
            Chip::Stale => "STALE",
            Chip::Estimated => "ESTIMATED",
            Chip::Invalid => "INVALID",
            Chip::NoData => "NO DATA",
        }
    }

    /// Chip color from the theme accents.
    pub fn color(self, theme: &Theme) -> Color32 {
        match self {
            Chip::Fresh => theme.accent_green_fg,
            Chip::Stale => theme.accent_yellow_fg,
            Chip::Estimated => theme.accent_blue_fg,
            Chip::Invalid => theme.accent_red_fg,
            Chip::NoData => theme.muted,
        }
    }
}

/// Panel view dispatch by registry id. Returns false for ids without a
/// registered view (a registry entry added before its view lands).
pub fn render_panel(ui: &mut Ui, def: &PanelDef, ctx: &PanelCtx) -> bool {
    match def.id.as_str() {
        "fuel" => strategy::show_fuel(ui, ctx),
        "pit-window" => strategy::show_pit_window(ui, ctx),
        "race" => strategy::show_race(ui, ctx),
        "cliff" => tyres::show_cliff(ui, ctx),
        "compound" => tyres::show_compound(ui, ctx),
        "delta" => pace::show_delta(ui, ctx),
        "gap" => pace::show_gap(ui, ctx),
        "sectors" => pace::show_sectors(ui, ctx),
        "flag" => session::show_flag(ui, ctx),
        "practice" => session::show_practice(ui, ctx),
        "qualy" => session::show_qualy(ui, ctx),
        "voice" => session::show_voice(ui, ctx),
        "race-timeline" => session::show_race_timeline(ui, ctx),
        "grip-circle" => handling::show_grip_circle(ui, ctx),
        "corner-time-loss" => handling::show_corner_time_loss(ui, ctx),
        "degradation-fit" => analysis::show_degradation_fit(ui, ctx),
        "anomaly-scan" => analysis::show_anomaly_scan(ui, ctx),
        "weather" => conditions::show_weather(ui, ctx),
        "traffic-timeline" => traffic::show_traffic_timeline(ui, ctx),
        "archive-table" => data::show_archive_table(ui, ctx),
        _ => return false,
    }
    true
}

/// Whether a registry id has a registered view (dispatch mirror, kept in
/// sync with `render_panel` and asserted by the registry test).
pub fn has_view(panel_id: &str) -> bool {
    matches!(
        panel_id,
        "fuel"
            | "pit-window"
            | "race"
            | "cliff"
            | "compound"
            | "delta"
            | "gap"
            | "sectors"
            | "flag"
            | "practice"
            | "qualy"
            | "voice"
            | "race-timeline"
            | "grip-circle"
            | "corner-time-loss"
            | "degradation-fit"
            | "anomaly-scan"
            | "weather"
            | "traffic-timeline"
            | "archive-table"
    )
}

/// Draws the compact panel header: 16 px glyph, name, live state dot and
/// chip on the right.
pub(crate) fn header(ui: &mut Ui, theme: &Theme, def: &PanelDef, chip: Chip) {
    ui.horizontal(|ui| {
        let painter = ui.painter();
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
        icons::draw(painter, rect, icons::resolve_or_dot(&def.icon), theme.text_soft);
        ui.label(
            egui::RichText::new(&def.name)
                .size(12.0)
                .strong()
                .color(theme.text),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(chip.label())
                    .size(9.0)
                    .color(chip.color(theme)),
            );
            let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
            ui.painter()
                .circle_filled(dot.center(), 3.5, chip.color(theme));
        });
    });
    ui.add_space(2.0);
}

/// One compact value row: label left, mono value + chip right.
pub(crate) fn value_row(
    ui: &mut Ui,
    theme: &Theme,
    label: &str,
    value: &str,
    chip: Chip,
    color: Color32,
) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(label)
                .size(10.5)
                .color(theme.muted),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(chip.label())
                    .size(8.5)
                    .color(chip.color(theme)),
            );
            ui.label(egui::RichText::new(value).size(13.0).monospace().color(color));
        });
    });
}

/// A thin horizontal bar (fuel/wear/loss fractions).
pub(crate) fn bar(ui: &mut Ui, theme: &Theme, fraction: f32, color: Color32) {
    let fraction = fraction.clamp(0.0, 1.0);
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), 4.0),
        egui::Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect_filled(rect, 2.0, theme.hairline);
    if fraction > 0.0 {
        let fill = egui::Rect::from_min_size(rect.min, Vec2::new(rect.width() * fraction, 4.0));
        painter.rect_filled(fill, 2.0, color);
    }
}

/// Formats seconds as a signed delta ("+0.42" / "-0.31").
pub(crate) fn fmt_delta_s(seconds: f64) -> String {
    let sign = if seconds >= 0.0 { '+' } else { '-' };
    format!("{sign}{:.2}", seconds.abs())
}

/// Formats seconds as a race lap time ("3:34.530", or "34.530" under a
/// minute).
pub(crate) fn fmt_lap_time(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "--:--".to_string();
    }
    let total_millis = (seconds * 1000.0).round() as u64;
    let millis = total_millis % 1000;
    let total_seconds = total_millis / 1000;
    let mins = (total_seconds / 60) % 60;
    let secs = total_seconds % 60;
    let hours = total_seconds / 3600;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}.{millis:03}")
    } else if mins > 0 {
        format!("{mins}:{secs:02}.{millis:03}")
    } else {
        format!("{secs}.{millis:03}")
    }
}

/// Formats a seconds value without sign, one decimal.
pub(crate) fn fmt_secs(seconds: f64) -> String {
    if !seconds.is_finite() {
        return "--".to_string();
    }
    format!("{seconds:.1}")
}

/// Formats a value that may be missing ("--" for None).
pub(crate) fn fmt_opt_lap(seconds: Option<f64>) -> String {
    seconds.map(fmt_lap_time).unwrap_or_else(|| "--".to_string())
}

/// Formats a signed value that may be missing.
pub(crate) fn fmt_opt_delta(seconds: Option<f64>) -> String {
    seconds.map(fmt_delta_s).unwrap_or_else(|| "--".to_string())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Every registry entry has a registered view (dispatch + mirror in
    /// sync; adding a panel without a view fails this test).
    #[test]
    fn every_registry_panel_has_a_view() {
        let registry = PanelRegistry::embedded().unwrap();
        for panel in &registry.panels {
            assert!(
                has_view(&panel.id),
                "registry panel {} has no view arm",
                panel.id
            );
        }
        // And the mirror does not drift ahead of the dispatch.
        let known = [
            "fuel", "pit-window", "race", "cliff", "compound", "delta", "gap",
            "sectors", "flag", "practice", "qualy", "voice", "race-timeline",
            "grip-circle", "corner-time-loss", "degradation-fit",
            "anomaly-scan", "weather", "traffic-timeline", "archive-table",
        ];
        for id in known {
            assert!(has_view(id));
        }
        assert!(!has_view("does-not-exist"));
    }

    /// Lap-time formatting matches racing notation across ranges.
    #[test]
    fn lap_time_formatting() {
        assert_eq!(fmt_lap_time(34.53), "34.530");
        assert_eq!(fmt_lap_time(214.53), "3:34.530");
        assert_eq!(fmt_lap_time(3723.25), "1:02:03.250");
        assert_eq!(fmt_lap_time(-1.0), "--:--");
        assert_eq!(fmt_lap_time(f64::NAN), "--:--");
        assert_eq!(fmt_delta_s(0.424), "+0.42");
        assert_eq!(fmt_delta_s(-0.311), "-0.31");
        assert_eq!(fmt_secs(3.25), "3.2");
        assert_eq!(fmt_opt_lap(None), "--");
        assert_eq!(fmt_opt_delta(Some(-1.234)), "-1.23");
    }

    /// Chips map onto the theme accents in the documented order.
    #[test]
    fn chip_colors_follow_the_contract() {
        let theme = super::super::tokens::overlay_theme().unwrap();
        assert_eq!(Chip::Fresh.color(&theme), theme.accent_green_fg);
        assert_eq!(Chip::Stale.color(&theme), theme.accent_yellow_fg);
        assert_eq!(Chip::Estimated.color(&theme), theme.accent_blue_fg);
        assert_eq!(Chip::Invalid.color(&theme), theme.accent_red_fg);
        assert_eq!(Chip::NoData.color(&theme), theme.muted);
        assert_eq!(Chip::Fresh.label(), "FRESH");
        assert_eq!(Chip::NoData.label(), "NO DATA");
    }

    /// All twenty panel views render headless against an empty snapshot
    /// (no GPU, no panics) and against a replayed snapshot.
    #[test]
    fn all_views_render_headless() {
        let registry = PanelRegistry::embedded().unwrap();
        let theme = super::super::tokens::overlay_theme().unwrap();
        let empty = Snapshot::default();
        render_all(&registry, &theme, &empty);

        // And against a populated snapshot from the real synthetic replay.
        let populated = super::super::refresher::Refresher::new(None, Some(20));
        // A brief replay feeds a few laps through the cache.
        let mut populated = populated;
        let mut source = crate::telemetry::SyntheticSource::new(
            crate::telemetry::SyntheticConfig::default(),
        );
        for _ in 0..4000 {
            match source.next_frame() {
                Ok(Some(frame)) => {
                    populated.step(&frame);
                }
                _ => break,
            }
        }
        render_all(&registry, &theme, &populated.snapshot());
    }

    fn render_all(registry: &PanelRegistry, theme: &Theme, snap: &Snapshot) {
        let ctx = egui::Context::default();
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                for def in &registry.panels {
                    let panel_ctx = PanelCtx {
                        snap,
                        theme,
                        registry,
                    };
                    egui::Window::new(def.name.clone())
                        .id(egui::Id::new(&def.id))
                        .resizable(false)
                        .show(ctx, |ui| {
                            assert!(render_panel(ui, def, &panel_ctx));
                        });
                }
            });
        });
    }
}
