// src/overlay/profile.rs
//! Layout profiles: overlay layout/visibility/positions persisted as TOML
//! under `%LOCALAPPDATA%\lmu-larptimes\profiles\<name>.toml` (docs/
//! UI-ARCH.md section 7). The profile never hard-codes a panel list:
//! order/visibility defaults derive from the parsed registry at runtime.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::AppError;

/// Profiles directory name under the app data root.
pub const APP_DIR_NAME: &str = "lmu-larptimes";
/// Profiles subdirectory name.
pub const PROFILES_DIR_NAME: &str = "profiles";
/// Default profile file stem.
pub const DEFAULT_PROFILE_NAME: &str = "default";
/// Demo database file name.
pub const DEMO_DB_FILE_NAME: &str = "demo.db";
/// Overlay scale limits (compact overlay law).
pub const SCALE_MIN: f32 = 0.75;
/// Overlay scale maximum.
pub const SCALE_MAX: f32 = 1.5;

/// A saved overlay layout: panel order, visibility, window positions and
/// the shell scale. Keys are registry panel ids; unknown ids are ignored
/// at load, missing ids default to visible.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct LayoutProfile {
    /// Profile name (file stem).
    pub name: String,
    /// Preferred panel order (registry ids; empty = registry file order).
    #[serde(default)]
    pub order: Vec<String>,
    /// Per-panel visibility; missing ids default to visible.
    #[serde(default)]
    pub visible: BTreeMap<String, bool>,
    /// Per-panel window position in points; missing ids cascade.
    #[serde(default)]
    pub positions: BTreeMap<String, [f32; 2]>,
    /// Global UI scale (clamped to `SCALE_MIN..=SCALE_MAX`).
    #[serde(default = "default_scale")]
    pub scale: f32,
    /// Start with mouse click-through engaged (hotkey toggles at runtime).
    #[serde(default)]
    pub click_through_default: bool,
}

fn default_scale() -> f32 {
    1.0
}

impl Default for LayoutProfile {
    fn default() -> Self {
        LayoutProfile {
            name: DEFAULT_PROFILE_NAME.to_string(),
            order: Vec::new(),
            visible: BTreeMap::new(),
            positions: BTreeMap::new(),
            scale: default_scale(),
            click_through_default: false,
        }
    }
}

impl LayoutProfile {
    /// Clamps the scale into the documented range.
    pub fn clamped_scale(&self) -> f32 {
        self.scale.clamp(SCALE_MIN, SCALE_MAX)
    }

    /// Whether a panel is visible (missing = visible).
    pub fn is_visible(&self, panel_id: &str) -> bool {
        self.visible.get(panel_id).copied().unwrap_or(true)
    }

    /// Sets a panel's visibility.
    pub fn set_visible(&mut self, panel_id: &str, visible: bool) {
        self.visible.insert(panel_id.to_string(), visible);
    }

    /// Window position for a panel (None = cascade from the shell).
    pub fn position_of(&self, panel_id: &str) -> Option<[f32; 2]> {
        self.positions.get(panel_id).copied()
    }

    /// Records a window position.
    pub fn set_position(&mut self, panel_id: &str, pos: [f32; 2]) {
        self.positions.insert(panel_id.to_string(), pos);
    }
}

/// The app data root: `%LOCALAPPDATA%\lmu-larptimes`, falling back to the
/// user home (and finally the temp dir) so tests and non-Windows hosts get
/// a writable path.
pub fn app_data_root() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(std::env::temp_dir);
    base.join(APP_DIR_NAME)
}

/// The profiles directory: `<root>\profiles`.
pub fn default_profiles_dir() -> PathBuf {
    app_data_root().join(PROFILES_DIR_NAME)
}

/// The demo database path: `<root>\demo.db` (contract for
/// `OverlayConfig::synthetic_default`).
pub fn demo_db_path() -> PathBuf {
    app_data_root().join(DEMO_DB_FILE_NAME)
}

/// The TOML file path of one profile.
fn profile_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.toml"))
}

/// Saves a profile as TOML (creating the directory), returning the path.
pub fn save_profile(dir: &Path, profile: &LayoutProfile) -> Result<PathBuf, AppError> {
    std::fs::create_dir_all(dir)?;
    let path = profile_path(dir, &profile.name);
    let body = toml::to_string_pretty(profile)
        .map_err(|e| AppError::config(format!("profile {}: serialize: {e}", profile.name)))?;
    std::fs::write(&path, body)?;
    Ok(path)
}

