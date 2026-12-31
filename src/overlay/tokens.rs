// src/overlay/tokens.rs
//! Design tokens runtime (docs/UI-ARCH.md section 1, rule 5): colors are
//! parsed from `design/tokens.json` at runtime - never hand-copied into
//! egui constants. The overlay uses the `dark` theme subset with the
//! high-contrast `overlayPanel`/`overlayText` overrides.

use eframe::egui;
use serde::Deserialize;

use crate::error::AppError;

/// The embedded tokens contract, loaded at compile time.
pub const TOKENS_JSON: &str = include_str!("../../design/tokens.json");

/// egui color subset of one theme from `design/tokens.json`.
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    /// Page/canvas background.
    pub canvas: egui::Color32,
    /// Card background.
    pub card: egui::Color32,
    /// Alternate card background.
    pub card_alt: egui::Color32,
    /// Hairline stroke.
    pub hairline: egui::Color32,
    /// Primary text.
    pub text: egui::Color32,
    /// Soft text.
    pub text_soft: egui::Color32,
    /// Muted text.
    pub muted: egui::Color32,
    /// Red accent (critical / negative).
    pub accent_red_fg: egui::Color32,
    /// Blue accent (informational / pit).
    pub accent_blue_fg: egui::Color32,
    /// Green accent (fresh / positive).
    pub accent_green_fg: egui::Color32,
    /// Yellow accent (stale / caution).
    pub accent_yellow_fg: egui::Color32,
    /// Panel fill on the overlay surface (translucent per contract).
    pub overlay_panel: egui::Color32,
    /// High-contrast overlay text.
    pub overlay_text: egui::Color32,
}

/// Parsed themes root.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct RawThemes {
    light: RawTheme,
    dark: RawTheme,
}

/// One raw theme (CSS color strings).
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct RawTheme {
    canvas: String,
    card: String,
    card_alt: String,
    hairline: String,
    text: String,
    text_soft: String,
    muted: String,
    accent_red_fg: String,
    accent_blue_fg: String,
    accent_green_fg: String,
    accent_yellow_fg: String,
    overlay_panel: String,
    overlay_text: String,
}

/// Parses a CSS hex color (`#RRGGBB`) into `Color32`.
fn parse_hex(raw: &str) -> Result<egui::Color32, AppError> {
    let body = raw
        .strip_prefix('#')
        .ok_or_else(|| AppError::config(format!("tokens: expected hex color, got {raw:?}")))?;
    if body.len() != 6 || !body.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(AppError::config(format!("tokens: bad hex color {raw:?}")));
    }
    let value = u32::from_str_radix(body, 16)
        .map_err(|e| AppError::config(format!("tokens: bad hex color {raw:?}: {e}")))?;
    Ok(egui::Color32::from_rgb(
        ((value >> 16) & 0xFF) as u8,
        ((value >> 8) & 0xFF) as u8,
        (value & 0xFF) as u8,
    ))
}

/// Parses a CSS `rgba(r,g,b,a)` color (alpha 0..1) into `Color32`.
fn parse_rgba(raw: &str) -> Result<egui::Color32, AppError> {
    let inner = raw
        .strip_prefix("rgba(")
        .and_then(|s| s.strip_suffix(')'))
        .ok_or_else(|| AppError::config(format!("tokens: bad rgba color {raw:?}")))?;
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        return Err(AppError::config(format!("tokens: bad rgba color {raw:?}")));
    }
    let rgb: Vec<u8> = parts[..3]
        .iter()
        .map(|p| {
            p.parse::<u8>()
                .map_err(|e| AppError::config(format!("tokens: bad rgba color {raw:?}: {e}")))
        })
        .collect::<Result<_, _>>()?;
    let alpha: f32 = parts[3]
        .parse()
        .map_err(|e| AppError::config(format!("tokens: bad rgba alpha {raw:?}: {e}")))?;
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    Ok(egui::Color32::from_rgba_unmultiplied(
        rgb[0], rgb[1], rgb[2], a,
    ))
}

