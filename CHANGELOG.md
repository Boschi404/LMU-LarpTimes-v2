# Changelog

All notable changes to LMU LarpTimes are documented here. Semver.

## [Unreleased] — v0.1.0 (Rust port, COMPLETE EDITION)

### Added
- Pure domain core (Wave 1): degradation fit with cliff model (Huber IRLS,
  3 tiers, D-02), fuel estimator, tyre remaining life, pit strategist DP
  (D-08/D-09), tyre temp states, compounds + car classes (v1 port),
  pit-stop practice analysis (v1 port), race-director timeline (v1 port),
  weather radar + rain windows, micro-sectors + optimal lap, track map
  (Le Mans 9 corners / 24 micro-sectors), MAD anomaly scan — 123 tests.
- Handling analysis (Wave 2): grip circle per corner with damper
  diagnostics, understeer/oversteer classification per corner phase,
  corner time-loss ranking with coaching hints; traffic loss attribution;
  practice/qualifying/race-pace summaries with thermal timeline.
- Telemetry (Wave 2): deterministic synthetic replay source, struct-complete
  LMU_Data shared-memory adapter (single reconciliation offset table),
  lap-boundary detector (D-12 validity, pit loss floor).
- Storage (Wave 2): SQLite (bundled) in WAL mode, user_version migrations,
  batched writes (one transaction per completed lap), soft delete/restore,
  server-side paging with the four contract indexes.
- Overlay (Wave 3): transparent always-on-top egui window, panel-registry
  runtime (21 panels from design/panels.json), global hotkeys, TOML layout
  profiles, background model refresher (fits never on the UI path).
- Web dashboard (Wave 3): axum server-rendered pages (Overview, Archive,
  Strategy, Handling, Weather, Sessions, Compare, Settings) from the same
  token table, skeleton loading, StateChip, Ctrl+K command palette,
  50k-lap-capable archive.
- Voice assistant (Wave 3): TTS callouts with priority + cooldowns,
  configurable phrases, OFF by default.
- Distribution: single portable exe (zero install), GitHub Release workflow
  with binary size gate (R-11), landing page + download on GitHub Pages.

[Compare releases](https://github.com/Boschi404/LMU-LarpTimes-v2/releases)
