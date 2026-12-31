// src/overlay/app.rs
//! The eframe shell: a transparent, borderless, always-on-top overlay
//! window (ViewportBuilder per the contract; see `run_overlay` in
//! `super`) hosting the registry-driven panel windows plus a compact
//! settings surface.
//!
//! Click-through mechanism (documented contract): egui 0.38 forwards
//! `ViewportCommand::MousePassthrough` to the winit window's
//! `set_cursor_hittest(!passthrough)` inside egui-winit
//! (`apply_viewport_builder_to_window` + the command handler), so the
//! toggle is a pure egui call - no raw-window-handle plumbing needed.
//! While click-through is engaged the windows ignore the mouse entirely;
//! the global hotkey (default Ctrl+Alt+T) or the settings checkbox turns
//! it back off.

use eframe::egui;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{Color32, CornerRadius, Stroke, Vec2};

use super::hotkeys::{HotkeyAction, HotkeyManager};
use super::icons;
use super::panels::{render_panel, PanelCtx};
use super::profile::{save_profile, LayoutProfile};
use super::refresher::SharedSnapshot;
use super::registry::{PanelDef, PanelRegistry};
use super::tokens::Theme;

/// Repaint cadence for the overlay (matches the R-01 20 Hz frame pull).
const REPAINT_INTERVAL: Duration = Duration::from_millis(50);

/// The overlay application state.
pub struct OverlayApp {
    /// Overlay configuration (panels, hotkeys, profiles dir).
    cfg: super::OverlayConfig,
    /// Parsed panel registry.
    registry: PanelRegistry,
    /// Overlay theme (dark tokens).
    theme: Theme,
    /// Shared snapshot handle from the refresher thread.
    shared: SharedSnapshot,
    /// Global hotkey manager (kept alive for the bindings to fire).
    hotkeys: HotkeyManager,
    /// Hotkeys that failed to register (shown in settings).
    hotkey_failures: Vec<(HotkeyAction, String)>,
    /// Persisted layout profile.
    profile: LayoutProfile,
    /// Whether the profile needs a save.
    profile_dirty: bool,
    /// Master show/hide toggle (global hotkey target).
    show_all: bool,
    /// Click-through state (mirrors the winit cursor hittest).
    click_through: bool,
    /// Last profile save note for the settings surface.
    save_note: String,
}

