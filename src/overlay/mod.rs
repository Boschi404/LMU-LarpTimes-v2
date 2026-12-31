// src/overlay/mod.rs
//! Overlay (egui): transparent borderless always-on-top window, panel
//! registry runtime, compact views over the domain caches, global hotkeys,
//! TOML layout profiles and the background model refresher (R-01/R-02).
//!
//! Layers (docs/UI-ARCH.md):
//! - shell: `app.rs` (eframe App, click-through via the egui-winit winit
//!   `set_cursor_hittest` bridge, profile persistence)
//! - registry: `registry.rs` + `icons.rs` + `tokens.rs` (the design
//!   contract files parsed at runtime; no hard-coded panel list)
//! - panels: `panels/*` (compact views, one arm per registry entry)
//! - cache: `refresher.rs` + `snapshot.rs` (models recomputed ONLY on a
//!   new completed lap; the UI thread reads the cached snapshot).
//!
//! Public API (consumed by `main.rs`):
//! - [`OverlayConfig`] / [`OverlayConfig::synthetic_default`]
//! - [`run_overlay`] (blocks until the window closes)

pub mod app;
pub mod hotkeys;
pub mod icons;
pub mod panels;
pub mod profile;
pub mod refresher;
pub mod registry;
pub mod snapshot;
pub mod tokens;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use hotkeys::{HotkeyConfig, HotkeyManager};
use profile::LayoutProfile;
use refresher::{Refresher, SharedSnapshot};
use registry::PanelRegistry;
use tokens::Theme;

/// Re-exports used by `main.rs` and the dashboard-as-overlay hook.
pub use hotkeys::{HotkeyAction as OverlayHotkeyAction, HotkeyConfig as OverlayHotkeyConfig};
pub use profile::LayoutProfile as OverlayLayoutProfile;
pub use refresher::RefreshCounters;
pub use registry::{PanelDef, PanelRegistry as OverlayPanelRegistry};
pub use snapshot::Snapshot as OverlaySnapshot;

/// Overlay configuration (frozen API for `main.rs`).
#[derive(Debug, Clone)]
pub struct OverlayConfig {
    /// SQLite database path (store-backed archive panel; created on
    /// demand under the app data dir by `synthetic_default`).
    pub db_path: PathBuf,
    /// Global hotkey bindings.
    pub hotkeys: HotkeyConfig,
    /// Preferred panel ids in order (empty = registry file order).
    pub panels: Vec<String>,
    /// Layout profile seed (name, visibility, positions, scale).
    pub layout: LayoutProfile,
    /// Synthetic telemetry source configuration (demo replay).
    pub synthetic: crate::telemetry::SyntheticConfig,
    /// Profiles directory (TOML layout persistence).
    pub profiles_dir: PathBuf,
    /// Telemetry pull pacing (R-01).
    pub frame_policy: crate::telemetry::FrameRatePolicy,
    /// Overlay window size in points.
    pub window_size: [f32; 2],
    /// Race length hint for fuel/strategy math (`None` = estimate).
    pub race_laps_hint: Option<u32>,
}

impl OverlayConfig {
    /// Demo configuration: synthetic telemetry replay over a demo database
    /// under `%LOCALAPPDATA%\lmu-larptimes` (the 20-lap Sarthe race).
    pub fn synthetic_default() -> Self {
        let root = profile::app_data_root();
        OverlayConfig {
            db_path: root.join(profile::DEMO_DB_FILE_NAME),
            hotkeys: HotkeyConfig::default(),
            panels: Vec::new(),
            layout: LayoutProfile::default(),
            synthetic: crate::telemetry::SyntheticConfig::default(),
            profiles_dir: profile::default_profiles_dir(),
            frame_policy: crate::telemetry::FrameRatePolicy::default(),
            window_size: [480.0, 720.0],
            race_laps_hint: Some(crate::telemetry::synthetic::DEFAULT_TOTAL_LAPS),
        }
    }
}

