// src/overlay/panels/session.rs
//! Session panels: flag state, practice and qualifying summaries, the
//! voice/audio settings surface and the race-director timeline view.

use eframe::egui;
use eframe::egui::{Color32, Ui};

use super::{fmt_lap_time, header, value_row, Chip, PanelCtx};
use crate::domain::types::{AppState, SessionType};
use crate::overlay::snapshot::Snapshot;
use crate::overlay::tokens::Theme;

/// Derived flag state (documented heuristic until a flag stream lands
/// with the SHM adapter: pit lane -> blue, wet -> yellow, else green).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlagKind {
    /// Track clear.
    Green,
    /// Caution (wet track heuristic).
    Yellow,
    /// Pit lane active.
    Blue,
    /// Unknown (no frame).
    Unknown,
}

impl FlagKind {
    /// ASCII label.
    pub fn as_str(self) -> &'static str {
        match self {
            FlagKind::Green => "green",
            FlagKind::Yellow => "yellow",
            FlagKind::Blue => "blue",
            FlagKind::Unknown => "unknown",
        }
    }
}

/// Flag panel state.
#[derive(Debug, Clone, PartialEq)]
pub struct FlagPanelState {
    /// Derived flag state.
    pub flag: FlagKind,
    /// Session kind.
    pub session_type: SessionType,
    /// App session state (live/replay/review/disconnected).
    pub session_state: AppState,
}

/// Computes the flag state from the live frame.
pub fn flag_state(snap: &Snapshot) -> FlagPanelState {
    let flag = if !snap.has_frame {
        FlagKind::Unknown
    } else if snap.frame.in_pit || snap.frame.pit_state != crate::domain::types::PitState::None {
        FlagKind::Blue
    } else if snap.frame.wetness > crate::domain::weather_radar::WETNESS_DAMP_THRESHOLD {
        FlagKind::Yellow
    } else {
        FlagKind::Green
    };
    FlagPanelState {
        flag,
        session_type: snap.frame.session_type,
        session_state: snap.frame.session_state,
    }
}

/// Flag color.
fn flag_color(flag: FlagKind, theme: &Theme) -> Color32 {
    match flag {
        FlagKind::Green => theme.accent_green_fg,
        FlagKind::Yellow => theme.accent_yellow_fg,
        FlagKind::Blue => theme.accent_blue_fg,
        FlagKind::Unknown => theme.muted,
    }
}

/// The flag panel: flag state, session type, session state.
pub fn show_flag(ui: &mut Ui, ctx: &PanelCtx) {
    let state = flag_state(ctx.snap);
    let theme = ctx.theme;
    let chip = match state.flag {
        FlagKind::Unknown => Chip::NoData,
        _ => Chip::Fresh,
    };
    header(
        ui,
        theme,
        ctx.registry.get("flag").expect("flag is a registry panel"),
        chip,
    );
    let color = flag_color(state.flag, theme);
    value_row(ui, theme, "flag", state.flag.as_str(), chip, color);
    value_row(
        ui,
        theme,
        "session",
        state.session_type.as_str(),
        chip,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "state",
        state.session_state.as_str(),
        chip,
        theme.text,
    );
}

/// Practice panel state (compact view of the practice summary).
#[derive(Debug, Clone, PartialEq)]
pub struct PracticePanelState {
    /// Best valid lap.
    pub best_lap_s: Option<f64>,
    /// Median green-lap time.
    pub median_green_s: Option<f64>,
    /// Long-run pace (median of recent green laps).
    pub long_run_pace_s: Option<f64>,
    /// Laps logged.
    pub laps_logged: usize,
}

/// Computes the practice state.
pub fn practice_state(snap: &Snapshot) -> PracticePanelState {
    PracticePanelState {
        best_lap_s: snap.practice.best_lap_s,
        median_green_s: snap.practice.median_green_s,
        long_run_pace_s: snap.practice.long_run_pace_s,
        laps_logged: snap.practice.laps_logged,
    }
}

/// The practice panel.
pub fn show_practice(ui: &mut Ui, ctx: &PanelCtx) {
    let state = practice_state(ctx.snap);
    let theme = ctx.theme;
    let chip = if state.laps_logged > 0 {
        Chip::Fresh
    } else {
        Chip::NoData
    };
    header(
        ui,
        theme,
        ctx.registry
            .get("practice")
            .expect("practice is a registry panel"),
        chip,
    );
    value_row(
        ui,
        theme,
        "best",
        &fmt_opt(state.best_lap_s),
        chip,
        theme.accent_green_fg,
    );
    value_row(
        ui,
        theme,
        "median",
        &fmt_opt(state.median_green_s),
        Chip::Estimated,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "long run",
        &fmt_opt(state.long_run_pace_s),
        Chip::Estimated,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "laps",
        &format!("{}", state.laps_logged),
        chip,
        theme.text,
    );
}

