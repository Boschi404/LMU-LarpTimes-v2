//! TOML config loading + typed `Config` (hotkeys, panels, voice, server).
//!
//! Wave 3, task I. The `toml` crate is not a direct dependency of this
//! crate (and Cargo.toml is frozen for this subagent), so this module
//! ships a deliberate, documented **TOML subset parser**: sections
//! (`[a.b]` headers), `key = value` pairs, `"strings"`, ints, floats,
//! bools and string arrays. Inline tables and multi-line arrays are
//! rejected with a line-numbered `AppError::Config`. Unknown keys are
//! ignored for forward compatibility.
//!
//! First-run contract: a missing config file is **not** an error —
//! [`Config::load`] returns the built-in defaults (serde-style defaults).
//! A malformed file *is* an error, and `main` falls back to defaults with
//! a warning. `%VAR%` tokens in string paths are expanded from the
//! environment; missing variables are kept literal.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};

use crate::error::{AppError, AppResult};
use crate::voice;

/// Default config path, resolved relative to the working directory.
pub const DEFAULT_CONFIG_PATH: &str = "config/default.toml";

// ---------------------------------------------------------------------------
// Minimal TOML subset representation
// ---------------------------------------------------------------------------

/// One scalar or string-array value of the supported TOML subset.
#[derive(Clone, Debug, PartialEq)]
enum TomlValue {
    Str(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    StrList(Vec<String>),
}

/// Parsed subset document: dotted section path -> (key -> value).
type TomlTable = BTreeMap<String, BTreeMap<String, TomlValue>>;

/// Strips a trailing `#` comment that is not inside a quoted string.
fn strip_comment(line: &str) -> &str {
    let mut in_string = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_string => escaped = true,
            '"' => in_string = !in_string,
            '#' if !in_string => return &line[..idx],
            _ => {}
        }
    }
    line
}

/// Parses a double-quoted TOML basic string starting at `s[0] == '"'`.
/// Returns the decoded value and the remainder after the closing quote.
fn parse_quoted(s: &str, line_no: usize) -> AppResult<(String, &str)> {
    let mut out = String::new();
    let mut chars = s.char_indices().skip(1);
    while let Some((idx, ch)) = chars.next() {
        match ch {
            '"' => return Ok((out, &s[idx + 1..])),
            '\\' => match chars.next() {
                Some((_, 'n')) => out.push('\n'),
                Some((_, 't')) => out.push('\t'),
                Some((_, 'r')) => out.push('\r'),
                Some((_, '"')) => out.push('"'),
                Some((_, '\\')) => out.push('\\'),
                Some((_, other)) => {
                    // Lenient on unknown escapes: keep both characters.
                    out.push('\\');
                    out.push(other);
                }
                None => {
                    return Err(AppError::config(format!(
                        "config line {line_no}: unfinished escape in string"
                    )))
                }
            },
            other => out.push(other),
        }
    }
    Err(AppError::config(format!(
        "config line {line_no}: unterminated string"
    )))
}

/// Parses one scalar/array value (the right-hand side of `key = ...`).
fn parse_value(raw: &str, line_no: usize) -> AppResult<TomlValue> {
    let s = raw.trim();
    if s.starts_with('"') {
        let (value, tail) = parse_quoted(s, line_no)?;
        if !tail.trim().is_empty() {
            return Err(AppError::config(format!(
                "config line {line_no}: unexpected text after string"
            )));
        }
        return Ok(TomlValue::Str(value));
    }
    if s == "true" {
        return Ok(TomlValue::Bool(true));
    }
    if s == "false" {
        return Ok(TomlValue::Bool(false));
    }
    if s.starts_with('[') {
        // String array: ["a", "b"]; non-string members are rejected.
        let inner = s
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .ok_or_else(|| {
                AppError::config(format!(
                    "config line {line_no}: array must be on one line: [\"..\", ..]"
                ))
            })?;
        let mut items = Vec::new();
        for part in split_array_items(inner) {
            let part = part.trim();
            let Some(_) = part.strip_prefix('"') else {
                return Err(AppError::config(format!(
                    "config line {line_no}: arrays support quoted strings only"
                )));
            };
            let (value, tail) = parse_quoted(part, line_no)?;
            if !tail.trim().is_empty() {
                return Err(AppError::config(format!(
                    "config line {line_no}: unexpected text after array item"
                )));
            }
            items.push(value);
        }
        return Ok(TomlValue::StrList(items));
    }
    if let Ok(int_value) = s.parse::<i64>() {
        return Ok(TomlValue::Int(int_value));
    }
    if let Ok(float_value) = s.parse::<f64>() {
        return Ok(TomlValue::Float(float_value));
    }
    Err(AppError::config(format!(
        "config line {line_no}: unsupported value '{s}'"
    )))
}

