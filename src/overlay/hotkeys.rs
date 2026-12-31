// src/overlay/hotkeys.rs
//! Global hotkeys (global-hotkey crate): configurable string bindings with
//! document-safe defaults, parsed via `HotKey::from_str` ("Ctrl+Alt+H"
//! notation). Registration failures degrade gracefully (the overlay keeps
//! running without the affected binding; a single machine-wide binding may
//! already be taken by another app).
//!
//! Defaults (docs/UI-ARCH.md section 7, overlay surface):
//! - show/hide all panels: `Ctrl+Alt+H`
//! - toggle click-through: `Ctrl+Alt+T`
//! - dashboard-as-overlay hook: `Ctrl+Alt+D`

use std::collections::HashMap;

use global_hotkey::hotkey::{HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use serde::{Deserialize, Serialize};

use crate::error::AppError;

/// Default show/hide binding.
pub const DEFAULT_SHOW_HIDE: &str = "Ctrl+Alt+H";
/// Default click-through binding.
pub const DEFAULT_CLICK_THROUGH: &str = "Ctrl+Alt+T";
/// Default dashboard-overlay binding.
pub const DEFAULT_DASHBOARD_OVERLAY: &str = "Ctrl+Alt+D";

/// Configurable global hotkey bindings (TOML strings, hotkey crate format).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct HotkeyConfig {
    /// Show/hide every panel (default `Ctrl+Alt+H`).
    #[serde(default = "default_show_hide")]
    pub show_hide: String,
    /// Toggle mouse click-through (default `Ctrl+Alt+T`).
    #[serde(default = "default_click_through")]
    pub click_through: String,
    /// Open the dashboard as an overlay page (default `Ctrl+Alt+D`).
    #[serde(default = "default_dashboard_overlay")]
    pub dashboard_overlay: String,
}

fn default_show_hide() -> String {
    DEFAULT_SHOW_HIDE.to_string()
}

fn default_click_through() -> String {
    DEFAULT_CLICK_THROUGH.to_string()
}

fn default_dashboard_overlay() -> String {
    DEFAULT_DASHBOARD_OVERLAY.to_string()
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        HotkeyConfig {
            show_hide: default_show_hide(),
            click_through: default_click_through(),
            dashboard_overlay: default_dashboard_overlay(),
        }
    }
}

/// What a global hotkey does when pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HotkeyAction {
    /// Show/hide every panel.
    ShowHide,
    /// Toggle click-through (winit `set_cursor_hittest` via the egui
    /// `ViewportCommand::MousePassthrough` bridge).
    ClickThrough,
    /// Dashboard-as-overlay hook.
    DashboardOverlay,
}

impl HotkeyAction {
    /// All actions in registration order.
    pub const ALL: [HotkeyAction; 3] = [
        HotkeyAction::ShowHide,
        HotkeyAction::ClickThrough,
        HotkeyAction::DashboardOverlay,
    ];

    /// The configured binding string for this action.
    pub fn binding(self, config: &HotkeyConfig) -> &str {
        match self {
            HotkeyAction::ShowHide => &config.show_hide,
            HotkeyAction::ClickThrough => &config.click_through,
            HotkeyAction::DashboardOverlay => &config.dashboard_overlay,
        }
    }
}

/// Parses one hotkey string ("Ctrl+Alt+H") into a global hotkey.
/// `Modifiers::ALT|SHIFT|CONTROL|META` only, one main key (crate rules).
pub fn parse_hotkey(raw: &str) -> Result<HotKey, AppError> {
    raw.trim()
        .parse::<HotKey>()
        .map_err(|e| AppError::config(format!("invalid hotkey {raw:?}: {e}")))
}

impl HotkeyConfig {
    /// Parses all bindings; `Err` on the first invalid string.
    pub fn parse_all(&self) -> Result<HashMap<HotkeyAction, HotKey>, AppError> {
        let mut map = HashMap::new();
        for action in HotkeyAction::ALL {
            let binding = action.binding(self);
            let key = parse_hotkey(binding)?;
            map.insert(action, key);
        }
        Ok(map)
    }

    /// Builds a display string for the settings surface ("Ctrl+Alt+H").
    pub fn bindings_text(&self) -> String {
        format!(
            "Show/hide: {} | Click-through: {} | Dashboard: {}",
            self.show_hide, self.click_through, self.dashboard_overlay
        )
    }
}

/// Registers the configured bindings against the OS and routes pressed
/// events to actions. The manager must stay alive for the hotkeys to keep
/// firing (dropping it unregisters the bindings).
pub struct HotkeyManager {
    // Kept alive for the Drop side effect: dropping the manager
    // unregisters the bindings.
    #[allow(dead_code)]
    manager: Option<GlobalHotKeyManager>,
    /// hotkey id -> action (ids are `mods.bits() << 16 | key`).
    by_id: HashMap<u32, HotkeyAction>,
}