impl OverlayApp {
    /// Builds the app and applies the overlay style to the context.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        cfg: super::OverlayConfig,
        registry: PanelRegistry,
        theme: Theme,
        shared: SharedSnapshot,
        hotkeys: HotkeyManager,
        hotkey_failures: Vec<(HotkeyAction, String)>,
        profile: LayoutProfile,
    ) -> Self {
        apply_style(&cc.egui_ctx, &theme);
        let click_through = profile.click_through_default;
        // Apply the initial click-through state on the first frame.
        cc.egui_ctx
            .send_viewport_cmd(egui::ViewportCommand::MousePassthrough(click_through));
        OverlayApp {
            cfg,
            registry,
            theme,
            shared,
            hotkeys,
            hotkey_failures,
            profile,
            profile_dirty: false,
            show_all: true,
            click_through,
            save_note: String::new(),
        }
    }

    /// Handles one hotkey action.
    fn handle_hotkey(&mut self, ctx: &egui::Context, action: HotkeyAction) {
        match action {
            HotkeyAction::ShowHide => self.show_all = !self.show_all,
            HotkeyAction::ClickThrough => self.set_click_through(ctx, !self.click_through),
            HotkeyAction::DashboardOverlay => super::open_dashboard_overlay(),
        }
    }

    /// Toggles click-through through the egui-winit winit bridge.
    fn set_click_through(&mut self, ctx: &egui::Context, enabled: bool) {
        self.click_through = enabled;
        ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(enabled));
    }

    /// Saves the layout profile (best-effort; the note is shown in
    /// settings because a failed save must never close the overlay).
    fn save_profile_now(&mut self) {
        match save_profile(&self.cfg.profiles_dir, &self.profile) {
            Ok(path) => {
                self.profile_dirty = false;
                self.save_note = format!("saved {}", path.display());
            }
            Err(e) => {
                self.save_note = format!("save failed: {e}");
            }
        }
    }

    /// Renders the compact settings surface (shell chrome, not a registry
    /// panel).
    fn show_settings(&mut self, ctx: &egui::Context, snap: &super::snapshot::Snapshot) {
        let theme = self.theme.clone();
        let registry = self.registry.clone();
        egui::Window::new("Overlay")
            .id(egui::Id::unique("overlay-settings"))
            .default_pos([24.0, 24.0])
            .default_size([260.0, 180.0])
            .collapsible(true)
            .frame(
                egui::Frame::default()
                    .fill(theme.overlay_panel)
                    .stroke(Stroke::new(1.0, theme.hairline))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(8.0),
            )
            .show(ctx, |ui| {
                // Header: glyph + source state dot + session chip.
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
                    icons::draw(
                        ui.painter(),
                        rect,
                        icons::resolve_or_dot("settings-2"),
                        theme.text_soft,
                    );
                    ui.label(
                        egui::RichText::new("LMU LarpTimes Overlay")
                            .size(12.0)
                            .strong()
                            .color(theme.text),
                    );
                    let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                    let (label, color) = if !snap.has_frame {
                        ("disconnected", theme.muted)
                    } else {
                        match snap.frame.session_state {
                            crate::domain::types::AppState::Live => ("live", theme.accent_green_fg),
                            crate::domain::types::AppState::Replay => {
                                ("replay", theme.accent_blue_fg)
                            }
                            _ => ("review", theme.accent_yellow_fg),
                        }
                    };
                    ui.painter().circle_filled(dot.center(), 3.5, color);
                    ui.label(egui::RichText::new(label).size(10.0).color(theme.text_soft));
                });
                ui.label(
                    egui::RichText::new(self.cfg.hotkeys.bindings_text())
                        .size(9.5)
                        .color(theme.muted),
                );
                for (action, error) in &self.hotkey_failures {
                    ui.label(
                        egui::RichText::new(format!("{action:?}: {error}"))
                            .size(9.0)
                            .color(theme.accent_yellow_fg),
                    );
                }
                ui.separator();

                let mut click_through = self.click_through;
                if ui.checkbox(&mut click_through, "click-through").changed() {
                    self.set_click_through(ctx, click_through);
                }
                ui.checkbox(&mut self.show_all, "show all panels");

                ui.separator();
                // Per-panel visibility, derived from the registry.
                ui.label(
                    egui::RichText::new(format!("panels ({} registered)", registry.panels.len()))
                        .size(10.0)
                        .color(theme.text_soft),
                );
                egui::ScrollArea::vertical()
                    .max_height(120.0)
                    .show(ui, |ui| {
                        for def in &registry.panels {
                            let mut visible = self.profile.is_visible(&def.id);
                            if ui.checkbox(&mut visible, &def.name).changed() {
                                self.profile.set_visible(&def.id, visible);
                                self.profile_dirty = true;
                            }
                        }
                    });

                ui.horizontal(|ui| {
                    if ui.button("save layout").clicked() {
                        self.save_profile_now();
                    }
                    ui.label(
                        egui::RichText::new(if self.profile_dirty {
                            "unsaved changes"
                        } else {
                            self.save_note.as_str()
                        })
                        .size(9.0)
                        .color(theme.muted),
                    );
                });
            });
    }

    /// Renders one panel window from the registry definition.
    fn show_panel_window(
        &mut self,
        ctx: &egui::Context,
        def: &PanelDef,
        snap: &super::snapshot::Snapshot,
    ) {
        let theme = self.theme.clone();
        let registry = self.registry.clone();
        let mut visible = self.profile.is_visible(&def.id);
        let frame = egui::Frame::default()
            .fill(theme.overlay_panel)
            .stroke(Stroke::new(1.0, theme.hairline))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(8.0);
        let mut window = egui::Window::new(def.name.clone())
            .id(egui::Id::unique(&def.id))
            .open(&mut visible)
            .resizable(true)
            .collapsible(true)
            .default_size(Vec2::from(def.size.default_size()))
            .frame(frame);
        if let Some([x, y]) = self.profile.position_of(&def.id) {
            window = window.current_pos([x, y]);
        }
        let response = window.show(ctx, |ui| {
            let panel_ctx = PanelCtx {
                snap,
                theme: &theme,
                registry: &registry,
            };
            render_panel(ui, def, &panel_ctx);
        });
        // Persist visibility and position as the user moves/toggles.
        if visible != self.profile.is_visible(&def.id) {
            self.profile.set_visible(&def.id, visible);
            self.profile_dirty = true;
        }
        if let Some(response) = response {
            let min = response.response.rect.min;
            let pos = [min.x, min.y];
            if self.profile.position_of(&def.id) != Some(pos) {
                self.profile.set_position(&def.id, pos);
                self.profile_dirty = true;
            }
        }
    }
}

impl eframe::App for OverlayApp {
    /// One overlay frame: poll hotkeys, refresh the cached snapshot and
    /// render the registry-driven windows. No model runs here (R-02).
    fn ui(&mut self, ui: &mut eframe::egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.frame(&ctx);
    }

    /// Transparent overlay background (the windows paint themselves).
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        egui::Color32::TRANSPARENT.to_normalized_gamma_f32()
    }
}