/// Loads one profile; `Ok(None)` when the file does not exist; parse
/// failures are `AppError::Config`.
pub fn load_profile(dir: &Path, name: &str) -> Result<Option<LayoutProfile>, AppError> {
    let path = profile_path(dir, name);
    let body = match std::fs::read_to_string(&path) {
        Ok(body) => body,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(AppError::Io(e)),
    };
    let mut profile: LayoutProfile = toml::from_str(&body)
        .map_err(|e| AppError::config(format!("profile {name}: parse: {e}")))?;
    profile.name = name.to_string();
    profile.scale = profile.clamped_scale();
    Ok(Some(profile))
}

/// Lists saved profile names (file stems), sorted.
pub fn list_profiles(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("toml") {
                path.file_stem().and_then(|s| s.to_str()).map(String::from)
            } else {
                None
            }
        })
        .collect();
    names.sort();
    names
}

/// Loads a profile or returns the caller's fallback (the config layout)
/// with the requested name; used at startup.
pub fn load_or_default(dir: &Path, fallback: &LayoutProfile) -> LayoutProfile {
    match load_profile(dir, &fallback.name) {
        Ok(Some(saved)) => saved,
        _ => {
            let mut profile = fallback.clone();
            profile.scale = profile.clamped_scale();
            profile
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Unique temp profile dir for one test.
    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "lmu_profiles_{tag}_{}_{nanos:x}",
            std::process::id()
        ))
    }

    /// TOML round-trip preserves every field (order, visibility, positions,
    /// scale, click-through default).
    #[test]
    fn profile_toml_roundtrip() {
        let dir = temp_dir("roundtrip");
        let mut profile = LayoutProfile::default();
        profile.order = vec!["fuel".to_string(), "flag".to_string(), "gap".to_string()];
        profile.set_visible("fuel", false);
        profile.set_visible("flag", true);
        profile.set_position("fuel", [12.5, 48.0]);
        profile.scale = 1.25;
        profile.click_through_default = true;

        let path = save_profile(&dir, &profile).expect("save");
        assert!(path.ends_with("default.toml"));
        let loaded = load_profile(&dir, "default")
            .expect("load")
            .expect("profile exists");
        assert_eq!(loaded, profile);
        assert!(list_profiles(&dir).contains(&"default".to_string()));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Missing profiles load as `None`; malformed TOML is a config error;
    /// scale is clamped on load.
    #[test]
    fn load_missing_invalid_and_clamped() {
        let dir = temp_dir("missing");
        assert!(load_profile(&dir, "nope").unwrap().is_none());

        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("broken.toml"), "scale = \"fast\"\n").unwrap();
        assert!(load_profile(&dir, "broken").is_err());

        std::fs::write(dir.join("huge.toml"), "scale = 42.0\n").unwrap();
        let huge = load_profile(&dir, "huge").unwrap().unwrap();
        assert!((huge.scale - SCALE_MAX).abs() < 1e-6);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Visibility defaults to visible for unknown panels and round-trips
    /// explicit values.
    #[test]
    fn visibility_defaults_and_lookup() {
        let mut profile = LayoutProfile::default();
        assert!(profile.is_visible("anything"));
        profile.set_visible("fuel", false);
        assert!(!profile.is_visible("fuel"));
        assert!(profile.is_visible("flag"));
        assert!(matches!(
            profile.position_of("fuel"),
            Some([12.5, 48.0]) | None
        ));
        assert_eq!(profile.clamped_scale(), 1.0);
        profile.scale = 0.1;
        assert_eq!(profile.clamped_scale(), SCALE_MIN);
    }

    /// The app-data layout matches the contract path shape
    /// (`.../lmu-larptimes/profiles` and `.../lmu-larptimes/demo.db`).
    #[test]
    fn default_paths_match_contract_shape() {
        let root = app_data_root();
        assert_eq!(
            default_profiles_dir(),
            root.join(PROFILES_DIR_NAME)
        );
        assert_eq!(demo_db_path(), root.join(DEMO_DB_FILE_NAME));
        assert!(root.ends_with(APP_DIR_NAME));
    }
}