/// Qualifying panel state.
#[derive(Debug, Clone, PartialEq)]
pub struct QualyPanelState {
    /// Reference pole time (falls back to the best lap).
    pub pole_s: Option<f64>,
    /// Best lap.
    pub best_lap_s: Option<f64>,
    /// Best lap minus pole.
    pub gap_to_pole_s: Option<f64>,
    /// Theoretical best (composed optimal lap).
    pub theoretical_best_s: Option<f64>,
}

/// Computes the qualifying state.
pub fn qualy_state(snap: &Snapshot) -> QualyPanelState {
    QualyPanelState {
        pole_s: snap.qualifying.pole_s,
        best_lap_s: snap.qualifying.best_lap_s,
        gap_to_pole_s: snap.qualifying.gap_to_pole_s,
        theoretical_best_s: snap.qualifying.theoretical_best_s,
    }
}

/// The qualifying panel.
pub fn show_qualy(ui: &mut Ui, ctx: &PanelCtx) {
    let state = qualy_state(ctx.snap);
    let theme = ctx.theme;
    let chip = if state.best_lap_s.is_some() {
        Chip::Fresh
    } else {
        Chip::NoData
    };
    header(
        ui,
        theme,
        ctx.registry
            .get("qualy")
            .expect("qualy is a registry panel"),
        chip,
    );
    value_row(ui, theme, "pole", &fmt_opt(state.pole_s), chip, theme.text);
    value_row(
        ui,
        theme,
        "best",
        &fmt_opt(state.best_lap_s),
        chip,
        theme.accent_green_fg,
    );
    value_row(
        ui,
        theme,
        "gap to pole",
        &state
            .gap_to_pole_s
            .map(|gap| super::fmt_delta_s(gap))
            .unwrap_or_else(|| "--".to_string()),
        Chip::Estimated,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "theoretical",
        &fmt_opt(state.theoretical_best_s),
        Chip::Estimated,
        theme.accent_blue_fg,
    );
}

/// Voice/audio panel state. The voice wave owns the real queue; this
/// surface exposes its settings until the module lands.
#[derive(Debug, Clone, PartialEq)]
pub struct VoicePanelState {
    /// Whether callouts are enabled (OFF by default per the voice contract).
    pub enabled: bool,
    /// Pending callouts in the queue.
    pub queue_depth: usize,
    /// Last callout text (placeholder until the voice wave lands).
    pub last_callout: String,
    /// Active cooldowns.
    pub cooldowns: usize,
}

impl Default for VoicePanelState {
    fn default() -> Self {
        VoicePanelState {
            enabled: false,
            queue_depth: 0,
            last_callout: "-".to_string(),
            cooldowns: 0,
        }
    }
}

/// Computes the voice state (module-off defaults until the voice wave).
pub fn voice_state(_snap: &Snapshot) -> VoicePanelState {
    VoicePanelState::default()
}

/// The voice panel: on/off + the phrase/settings surface (compact).
pub fn show_voice(ui: &mut Ui, ctx: &PanelCtx) {
    let state = voice_state(ctx.snap);
    let theme = ctx.theme;
    header(
        ui,
        theme,
        ctx.registry
            .get("voice")
            .expect("voice is a registry panel"),
        Chip::Stale,
    );
    let mut enabled = state.enabled;
    value_row(
        ui,
        theme,
        "callouts",
        &if enabled { "on" } else { "off" },
        Chip::Stale,
        if enabled {
            theme.accent_green_fg
        } else {
            theme.muted
        },
    );
    value_row(
        ui,
        theme,
        "queue",
        &format!("{}", state.queue_depth),
        Chip::Stale,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "last",
        &state.last_callout,
        Chip::NoData,
        theme.text,
    );
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("enable").size(10.5).color(theme.muted));
        ui.checkbox(&mut enabled, "");
        if enabled {
            ui.label(
                egui::RichText::new("voice wave pending")
                    .size(9.5)
                    .color(theme.muted),
            );
        }
    });
}

/// Race-director timeline state (compact view of the race summary).
#[derive(Debug, Clone, PartialEq)]
pub struct RaceTimelineState {
    /// Timeline events (lap, kind text, severity text).
    pub events: Vec<(u32, String, String)>,
    /// Stints in the timeline.
    pub stints: usize,
    /// Weather timeline entries.
    pub weather_entries: usize,
    /// Total laps in the summary.
    pub total_laps: u32,
}

/// Computes the timeline state (last 4 events for the compact view).
pub fn race_timeline_state(snap: &Snapshot) -> RaceTimelineState {
    let Some(summary) = snap.race_summary.as_ref() else {
        return RaceTimelineState {
            events: Vec::new(),
            stints: 0,
            weather_entries: 0,
            total_laps: 0,
        };
    };
    let events = summary
        .events
        .iter()
        .rev()
        .take(4)
        .map(|event| {
            (
                event.lap_number,
                event_type_label(event.event_type),
                severity_label(event.severity),
            )
        })
        .collect();
    RaceTimelineState {
        events,
        stints: summary.stints.len(),
        weather_entries: summary.weather_timeline.len(),
        total_laps: summary.total_laps,
    }
}

