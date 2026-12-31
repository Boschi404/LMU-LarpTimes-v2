// src/overlay/panels/conditions.rs
//! Conditions panel: track/ambient temps, wetness, the A-5 forecast and
//! the rain windows.

use eframe::egui;
use eframe::egui::{Color32, Ui};

use super::{header, value_row, Chip, PanelCtx};
use crate::overlay::snapshot::Snapshot;
use crate::overlay::tokens::Theme;

/// Weather panel state.
#[derive(Debug, Clone, PartialEq)]
pub struct WeatherPanelState {
    /// Track surface temperature, Celsius.
    pub track_temp_c: f64,
    /// Ambient air temperature, Celsius.
    pub ambient_temp_c: f64,
    /// Track wetness (0-1).
    pub wetness: f64,
    /// Forecast available (>= 2 samples).
    pub forecast_available: bool,
    /// Forecast track temp at the horizon.
    pub forecast_track_c: f64,
    /// Forecast wetness at the horizon.
    pub forecast_wetness: f64,
    /// Risk band at the horizon.
    pub rain_risk: crate::domain::weather_radar::RainRisk,
    /// Human forecast advice.
    pub advice: String,
    /// Rain windows from the risk analysis (start, end labels).
    pub rain_windows: Vec<String>,
}

/// Computes the weather state from the cached snapshot.
pub fn weather_state(snap: &Snapshot) -> WeatherPanelState {
    WeatherPanelState {
        track_temp_c: snap.frame.track_temp_c,
        ambient_temp_c: snap.frame.ambient_temp_c,
        wetness: snap.frame.wetness,
        forecast_available: snap.forecast.available,
        forecast_track_c: snap.forecast.track_temp_c,
        forecast_wetness: snap.forecast.wetness,
        rain_risk: snap.forecast.rain_risk,
        advice: snap.forecast.advice.clone(),
        rain_windows: snap
            .rain_windows
            .iter()
            .take(2)
            .map(|window| {
                format!(
                    "{:.0}% in {} min for {} min",
                    window.probability * 100.0,
                    window
                        .expected_start_min
                        .map(|m| m.to_string())
                        .unwrap_or_else(|| "?".to_string()),
                    window
                        .expected_duration_min
                        .map(|m| m.to_string())
                        .unwrap_or_else(|| "open".to_string()),
                )
            })
            .collect(),
    }
}

/// Risk color: dry green, damp yellow, wet red.
fn risk_color(risk: crate::domain::weather_radar::RainRisk, theme: &Theme) -> Color32 {
    match risk {
        crate::domain::weather_radar::RainRisk::Dry => theme.accent_green_fg,
        crate::domain::weather_radar::RainRisk::Damp => theme.accent_yellow_fg,
        crate::domain::weather_radar::RainRisk::Wet => theme.accent_red_fg,
    }
}

/// The weather panel.
pub fn show_weather(ui: &mut Ui, ctx: &PanelCtx) {
    let state = weather_state(ctx.snap);
    let theme = ctx.theme;
    let chip = if ctx.snap.has_frame { Chip::Fresh } else { Chip::NoData };
    header(
        ui,
        theme,
        ctx.registry
            .get("weather")
            .expect("weather is a registry panel"),
        chip,
    );
    value_row(
        ui,
        theme,
        "track",
        &format!("{:.1} C", state.track_temp_c),
        chip,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "ambient",
        &format!("{:.1} C", state.ambient_temp_c),
        chip,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "wetness",
        &format!("{:.0}%", state.wetness * 100.0),
        chip,
        if state.wetness > 0.25 {
            theme.accent_blue_fg
        } else {
            theme.text
        },
    );
    let risk_color_now = risk_color(state.rain_risk, theme);
    value_row(
        ui,
        theme,
        "forecast",
        &if state.forecast_available {
            format!(
                "{:.1} C wet {:.0}% 30min",
                state.forecast_track_c,
                state.forecast_wetness * 100.0
            )
        } else {
            "--".to_string()
        },
        if state.forecast_available {
            Chip::Estimated
        } else {
            Chip::NoData
        },
        risk_color_now,
    );
    if !state.advice.is_empty() && state.forecast_available {
        ui.label(
            egui::RichText::new(shorten(&state.advice, 44))
                .size(9.0)
                .color(theme.text_soft),
        );
    }
    for window in state.rain_windows.iter().take(2) {
        ui.label(
            egui::RichText::new(window)
                .size(9.0)
                .monospace()
                .color(risk_color_now),
        );
    }
}

fn shorten(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    format!("{}...", text.chars().take(max_chars).collect::<String>())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::test_support::synthetic_snapshot;

    /// Weather surface over the synthetic replay: temps fresh, forecast
    /// estimated after enough laps.
    #[test]
    fn weather_surface_over_synthetic_replay() {
        let snap = synthetic_snapshot(20);
        let state = weather_state(&snap);
        assert!(state.track_temp_c > 0.0);
        assert!(state.ambient_temp_c > 0.0);
        assert_eq!(state.wetness, 0.0, "the dry demo race never rains");
        assert!(state.forecast_available, "20 laps give >= 2 samples");
        assert_eq!(state.rain_risk, crate::domain::weather_radar::RainRisk::Dry);
        assert!(state.rain_windows.len() <= 2);
    }

    /// Empty snapshots keep the weather panel computable (NO DATA forecast).
    #[test]
    fn weather_handles_empty_snapshots() {
        let snap = Snapshot::default();
        let state = weather_state(&snap);
        assert!(!state.forecast_available);
        assert_eq!(
            state.rain_risk,
            crate::domain::weather_radar::RainRisk::Dry
        );
    }
}
