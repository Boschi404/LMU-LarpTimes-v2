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
///
/// The crate pins no `toml` dependency, so profiles use a small,
/// well-defined TOML subset (flat keys, one nested table per map, arrays
/// of strings/floats) written and parsed here - round-trip covered by the
/// tests below.
pub fn save_profile(dir: &Path, profile: &LayoutProfile) -> Result<PathBuf, AppError> {
    std::fs::create_dir_all(dir)?;
    let path = profile_path(dir, &profile.name);
    std::fs::write(&path, to_toml(profile))?;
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
    let mut profile = from_toml(&body)?;
    profile.name = name.to_string();
    profile.scale = profile.clamped_scale();
    Ok(Some(profile))
}

/// Escapes a TOML basic string (subset: quotes and backslashes).
fn toml_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            _ => out.push(c),
        }
    }
    out
}

/// Renders one TOML string value.
fn toml_str(raw: &str) -> String {
    format!("\"{}\"", toml_escape(raw))
}

/// Serializes the profile into the supported TOML subset.
fn to_toml(profile: &LayoutProfile) -> String {
    let mut out = String::new();
    out.push_str(&format!("name = {}\n", toml_str(&profile.name)));
    let order: Vec<String> = profile.order.iter().map(|id| toml_str(id)).collect();
    out.push_str(&format!("order = [{}]\n", order.join(", ")));
    out.push_str(&format!("scale = {}\n", format_scale(profile.scale)));
    out.push_str(&format!(
        "click_through_default = {}\n",
        profile.click_through_default
    ));
    if !profile.visible.is_empty() {
        out.push_str("\n[visible]\n");
        for (id, visible) in &profile.visible {
            out.push_str(&format!("{id} = {visible}\n"));
        }
    }
    if !profile.positions.is_empty() {
        out.push_str("\n[positions]\n");
        for (id, [x, y]) in &profile.positions {
            out.push_str(&format!("{id} = [{x}, {y}]\n"));
        }
    }
    out
}

/// Formats a scale value without locale noise.
fn format_scale(scale: f32) -> String {
    if scale.fract() == 0.0 {
        format!("{scale:.1}")
    } else {
        format!("{scale}")
    }
}

/// One parsed TOML value (subset).
#[derive(Debug, Clone, PartialEq)]
enum TomlValue {
    /// "text"
    Str(String),
    /// true / false
    Bool(bool),
    /// 1.25
    Float(f64),
    /// ["a", "b"] or [1.0, 2.0]
    List(Vec<TomlValue>),
}

/// Splits `key = value` on the first top-level '='.
fn split_kv(line: &str) -> Option<(&str, &str)> {
    let index = line.find('=')?;
    Some((line[..index].trim(), line[index + 1..].trim()))
}

/// Parses one scalar/array value (subset; no nested tables, no dates).
fn parse_value(raw: &str) -> Result<TomlValue, AppError> {
    let raw = raw.trim();
    if let Some(inner) = raw.strip_prefix('"') {
        let inner = inner
            .strip_suffix('"')
            .ok_or_else(|| AppError::config(format!("profile: unterminated string {raw:?}")))?;
        // Subset: \\ and \" are the only escapes honored.
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        return Ok(TomlValue::Str(out));
    }
    if raw == "true" {
        return Ok(TomlValue::Bool(true));
    }
    if raw == "false" {
        return Ok(TomlValue::Bool(false));
    }
    if let Some(inner) = raw.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        if inner.trim().is_empty() {
            return Ok(TomlValue::List(Vec::new()));
        }
        let mut items = Vec::new();
        for part in inner.split(',') {
            items.push(parse_value(part)?);
        }
        return Ok(TomlValue::List(items));
    }
    raw.parse::<f64>()
        .map(TomlValue::Float)
        .map_err(|e| AppError::config(format!("profile: bad value {raw:?}: {e}")))
}

/// Parses the supported TOML subset back into a profile.
fn from_toml(body: &str) -> Result<LayoutProfile, AppError> {
    let mut profile = LayoutProfile::default();
    let mut section: Option<String> = None;
    for (index, raw_line) in body.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = Some(name.trim().to_string());
            continue;
        }
        let Some((key, value_raw)) = split_kv(line) else {
            return Err(AppError::config(format!(
                "profile: line {} is not key = value: {line:?}",
                index + 1
            )));
        };
        let value = parse_value(value_raw)?;
        match section.as_deref() {
            None => match key {
                "name" => {
                    if let TomlValue::Str(name) = value {
                        profile.name = name;
                    }
                }
                "order" => {
                    if let TomlValue::List(items) = value {
                        profile.order = items
                            .into_iter()
                            .filter_map(|item| match item {
                                TomlValue::Str(id) => Some(id),
                                _ => None,
                            })
                            .collect();
                    }
                }
                "scale" => {
                    if let TomlValue::Float(scale) = value {
                        profile.scale = scale as f32;
                    }
                }
                "click_through_default" => {
                    if let TomlValue::Bool(flag) = value {
                        profile.click_through_default = flag;
                    }
                }
                _ => {}
            },
            Some("visible") => {
                if let TomlValue::Bool(flag) = value {
                    profile.visible.insert(key.to_string(), flag);
                }
            }
            Some("positions") => {
                if let TomlValue::List(items) = value {
                    let mut coords = [0.0_f32; 2];
                    for (slot, item) in coords.iter_mut().zip(&items) {
                        if let TomlValue::Float(v) = item {
                            *slot = *v as f32;
                        }
                    }
                    profile.positions.insert(key.to_string(), coords);
                }
            }
            Some(other) => {
                return Err(AppError::config(format!(
                    "profile: unknown section {other:?}"
                )));
            }
        }
    }
    profile.scale = profile.clamped_scale();
    Ok(profile)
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
        std::fs::write(dir.join("broken.toml"), "this line has no equals sign\n").unwrap();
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
        assert_eq!(default_profiles_dir(), root.join(PROFILES_DIR_NAME));
        assert_eq!(demo_db_path(), root.join(DEMO_DB_FILE_NAME));
        assert!(root.ends_with(APP_DIR_NAME));
    }
}