fn event_type_label(kind: crate::domain::race_director::EventType) -> String {
    match kind {
        crate::domain::race_director::EventType::PitIn => "pit in".to_string(),
        crate::domain::race_director::EventType::PitOut => "pit out".to_string(),
        other => format!("{other:?}"),
    }
}

fn severity_label(severity: crate::domain::race_director::EventSeverity) -> String {
    match severity {
        crate::domain::race_director::EventSeverity::Info => "info".to_string(),
        crate::domain::race_director::EventSeverity::Warning => "warning".to_string(),
        other => format!("{other:?}"),
    }
}

/// The race-director timeline panel.
pub fn show_race_timeline(ui: &mut Ui, ctx: &PanelCtx) {
    let state = race_timeline_state(ctx.snap);
    let theme = ctx.theme;
    let chip = if state.total_laps > 0 {
        Chip::Fresh
    } else {
        Chip::NoData
    };
    header(
        ui,
        theme,
        ctx.registry
            .get("race-timeline")
            .expect("race-timeline is a registry panel"),
        chip,
    );
    value_row(
        ui,
        theme,
        "events",
        &format!("{}", state.events.len()),
        chip,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "stints",
        &format!("{}", state.stints),
        chip,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "laps",
        &format!("{}", state.total_laps),
        chip,
        theme.text,
    );
    for (lap, kind, severity) in &state.events {
        let color = if severity == "warning" {
            theme.accent_yellow_fg
        } else {
            theme.text_soft
        };
        ui.label(
            egui::RichText::new(format!("L{lap} {kind}"))
                .size(10.0)
                .monospace()
                .color(color),
        );
    }
}

fn fmt_opt(seconds: Option<f64>) -> String {
    seconds
        .map(fmt_lap_time)
        .unwrap_or_else(|| "--".to_string())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::test_support::synthetic_snapshot;

    /// Flag derivation: dry replay reads green; a pit frame reads blue.
    #[test]
    fn flag_derivation_covers_the_documented_rules() {
        let snap = synthetic_snapshot(20);
        assert_eq!(flag_state(&snap).flag, FlagKind::Green);

        let mut pit_snap = snap.clone();
        pit_snap.frame.pit_state = crate::domain::types::PitState::Entering;
        pit_snap.frame.in_pit = true;
        assert_eq!(flag_state(&pit_snap).flag, FlagKind::Blue);

        let mut wet_snap = snap.clone();
        wet_snap.frame.wetness = 0.5;
        assert_eq!(flag_state(&wet_snap).flag, FlagKind::Yellow);

        let mut empty = Snapshot::default();
        empty.has_frame = false;
        assert_eq!(flag_state(&empty).flag, FlagKind::Unknown);
    }

    /// Practice/qualy summaries surface over the synthetic replay.
    #[test]
    fn practice_and_qualy_over_synthetic_replay() {
        let snap = synthetic_snapshot(20);
        let practice = practice_state(&snap);
        assert!(practice.laps_logged >= 15);
        assert!(practice.best_lap_s.is_some());
        assert!(practice.median_green_s.is_some());

        let qualy = qualy_state(&snap);
        assert!(qualy.best_lap_s.is_some());
        assert!(qualy.pole_s.is_some(), "pole falls back to the best lap");
        assert!(qualy.theoretical_best_s.is_some());
        let gap = qualy.gap_to_pole_s.unwrap_or(0.0);
        assert!(gap.abs() < 1.0);
    }

    /// Timeline state surfaces the race-director events.
    #[test]
    fn race_timeline_surfaces_events() {
        let snap = synthetic_snapshot(20);
        let state = race_timeline_state(&snap);
        assert!(state.total_laps > 0);
        assert!(state.stints >= 1);
        assert!(!state.events.is_empty(), "the demo race has pit events");
    }

    /// Voice defaults are OFF (module contract) with an empty queue.
    #[test]
    fn voice_defaults_are_off() {
        let state = voice_state(&Snapshot::default());
        assert!(!state.enabled);
        assert_eq!(state.queue_depth, 0);
        assert_eq!(state.last_callout, "-");
    }

    /// Empty snapshots keep the session panels computable.
    #[test]
    fn session_states_handle_empty_snapshots() {
        let snap = Snapshot::default();
        assert!(practice_state(&snap).laps_logged == 0);
        assert_eq!(qualy_state(&snap).best_lap_s, None);
        assert_eq!(race_timeline_state(&snap).total_laps, 0);
    }
}