/// Splits an array body on top-level commas (quotes respected).
fn split_array_items(inner: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_string = false;
    let mut escaped = false;
    for ch in inner.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_string => {
                current.push(ch);
                escaped = true;
            }
            '"' => {
                in_string = !in_string;
                current.push(ch);
            }
            ',' if !in_string => {
                parts.push(std::mem::take(&mut current));
            }
            _ => current.push(ch),
        }
    }
    if !current.trim().is_empty() {
        parts.push(current);
    }
    parts
}

/// Parses the supported TOML subset into a section table.
fn parse_toml_subset(text: &str) -> AppResult<TomlTable> {
    let mut table: TomlTable = BTreeMap::new();
    let mut section = String::new();
    for (idx, raw_line) in text.lines().enumerate() {
        let line_no = idx + 1;
        let line = strip_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[') {
            let Some(name) = inner.strip_suffix(']') else {
                return Err(AppError::config(format!(
                    "config line {line_no}: malformed section header"
                )));
            };
            let name = name.trim();
            if name.is_empty()
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
            {
                return Err(AppError::config(format!(
                    "config line {line_no}: invalid section name '{name}'"
                )));
            }
            section = name.to_string();
            table.entry(section.clone()).or_default();
            continue;
        }
        let Some((key_raw, value_raw)) = line.split_once('=') else {
            return Err(AppError::config(format!(
                "config line {line_no}: expected 'key = value'"
            )));
        };
        let key = key_raw.trim();
        if key.is_empty()
            || !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(AppError::config(format!(
                "config line {line_no}: invalid key '{key}'"
            )));
        }
        let value = parse_value(value_raw, line_no)?;
        table
            .entry(section.clone())
            .or_default()
            .insert(key.to_string(), value);
    }
    Ok(table)
}

/// Replaces `%VAR%` tokens with environment values; missing variables are
/// kept literal so a misconfigured path stays visible instead of silently
/// collapsing to an empty string.
fn expand_env_tokens(template: &str) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) => {
                let name = &after[..end];
                let is_name = !name.is_empty()
                    && name
                        .chars()
                        .all(|c| c.is_ascii_uppercase() || c == '_' || c.is_ascii_digit());
                if is_name {
                    match std::env::var(name) {
                        Ok(value) => out.push_str(&value),
                        Err(_) => out.push_str(&format!("%{name}%")),
                    }
                    rest = &after[end + 1..];
                } else {
                    out.push('%');
                    rest = after;
                }
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

// ---------------------------------------------------------------------------
// Typed config
// ---------------------------------------------------------------------------

/// `[server]` section: dashboard bind address and demo store path.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerConfig {
    /// Bind address for the axum dashboard (default `127.0.0.1:8787`).
    pub bind_addr: SocketAddr,
    /// SQLite demo store path after `%VAR%` expansion.
    pub db_path: PathBuf,
}

impl Default for ServerConfig {
    fn default() -> Self {
        ServerConfig {
            bind_addr: SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 8787),
            db_path: expand_env_tokens("%LOCALAPPDATA%/lmu-larptimes/demo.db").into(),
        }
    }
}

/// `[hotkeys]` section: accelerator strings, one table with docs/PORT.md.
#[derive(Clone, Debug, PartialEq)]
pub struct HotkeyConfig {
    /// Toggle the egui overlay window.
    pub overlay_toggle: String,
    /// Open the dashboard (also used for the dashboard-as-overlay window).
    pub dashboard: String,
    /// Toggle voice callouts at runtime.
    pub voice_toggle: String,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        HotkeyConfig {
            overlay_toggle: "Ctrl+Shift+O".to_string(),
            dashboard: "Ctrl+Shift+D".to_string(),
            voice_toggle: "Ctrl+Shift+V".to_string(),
        }
    }
}

/// `[voice]` section (plus `[voice.phrases]` / `[voice.cooldowns]`).
#[derive(Clone, Debug, PartialEq)]
pub struct VoiceConfig {
    /// Voice callouts are OFF by default; enable explicitly.
    pub enabled: bool,
    /// Phrase templates keyed by callout name (`pit_now`, `flag`, ...).
    pub phrases: BTreeMap<String, String>,
    /// Per-callout cooldown windows in seconds.
    pub cooldowns: BTreeMap<String, f64>,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        VoiceConfig {
            enabled: false,
            phrases: voice::default_phrases(),
            cooldowns: voice::default_cooldowns(),
        }
    }
}

/// `[panels]` section: overlay panel layout profile path.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelsConfig {
    /// TOML layout profile (docs/PORT.md "Overlay layout profiles").
    pub layout_path: PathBuf,
}