/// Parses any CSS color the tokens file uses (hex or rgba).
pub fn parse_color(raw: &str) -> Result<egui::Color32, AppError> {
    if raw.starts_with("rgba(") {
        parse_rgba(raw)
    } else {
        parse_hex(raw)
    }
}

impl RawTheme {
    fn into_theme(self) -> Result<Theme, AppError> {
        Ok(Theme {
            canvas: parse_color(&self.canvas)?,
            card: parse_color(&self.card)?,
            card_alt: parse_color(&self.card_alt)?,
            hairline: parse_color(&self.hairline)?,
            text: parse_color(&self.text)?,
            text_soft: parse_color(&self.text_soft)?,
            muted: parse_color(&self.muted)?,
            accent_red_fg: parse_color(&self.accent_red_fg)?,
            accent_blue_fg: parse_color(&self.accent_blue_fg)?,
            accent_green_fg: parse_color(&self.accent_green_fg)?,
            accent_yellow_fg: parse_color(&self.accent_yellow_fg)?,
            overlay_panel: parse_color(&self.overlay_panel)?,
            overlay_text: parse_color(&self.overlay_text)?,
        })
    }
}

/// Parses both themes from tokens JSON.
pub fn parse_tokens(json: &str) -> Result<(Theme, Theme), AppError> {
    let raw: RawThemes = serde_json::from_str(json)
        .map_err(|e| AppError::config(format!("tokens.json parse: {e}")))?;
    Ok((raw.light.into_theme()?, raw.dark.into_theme()?))
}

/// The overlay theme: the dark theme subset (high contrast, translucent
/// panels are applied at the frame level with `overlay_panel`).
pub fn overlay_theme() -> Result<Theme, AppError> {
    let (_light, dark) = parse_tokens(TOKENS_JSON)?;
    Ok(dark)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// The embedded tokens parse into the dark overlay theme with the
    /// contract values (#161514 canvas, translucent overlay panel).
    #[test]
    fn embedded_tokens_parse_dark_theme() {
        let theme = overlay_theme().expect("embedded tokens must parse");
        assert_eq!(theme.canvas, egui::Color32::from_rgb(0x16, 0x15, 0x14));
        assert_eq!(theme.text, egui::Color32::from_rgb(0xE8, 0xE6, 0xE3));
        assert_eq!(
            theme.overlay_panel,
            egui::Color32::from_rgba_unmultiplied(0x16, 0x15, 0x14, 219) // alpha 0.86
        );
        assert_eq!(
            theme.accent_green_fg,
            egui::Color32::from_rgb(0xA9, 0xCD, 0xB0)
        );
    }

    /// Hex and rgba color parsing covers the formats the file uses.
    #[test]
    fn color_parser_handles_hex_and_rgba() {
        assert_eq!(
            parse_hex("#2F3437").unwrap(),
            egui::Color32::from_rgb(0x2F, 0x34, 0x37)
        );
        assert_eq!(
            parse_rgba("rgba(255,255,255,0.5)").unwrap(),
            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 128)
        );
        assert_eq!(
            parse_color("rgba(0,0,0,0.06)").unwrap(),
            egui::Color32::from_rgba_unmultiplied(0, 0, 0, 15)
        );
        assert!(parse_hex("#XYZ").is_err());
        assert!(parse_hex("2F3437").is_err());
        assert!(parse_rgba("rgba(1,2)").is_err());
        assert!(parse_rgba("#123456").is_err());
    }

    /// Both themes parse (light is kept for future surfaces).
    #[test]
    fn both_themes_parse_from_embedded_json() {
        let (light, dark) = parse_tokens(TOKENS_JSON).unwrap();
        assert_eq!(light.canvas, egui::Color32::from_rgb(0xF7, 0xF6, 0xF3));
        assert_ne!(light.canvas, dark.canvas);
    }
}