/// Runs the overlay (blocks until the window closes).
///
/// Best-effort wiring, all documented:
/// - the store is opened at `db_path`; a failure keeps the overlay alive
///   with NO DATA archive chips (R-04, no panic);
/// - hotkey registrations that fail (binding already taken) degrade and
///   are surfaced in the settings surface;
/// - the telemetry loop pulls the synthetic source on a worker thread at
///   the R-01 pacing, recomputing models only on lap boundaries (R-02).
pub fn run_overlay(cfg: OverlayConfig) -> Result<(), crate::error::AppError> {
    let registry = PanelRegistry::embedded()?;
    let theme: Theme = tokens::overlay_theme()?;

    // Store: best-effort open (create the parent dir for the demo path).
    let store = open_store_best_effort(&cfg.db_path);

    // Refresher + shared snapshot handle for the UI thread.
    let refresher = Refresher::new(store, cfg.race_laps_hint);
    let shared: SharedSnapshot = refresher.snapshot_handle();

    // Telemetry worker (R-01 paced; stopped when the window closes).
    let stop_flag = Arc::new(AtomicBool::new(false));
    let source = Box::new(crate::telemetry::SyntheticSource::new(
        cfg.synthetic.clone(),
    ));
    let handle = refresher::spawn_source_thread(
        refresher,
        Arc::clone(&shared),
        source,
        cfg.frame_policy,
        move || {
            // Per-frame repaint requests are driven by the app loop
            // instead (the egui Context does not exist before run_native
            // starts); this closure stays a cheap no-op until then.
        },
        Arc::clone(&stop_flag),
    );

    // Hotkeys: fail-soft registration.
    let (hotkeys, failures) = HotkeyManager::register_best_effort(&cfg.hotkeys);
    let hotkey_failures = failures
        .into_iter()
        .map(|(action, error)| (action, error.to_string()))
        .collect();

    // Profile: saved file wins over the config seed.
    let profile = profile::load_or_default(&cfg.profiles_dir, &cfg.layout);

    // Blocking eframe run; the app stops the worker on exit.
    let result = app::run_app(
        cfg,
        registry,
        theme,
        shared,
        hotkeys,
        hotkey_failures,
        profile,
        Arc::clone(&stop_flag),
    );
    stop_flag.store(true, Ordering::Relaxed);
    let _ = handle.join();
    result
}

/// Opens the store, creating the parent directory; failures degrade to
/// `None` (documented in `run_overlay`).
fn open_store_best_effort(db_path: &std::path::Path) -> Option<crate::store::Store> {
    if let Some(parent) = db_path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            eprintln!("overlay: cannot create data dir {}: {e}", parent.display());
            return None;
        }
    }
    match crate::store::Store::open(db_path) {
        Ok(store) => Some(store),
        Err(e) => {
            eprintln!("overlay: store unavailable ({}): {e}", db_path.display());
            None
        }
    }
}

/// Dashboard-as-overlay hook (frozen API): opens the dashboard page in
/// overlay mode. The dashboard surface ships in the web wave; this stub
/// is intentionally a documented no-op so the hotkey binding and the
/// palette action already exist.
pub fn open_dashboard_overlay() {
    // TODO(dashboard wave): drive the web surface into overlay mode here
    // (same registry, dashboard drill-down routes). Intentionally inert.
}

/// Headless test support: synthetic snapshots shared by the panel tests.
#[cfg(test)]
pub(crate) mod test_support {
    use super::refresher::Refresher;
    use super::snapshot::Snapshot;