impl Default for PanelsConfig {
    fn default() -> Self {
        PanelsConfig {
            layout_path: PathBuf::from("config/overlay-layout.toml"),
        }
    }
}

/// Typed application config: server, hotkeys, voice, panel layout.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Config {
    /// `[server]` section.
    pub server: ServerConfig,
    /// `[hotkeys]` section.
    pub hotkeys: HotkeyConfig,
    /// `[voice]` section.
    pub voice: VoiceConfig,
    /// `[panels]` section.
    pub panels: PanelsConfig,
}

impl Config {
    /// Loads `config/default.toml`; a missing file yields the defaults so a
    /// first run never fails. A malformed file returns `AppError::Config`.
    pub fn load() -> AppResult<Config> {
        Self::load_from(Path::new(DEFAULT_CONFIG_PATH))
    }

    /// Loads an explicit path with the same missing-file contract.
    pub fn load_from(path: &Path) -> AppResult<Config> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Config::default()),
            Err(e) => return Err(AppError::Io(e)),
        };
        Self::from_toml_str(&text)
    }

    /// Parses config text into a [`Config`] over the defaults.
    pub fn from_toml_str(text: &str) -> AppResult<Config> {
        let table = parse_toml_subset(text)?;
        let mut config = Config::default();
        config.apply_table(&table)?;
        Ok(config)
    }

    /// Applies parsed section values over `self`; unknown keys are ignored.
    fn apply_table(&mut self, table: &TomlTable) -> AppResult<()> {
        if let Some(section) = table.get("server") {
            if let Some(value) = section.get("bind_addr") {
                let text = expect_str("server.bind_addr", value)?;
                let bind_addr = text.parse::<SocketAddr>().map_err(|_| {
                    AppError::config(format!(
                        "server.bind_addr: '{text}' is not a valid address (host:port)"
                    ))
                })?;
                self.server.bind_addr = bind_addr;
            }
            if let Some(value) = section.get("db_path") {
                let text = expect_str("server.db_path", value)?;
                self.server.db_path = expand_env_tokens(&text).into();
            }
        }
        if let Some(section) = table.get("hotkeys") {
            for (key, field) in [
                ("overlay_toggle", &mut self.hotkeys.overlay_toggle),
                ("dashboard", &mut self.hotkeys.dashboard),
                ("voice_toggle", &mut self.hotkeys.voice_toggle),
            ] {
                if let Some(value) = section.get(key) {
                    *field = expect_str(&format!("hotkeys.{key}"), value)?;
                }
            }
        }
        if let Some(section) = table.get("voice") {
            if let Some(value) = section.get("enabled") {
                self.voice.enabled = expect_bool("voice.enabled", value)?;
            }
        }
        if let Some(section) = table.get("voice.phrases") {
            for (key, value) in section {
                self.voice.phrases.insert(
                    key.clone(),
                    expect_str(&format!("voice.phrases.{key}"), value)?,
                );
            }
        }
        if let Some(section) = table.get("voice.cooldowns") {
            for (key, value) in section {
                let secs = expect_f64(&format!("voice.cooldowns.{key}"), value)?;
                if !(0.0..=86_400.0).contains(&secs) {
                    return Err(AppError::config(format!(
                        "voice.cooldowns.{key}: {secs} out of range [0, 86400]"
                    )));
                }
                self.voice.cooldowns.insert(key.clone(), secs);
            }
        }
        if let Some(section) = table.get("panels") {
            if let Some(value) = section.get("layout_path") {
                let text = expect_str("panels.layout_path", value)?;
                self.panels.layout_path = expand_env_tokens(&text).into();
            }
        }
        Ok(())
    }
}

/// Extracts a string value or raises a typed-location config error.
fn expect_str(location: &str, value: &TomlValue) -> AppResult<String> {
    match value {
        TomlValue::Str(text) => Ok(text.clone()),
        _ => Err(AppError::config(format!("{location}: expected a string"))),
    }
}

/// Extracts a bool value or raises a typed-location config error.
fn expect_bool(location: &str, value: &TomlValue) -> AppResult<bool> {
    match value {
        TomlValue::Bool(flag) => Ok(*flag),
        _ => Err(AppError::config(format!("{location}: expected a bool"))),
    }
}