impl HotkeyManager {
    /// Registers every configured binding; returns the manager plus the
    /// per-binding failures (fail-soft: one taken binding must not kill the
    /// overlay). A failed manager reports every binding as unavailable.
    pub fn register_best_effort(config: &HotkeyConfig) -> (Self, Vec<(HotkeyAction, AppError)>) {
        let manager = match GlobalHotKeyManager::new() {
            Ok(manager) => manager,
            Err(e) => {
                let failures = HotkeyAction::ALL
                    .iter()
                    .map(|action| (*action, AppError::config(format!("hotkey manager: {e}"))))
                    .collect();
                return (
                    HotkeyManager {
                        manager: None,
                        by_id: HashMap::new(),
                    },
                    failures,
                );
            }
        };
        let mut by_id = HashMap::new();
        let mut failures = Vec::new();
        for action in HotkeyAction::ALL {
            let binding = action.binding(config);
            match parse_hotkey(binding) {
                Ok(key) => match manager.register(key) {
                    Ok(()) => {
                        by_id.insert(key.id(), action);
                    }
                    Err(e) => failures.push((
                        action,
                        AppError::config(format!("hotkey {binding:?} unavailable: {e}")),
                    )),
                },
                Err(e) => failures.push((action, e)),
            }
        }
        (
            HotkeyManager {
                manager: Some(manager),
                by_id,
            },
            failures,
        )
    }

    /// Drains pressed events and maps them to actions (call each frame;
    /// the global receiver is a channel shared process-wide).
    pub fn poll(&self) -> Vec<HotkeyAction> {
        let receiver = GlobalHotKeyEvent::receiver();
        let mut fired = Vec::new();
        while let Ok(event) = receiver.try_recv() {
            if event.state() != HotKeyState::Pressed {
                continue;
            }
            if let Some(action) = self.by_id.get(&event.id()) {
                fired.push(*action);
            }
        }
        fired
    }

    /// Whether an action has a live OS binding.
    pub fn is_registered(&self, action: HotkeyAction, config: &HotkeyConfig) -> bool {
        match parse_hotkey(action.binding(config)) {
            Ok(key) => self.by_id.contains_key(&key.id()),
            Err(_) => false,
        }
    }
}

/// Builds the binding map a registry-independent test can check: the
/// default config parses and maps every action to a distinct hotkey id.
pub fn default_bindings() -> Result<HashMap<HotkeyAction, HotKey>, AppError> {
    HotkeyConfig::default().parse_all()
}

/// Exposes the modifier/key parts for tests and the settings surface.
pub fn describe(key: HotKey) -> String {
    let mods = if key.mods.contains(Modifiers::CONTROL) {
        "Ctrl+"
    } else {
        ""
    };
    let alt = if key.mods.contains(Modifiers::ALT) {
        "Alt+"
    } else {
        ""
    };
    let shift = if key.mods.contains(Modifiers::SHIFT) {
        "Shift+"
    } else {
        ""
    };
    format!("{mods}{alt}{shift}{}", key_name(key))
}

/// Best-effort key name from the `Code` discriminant name.
fn key_name(key: HotKey) -> String {
    let debug = format!("{:?}", key.key);
    debug.strip_prefix("Key").unwrap_or(&debug).to_string()
}

/// Re-export for callers that need the raw code enum.
pub use global_hotkey::hotkey::Code as KeyCode;

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Defaults parse and map every action to a distinct hotkey id.
    #[test]
    fn hotkey_defaults_parse() {
        let config = HotkeyConfig::default();
        assert_eq!(config.show_hide, DEFAULT_SHOW_HIDE);
        assert_eq!(config.click_through, DEFAULT_CLICK_THROUGH);
        assert_eq!(config.dashboard_overlay, DEFAULT_DASHBOARD_OVERLAY);
        let bindings = config.parse_all().expect("defaults must parse");
        assert_eq!(bindings.len(), HotkeyAction::ALL.len());
        let ids: Vec<u32> = bindings.values().map(HotKey::id).collect();
        assert_eq!(
            ids.len(),
            ids.iter().collect::<std::collections::HashSet<_>>().len()
        );
        assert!(bindings.contains_key(&HotkeyAction::ShowHide));
        assert!(bindings.contains_key(&HotkeyAction::ClickThrough));
        assert!(bindings.contains_key(&HotkeyAction::DashboardOverlay));
    }

    /// Custom bindings parse; garbage strings are `AppError::Config`.
    #[test]
    fn custom_and_invalid_bindings() {
        let config = HotkeyConfig {
            show_hide: "Ctrl+Shift+F9".to_string(),
            ..HotkeyConfig::default()
        };
        let bindings = config.parse_all().unwrap();
        let show_hide = bindings[&HotkeyAction::ShowHide];
        assert!(show_hide.mods.contains(Modifiers::CONTROL));
        assert!(show_hide.mods.contains(Modifiers::SHIFT));
        assert_eq!(show_hide.key, KeyCode::F9);

        let bad = HotkeyConfig {
            show_hide: "Not+A+Real+Binding+".to_string(),
            ..HotkeyConfig::default()
        };
        let err = bad.parse_all().unwrap_err();
        assert!(matches!(err, AppError::Config(_)));
        assert!(err.to_string().contains("invalid hotkey"));
    }

    /// Serde round-trip keeps the strings and fills defaults for missing
    /// fields (TOML config compatibility).
    #[test]
    fn hotkey_config_serde_roundtrip() {
        let config = HotkeyConfig::default();
        let json = serde_json::to_string(&config).unwrap();
        let back: HotkeyConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(config, back);

        let partial: HotkeyConfig =
            serde_json::from_str(r#"{"show_hide": "Ctrl+Alt+F12"}"#).unwrap();
        assert_eq!(partial.show_hide, "Ctrl+Alt+F12");
        assert_eq!(partial.click_through, DEFAULT_CLICK_THROUGH);
    }

    /// The describe helper renders modifier + key text.
    #[test]
    fn describe_renders_modifiers() {
        let key = parse_hotkey("Ctrl+Alt+H").unwrap();
        assert_eq!(describe(key), "Ctrl+Alt+H");
    }
}
