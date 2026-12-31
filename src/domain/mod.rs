//! Pure domain layer: no I/O, no UI, fully deterministic (contract R-09).
//!
//! Wave 1 modules. Later waves add: handling, traffic, summary, live
//! engine, telemetry, store, overlay, web.

pub mod anomaly;
pub mod compounds;
pub mod degradation;
pub mod fuel;
pub mod handling;
pub mod pit_practice;
pub mod race_director;
pub mod sectors;
pub mod strategist;
pub mod summary;
pub mod trackmap;
pub mod traffic;
pub mod types;
pub mod tyre;
pub mod weather_radar;