/// Extracts a numeric value (int or float) or raises a config error.
fn expect_f64(location: &str, value: &TomlValue) -> AppResult<f64> {
    match value {
        TomlValue::Int(int_value) => Ok(*int_value as f64),
        TomlValue::Float(float_value) => Ok(*float_value),
        _ => Err(AppError::config(format!("{location}: expected a number"))),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// A missing config file yields the built-in defaults (first-run rule).
    #[test]
    fn missing_file_returns_defaults() {
        let path = Path::new("config/definitely-missing-default.toml");
        assert_eq!(Config::load_from(path).unwrap(), Config::default());
    }

    /// The shipped `config/default.toml` parses and carries the documented
    /// contract values (bind address, voice OFF, phrases, cooldowns).
    #[test]
    fn shipped_default_toml_parses() {
        let text = include_str!("../config/default.toml");
        let config = Config::from_toml_str(text).unwrap();
        assert_eq!(
            config.server.bind_addr,
            SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 8787)
        );
        assert!(!config.voice.enabled, "voice must be OFF by default");
        assert_eq!(
            config.voice.phrases.get("pit_now").unwrap(),
            "Box this lap."
        );
        assert_eq!(config.voice.cooldowns.get("sector_delta"), Some(&15.0));
        assert_eq!(config.hotkeys.overlay_toggle, "Ctrl+Shift+O");
        assert_eq!(
            config.panels.layout_path,
            PathBuf::from("config/overlay-layout.toml")
        );
    }

    /// Overrides apply over the defaults; int cooldowns coerce to float.
    #[test]
    fn overrides_apply_over_defaults() {
        let text = "\n\
            [server]\n\
            bind_addr = \"0.0.0.0:9000\"\n\
            [voice]\n\
            enabled = true\n\
            [voice.phrases]\n\
            pit_now = \"Pit, pit.\"\n\
            [voice.cooldowns]\n\
            pit_now = 90\n\
        ";
        let config = Config::from_toml_str(text).unwrap();
        assert!(config.voice.enabled);
        assert_eq!(
            config.server.bind_addr,
            SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::new(0, 0, 0, 0)), 9000)
        );
        assert_eq!(config.voice.phrases.get("pit_now").unwrap(), "Pit, pit.");
        assert_eq!(config.voice.cooldowns.get("pit_now"), Some(&90.0));
        // Untouched keys keep their defaults.
        assert_eq!(config.hotkeys.dashboard, "Ctrl+Shift+D");
    }

    /// Malformed input raises `AppError::Config` (caller falls back).
    #[test]
    fn malformed_text_is_a_config_error() {
        let error = Config::from_toml_str("this line has no key-value shape").unwrap_err();
        assert!(matches!(error, AppError::Config(_)));
        assert!(error.to_string().contains("line 1"));
    }

    /// Wrong value types surface the dotted key in the error message.
    #[test]
    fn wrong_type_is_rejected() {
        let error = Config::from_toml_str("[voice]\nenabled = \"yes\"\n").unwrap_err();
        assert!(matches!(error, AppError::Config(_)));
        assert!(error.to_string().contains("voice.enabled"));
    }

    /// Unsupported syntax is rejected with a line number, not silently.
    #[test]
    fn unsupported_inline_table_is_rejected() {
        let error = Config::from_toml_str("[overlay.panels]\nfuel = { x = 24 }\n").unwrap_err();
        assert!(matches!(error, AppError::Config(_)));
    }

    /// `%VAR%` expansion keeps missing variables literal.
    #[test]
    fn env_expansion_keeps_unknown_vars_literal() {
        assert_eq!(
            expand_env_tokens("%DEFINITELY_NOT_SET_9X%/demo.db"),
            "%DEFINITELY_NOT_SET_9X%/demo.db"
        );
        assert_eq!(expand_env_tokens("plain/path.db"), "plain/path.db");
    }

    /// The default server path expands (or falls back) to a directory that
    /// keeps the app folder name, on every platform.
    #[test]
    fn default_db_path_keeps_app_folder() {
        let rendered = ServerConfig::default().db_path;
        let rendered = rendered.to_string_lossy().to_string();
        assert!(rendered.contains("lmu-larptimes"), "got {rendered}");
        assert!(rendered.ends_with("demo.db"), "got {rendered}");
    }

    /// String arrays parse through the subset (forward compatibility probe).
    #[test]
    fn string_arrays_parse() {
        let table = parse_toml_subset("tags = [\"a\", \"b c\"]\n").unwrap();
        let root = &table[""];
        assert_eq!(
            root.get("tags").unwrap(),
            &TomlValue::StrList(vec!["a".to_string(), "b c".to_string()])
        );
    }

    /// Comments inside strings survive; comments outside are stripped.
    #[test]
    fn comment_stripping_respects_quotes() {
        let table = parse_toml_subset("note = \"box #1\" # real comment\n").unwrap();
        assert_eq!(
            table[""].get("note").unwrap(),
            &TomlValue::Str("box #1".to_string())
        );
    }
}
