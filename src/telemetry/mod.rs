// src/telemetry/mod.rs
//! Telemetry sources producing D-10 [`crate::domain::types::TelemetryFrame`]s.
//!
//! Submodules:
//! - `frame`: the [`TelemetrySource`] trait, the [`FrameRatePolicy`]
//!   (R-01: 20 Hz, 50 ms floor, zero busy-wait) and the logical frame
//!   re-export.
//! - `synthetic`: deterministic seeded race replay (R-09), lap-level
//!   simulation plus a 20 Hz frame source.
//! - `shm`: struct-complete LMU/rF2 shared-memory adapter; the byte
//!   offset table there is the single reconciliation point with the SDK
//!   headers (docs/PORT.md).
//!
//! All sources are pull-based and fallible per R-04: source failures are
//! `AppError::Telemetry`, never panics, and no `next_frame` ever sleeps
//! -- pacing belongs to the consumer loop via the rate policy.

pub mod frame;
pub mod shm;
pub mod synthetic;

pub use frame::{FrameRatePolicy, TelemetryFrame, TelemetrySource};
pub use shm::{
    decode_shm_frame, encode_shm_frame, ShmTelemetry, DEFAULT_SHM_MAP_NAME, SHM_STRUCT_SIZE,
    SHM_VERSION,
};
pub use synthetic::{
    Mulberry32, SimState, SimulatedLap, SimulatedPitStop, SyntheticConfig, SyntheticRace,
    SyntheticSource, WeatherMode,
};