    /// Boundary frame for a deterministic race at lap `lap`.
    pub(crate) fn race_frame(lap: i32) -> crate::domain::types::TelemetryFrame {
        use crate::domain::types::{AppState, Compound, PitState, SessionType, TelemetryFrame};
        let age = lap.max(1) as f64;
        let cliff_excess = (age - 8.0).max(0.0);
        TelemetryFrame {
            session_type: SessionType::Race,
            session_state: AppState::Replay,
            car_name: "Porsche 963".to_string(),
            track_name: "Circuit de la Sarthe".to_string(),
            lap_number: lap,
            lap_start_et: 1_711_000_000_000 + (lap.max(0) as u64) * 95_000,
            current_lap_time: 0.0,
            last_lap_time: 95.0 + 0.05 * age + 0.30 * cliff_excess,
            fuel_level_l: (110.0 - 3.0 * age).max(0.0),
            wear: [1.0 - 0.012 * age; 4],
            temp: [90.0, 91.0, 88.0, 87.0],
            damper: [30.0, 28.0, 24.0, 22.0],
            compound: Compound::Medium,
            track_temp_c: 28.0,
            ambient_temp_c: 21.0,
            wetness: 0.0,
            in_pit: false,
            pit_state: PitState::None,
            position: 3,
            speed: 72.0,
            sector_index: 0,
        }
    }

    /// A snapshot from the REAL synthetic replay (all `laps` completed)
    /// with the race-length hint set - the canonical populated fixture.
    pub(crate) fn synthetic_snapshot(laps: u32) -> Snapshot {
        let mut refresher = Refresher::new(None, Some(laps));
        use crate::telemetry::TelemetrySource as _;
        let mut source =
            crate::telemetry::SyntheticSource::new(crate::telemetry::SyntheticConfig::default());
        while let Ok(Some(frame)) = source.next_frame() {
            refresher.step(&frame);
            if refresher.laps().len() >= laps as usize {
                break;
            }
        }
        (*refresher.snapshot()).clone()
    }
}

// ---------------------------------------------------------------------------
// Tests (API contract level)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// `synthetic_default` produces the contract paths under the app data
    /// root and the demo race parameters.
    #[test]
    fn synthetic_default_matches_the_contract() {
        let cfg = OverlayConfig::synthetic_default();
        assert!(cfg.db_path.ends_with(profile::DEMO_DB_FILE_NAME));
        assert!(cfg
            .db_path
            .to_string_lossy()
            .contains(profile::APP_DIR_NAME));
        assert_eq!(cfg.profiles_dir, profile::default_profiles_dir());
        assert_eq!(cfg.hotkeys.show_hide, hotkeys::DEFAULT_SHOW_HIDE);
        assert_eq!(
            cfg.synthetic.total_laps,
            crate::telemetry::synthetic::DEFAULT_TOTAL_LAPS
        );
        assert_eq!(cfg.race_laps_hint, Some(cfg.synthetic.total_laps));
        assert!(cfg.panels.is_empty(), "empty = registry order");
        assert!(cfg.frame_policy.min_sleep_ms >= 50, "R-01 floor");
    }

    /// `run_overlay` validates the design contracts before any window is
    /// created: a registry/token failure surfaces as `AppError::Config`
    /// without spawning the telemetry thread (contract parse check).
    #[test]
    fn embedded_contracts_validate() {
        assert!(PanelRegistry::embedded().is_ok());
        assert!(tokens::overlay_theme().is_ok());
    }

    /// The dashboard-as-overlay hook exists and is inert (frozen API).
    #[test]
    fn dashboard_overlay_hook_is_inert() {
        open_dashboard_overlay();
    }

    /// The store best-effort open creates the parent directory.
    #[test]
    fn store_open_creates_the_demo_dir() {
        let dir = std::env::temp_dir().join(format!("lmu_overlay_store_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("demo.db");
        let store = open_store_best_effort(&path);
        assert!(store.is_some(), "demo store opens");
        assert!(dir.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The race frame fixture is deterministic (R-09) and matches the
    /// synthetic race shape.
    #[test]
    fn race_frame_fixture_is_deterministic() {
        let a = test_support::race_frame(5);
        let b = test_support::race_frame(5);
        assert_eq!(a, b);
        assert!(a.last_lap_time > 95.0);
    }
}
