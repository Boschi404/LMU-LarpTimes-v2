// src/telemetry/frame.rs
//! D-10 logical frame re-export, the [`TelemetrySource`] contract and the
//! R-01 [`FrameRatePolicy`] (zero busy-wait pacing).
//!
//! The logical frame shape itself lives in `domain::types` (frozen D-10
//! contract); this module re-exports it so telemetry consumers have one
//! import point. Sources are pull-based: `next_frame` never sleeps and
//! never spins -- pacing is applied by the consumer loop through the
//! rate policy, which always sleeps at least `min_sleep_ms` (R-01).

use std::thread;
use std::time::Duration;

use crate::error::AppResult;

// Re-export of the frozen D-10 logical frame (single shape every source
// maps onto). Values are SI-ish per R-03: seconds, litres, Celsius, m/s.
pub use crate::domain::types::TelemetryFrame;

/// A telemetry source producing D-10 [`TelemetryFrame`]s.
///
/// Pull-based contract (v1 `get_next_frame` semantics, fallible per R-04):
/// implementations return `Ok(Some(frame))` when a frame is available and
/// `Ok(None)` when there is no signal yet or the source is exhausted.
/// Errors are reserved for hard source failures (decode, mapping); frame
/// parsing must never abort the consumer loop (R-04).
pub trait TelemetrySource {
    /// Pulls the next frame; `Ok(None)` when no frame is available.
    fn next_frame(&mut self) -> AppResult<Option<TelemetryFrame>>;
}

/// R-01 default telemetry cadence: 20 Hz.
pub const DEFAULT_TARGET_HZ: u32 = 20;
/// R-01 floor: no polling sleep anywhere may be shorter than 50 ms.
pub const MIN_SLEEP_MS_FLOOR: u64 = 50;

/// Telemetry loop pacing policy (R-01): zero busy-wait, sleeps only.
///
/// The consumer thread calls [`FrameRatePolicy::throttle`] between
/// `next_frame` pulls; the effective interval is the frame tick derived
/// from `target_hz`, never shorter than `min_sleep_ms`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameRatePolicy {
    /// Target telemetry cadence in frames per second.
    pub target_hz: u32,
    /// Lower bound (milliseconds) for every pacing sleep (R-01 floor).
    pub min_sleep_ms: u64,
}

impl Default for FrameRatePolicy {
    fn default() -> Self {
        FrameRatePolicy {
            target_hz: DEFAULT_TARGET_HZ,
            min_sleep_ms: MIN_SLEEP_MS_FLOOR,
        }
    }
}

impl FrameRatePolicy {
    /// Builds a policy; `target_hz` is clamped to at least 1.
    pub fn new(target_hz: u32, min_sleep_ms: u64) -> Self {
        FrameRatePolicy {
            target_hz: target_hz.max(1),
            min_sleep_ms,
        }
    }

    /// The pacing interval: the `target_hz` tick, floored by
    /// `min_sleep_ms` (R-01: no sleep shorter than 50 ms anywhere).
    pub fn frame_interval(&self) -> Duration {
        let tick_ms = (1000 / self.target_hz) as u64;
        let tick = Duration::from_millis(tick_ms);
        let floor = Duration::from_millis(self.min_sleep_ms);
        if tick < floor {
            floor
        } else {
            tick
        }
    }

    /// Same interval in seconds (convenience for sim-time math).
    pub fn frame_interval_secs(&self) -> f64 {
        self.frame_interval().as_secs_f64()
    }

    /// Sleeps exactly one frame interval. Blocking sleep only: the
    /// telemetry loop never busy-waits (R-01).
    pub fn throttle(&self) {
        thread::sleep(self.frame_interval());
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Default policy carries the R-01 contract values (20 Hz, 50 ms floor).
    #[test]
    fn default_policy_matches_r01() {
        let policy = FrameRatePolicy::default();
        assert_eq!(policy.target_hz, 20);
        assert_eq!(policy.min_sleep_ms, 50);
    }

    /// The default interval is the 20 Hz tick (50 ms).
    #[test]
    fn default_interval_is_twenty_hz_tick() {
        let policy = FrameRatePolicy::default();
        assert_eq!(policy.frame_interval(), Duration::from_millis(50));
        assert!((policy.frame_interval_secs() - 0.05).abs() < 1e-12);
    }

    /// Faster target rates cannot break the 50 ms floor (R-01).
    #[test]
    fn faster_targets_are_floored_by_min_sleep() {
        let policy = FrameRatePolicy::new(60, MIN_SLEEP_MS_FLOOR);
        assert_eq!(policy.frame_interval(), Duration::from_millis(50));
    }

    /// Slower target rates win over the floor.
    #[test]
    fn slower_targets_extend_the_interval() {
        let policy = FrameRatePolicy::new(10, MIN_SLEEP_MS_FLOOR);
        assert_eq!(policy.frame_interval(), Duration::from_millis(100));
    }

    /// Target rate is clamped to at least 1 Hz (no division by zero).
    #[test]
    fn target_hz_is_clamped_to_one() {
        let policy = FrameRatePolicy::new(0, 0);
        assert_eq!(policy.target_hz, 1);
        assert_eq!(policy.frame_interval(), Duration::from_millis(1000));
    }

    /// The source trait is object-safe and pull-based: a counting source
    /// yields N frames then `Ok(None)`.
    #[test]
    fn telemetry_source_is_a_pull_based_trait_object() {
        struct CountingSource {
            left: u32,
        }
        impl TelemetrySource for CountingSource {
            fn next_frame(&mut self) -> AppResult<Option<TelemetryFrame>> {
                if self.left == 0 {
                    return Ok(None);
                }
                self.left -= 1;
                Ok(Some(TelemetryFrame::default()))
            }
        }

        let mut source: Box<dyn TelemetrySource> = Box::new(CountingSource { left: 3 });
        let mut pulled = 0;
        loop {
            match source.next_frame() {
                Ok(Some(_)) => pulled += 1,
                Ok(None) => break,
                Err(_) => panic!("counting source must not fail"),
            }
        }
        assert_eq!(pulled, 3);
    }
}
