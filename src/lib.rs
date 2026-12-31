//! LMU LarpTimes — Pit Strategist (Rust port of the Arena build).
//!
//! Layered per the frozen contract: domain (pure, deterministic) →
//! telemetry → store → overlay/web. English everywhere, no panics in
//! libraries (thiserror), units converted only in `units`.

pub mod detector;
pub mod domain;
pub mod error;
pub mod store;
pub mod telemetry;
pub mod units;