impl OverlayApp {
    /// The frame body (split from `ui` so hotkey/profile logic stays
    /// testable without a `Ui`).
    fn frame(&mut self, ctx: &egui::Context) {
        // 1. Global hotkeys (pressed events only).
        for action in self.hotkeys.poll() {
            self.handle_hotkey(ctx, action);
        }
        // 2. Repaint pacing keeps the overlay at the pull cadence.
        ctx.request_repaint_after(REPAINT_INTERVAL);
        // 3. Snapshot: clone the Arc pointer, then read (never fits).
        let snap = (**self
            .shared
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner()))
        .clone();
        // 4. Shell chrome + panels, in profile order over the registry.
        self.show_settings(ctx, &snap);
        if self.show_all {
            // Owned copies: show_panel_window needs &mut self while the
            // registry lives on self.
            let order: Vec<PanelDef> = self
                .registry
                .resolve_order(&self.cfg.panels)
                .into_iter()
                .cloned()
                .collect();
            for def in &order {
                self.show_panel_window(ctx, def, &snap);
            }
        }
        // 5. Profile persistence: on change and on close.
        let close_requested = ctx.input(|input| input.viewport().close_requested());
        if close_requested && self.profile_dirty {
            self.save_profile_now();
        }
        if self.profile_dirty {
            self.save_profile_now();
        }
    }
}

/// Applies the overlay theme to the egui style (compact text sizes,
/// translucent panel fill, hairline strokes).
fn apply_style(ctx: &egui::Context, theme: &Theme) {
    ctx.all_styles_mut(|style| {
        style.visuals = egui::Visuals::dark();
        style.visuals.panel_fill = Color32::TRANSPARENT;
        style.visuals.window_fill = theme.overlay_panel;
        style.visuals.window_stroke = Stroke::new(1.0, theme.hairline);
        style.visuals.window_corner_radius = CornerRadius::same(6);
        style.visuals.override_text_color = Some(theme.overlay_text);
        style.visuals.selection.bg_fill = theme.accent_blue_fg.gamma_multiply(0.35);
        style.visuals.selection.stroke = Stroke::new(1.0, theme.accent_blue_fg);
        style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, theme.hairline);
        style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, theme.text_soft);
        style.spacing.item_spacing = Vec2::new(4.0, 2.0);
        // Compact overlay type scale (tokens: body 13.5, small 12, mono).
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(13.5));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(12.0));
        style
            .text_styles
            .insert(egui::TextStyle::Small, egui::FontId::proportional(11.0));
        style
            .text_styles
            .insert(egui::TextStyle::Heading, egui::FontId::proportional(14.0));
        style
            .text_styles
            .insert(egui::TextStyle::Monospace, egui::FontId::monospace(12.0));
    });
}

/// Runs the overlay application (blocking; called from `run_overlay`).
pub fn run_app(
    cfg: super::OverlayConfig,
    registry: PanelRegistry,
    theme: Theme,
    shared: SharedSnapshot,
    hotkeys: HotkeyManager,
    hotkey_failures: Vec<(HotkeyAction, String)>,
    profile: LayoutProfile,
    stop_flag: Arc<AtomicBool>,
) -> Result<(), crate::error::AppError> {
    let viewport = egui::ViewportBuilder::default()
        // Transparent + borderless + always-on-top overlay per the
        // UI-ARCH overlay contract; the exact builder names in egui 0.38
        // are with_transparent (not with_translucent) and
        // with_always_on_top (WindowLevel::AlwaysOnTop).
        .with_transparent(true)
        .with_always_on_top()
        .with_decorations(false)
        .with_resizable(true)
        .with_inner_size(cfg.window_size)
        .with_title("LMU LarpTimes Overlay");
    let native = eframe::NativeOptions {
        viewport,
        centered: false,
        // persist_window keeps its default (true); profiles own the layout.
        ..eframe::NativeOptions::default()
    };
    let app_name = "LMU LarpTimes Overlay";
    let result = eframe::run_native(
        app_name,
        native,
        Box::new(move |cc| {
            Ok(Box::new(OverlayApp::new(
                cc,
                cfg,
                registry,
                theme,
                shared,
                hotkeys,
                hotkey_failures,
                profile,
            )))
        }),
    );
    // The window closed: stop the refresher thread before returning.
    stop_flag.store(true, Ordering::Relaxed);
    result.map_err(|e| crate::error::AppError::Config(format!("eframe window: {e}")))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// The style application runs headless and produces a themed style
    /// (translucent window fill from the tokens, compact body text).
    #[test]
    fn apply_style_themes_the_context() {
        let ctx = egui::Context::default();
        let theme = super::super::tokens::overlay_theme().unwrap();
        apply_style(&ctx, &theme);
        let style = ctx.style_of(egui::Theme::Dark);
        assert_eq!(style.visuals.window_fill, theme.overlay_panel);
        assert_eq!(style.visuals.override_text_color, Some(theme.overlay_text));
        assert!(style.spacing.item_spacing.x < 8.0);
    }

    /// The repaint cadence honors the R-01 alignment (>= 50 ms).
    #[test]
    fn repaint_interval_meets_the_floor() {
        assert!(REPAINT_INTERVAL >= Duration::from_millis(50));
        assert_eq!(REPAINT_INTERVAL, Duration::from_millis(50));
    }
}
