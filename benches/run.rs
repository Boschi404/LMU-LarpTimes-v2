//! PERF scaffold benches — mirrors the docs/PORT.md harness equivalents
//! (Wave 3, task I).
//!
//! Cargo.toml has no `[[bench]]` section and is frozen for this subagent,
//! so this file is auto-discovered with the libtest harness (no
//! `criterion_main!`; see PERF.md for the upgrade path). Plain
//! `cargo test` **skips** the measurement body (env-gated), keeping the
//! default test run fast.
//!
//! Exact command (release build — debug timings are meaningless):
//!
//! ```text
//! LARPTIMES_BENCH=1 cargo test --bench run --release -- --nocapture
//! ```
//!
//! Prints one row per target with per-op p50/p95. Floors and verdicts live
//! in PERF.md (scaffold — nothing here claims MEASURED on target hardware).

use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use lmu_larptimes::detector::{DetectorEvent, LapBoundaryDetector};
use lmu_larptimes::domain::degradation::fit_degradation_model;
use lmu_larptimes::domain::strategist::{solve_strategy, StrategyInput};
use lmu_larptimes::domain::types::{DegradationModelFit, LapInput, SessionType};
use lmu_larptimes::store::{LapFilter, LapRow, Store};
use lmu_larptimes::telemetry::synthetic::{SyntheticConfig, SyntheticSource};
use lmu_larptimes::telemetry::TelemetrySource;

/// Frames pulled per telemetry-poll measurement.
const TELEMETRY_FRAMES: usize = 20_000;
/// Frames run through the (cached) overlay model-refresh pipeline.
const OVERLAY_FRAMES: usize = 4_000;
/// Laps seeded before the refresh pipeline so several refits occur.
const SEED_LAPS: usize = 40;
/// Laps in the fabricated dataset for fit/DP benches.
const FABRICATED_LAPS: usize = 200;
/// Race distance for the strategist DP bench (laps).
const DP_RACE_LAPS: usize = 80;
/// Warmup iterations before timed iterations.
const WARMUP_ITERS: usize = 20;
/// Timed iterations for the per-op (non-frame) benches.
const OP_ITERS: usize = 100;
/// Timed iterations for the store cold-start bench (SQLite open is ms-scale).
const COLD_START_ITERS: usize = 12;

/// Timing sample in microseconds.
type SampleUs = f64;

/// Aggregated per-op statistics for one bench row.
#[derive(Clone, Copy, Debug)]
struct Stats {
    iters: usize,
    p50_us: f64,
    p95_us: f64,
}

impl Stats {
    fn from_samples(samples: &mut [SampleUs]) -> Stats {
        samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        Stats {
            iters: samples.len(),
            p50_us: percentile(samples, 50.0),
            p95_us: percentile(samples, 95.0),
        }
    }
}

/// Nearest-rank percentile over sorted samples.
fn percentile(sorted: &[SampleUs], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((p / 100.0) * (sorted.len() as f64 - 1.0)).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

/// Gates the measurement body: plain `cargo test` skips it.
fn bench_enabled() -> bool {
    matches!(
        std::env::var("LARPTIMES_BENCH").as_deref(),
        Ok("1") | Ok("true")
    )
}

/// Entry point: prints the PERF.md scaffold rows when explicitly enabled.
#[test]
fn perf_scaffold() {
    if !bench_enabled() {
        println!(
            "perf scaffold skipped (set LARPTIMES_BENCH=1 and run \
             `cargo test --bench run -- --nocapture`)"
        );
        return;
    }

    let telemetry = bench_telemetry_poll();
    let overlay = bench_overlay_model_refresh();
    let cold_start = bench_cold_start_first_snapshot();
    let dp = bench_strategist_dp();
    let fit = bench_degradation_fit();

    println!(
        "\nPERF scaffold (sourcing: synthetic, seed {}",
        SyntheticConfig::default().seed
    );
    println!(
        "{:<26}{:>9}{:>14}{:>14}{:>12}",
        "bench", "iters", "p50", "p95", "unit"
    );
    print_row("telemetry_poll", &telemetry, "us/frame");
    print_row("overlay_refresh_cached", &overlay, "us/frame");
    print_row("cold_start_snapshot", &cold_start, "us/op");
    print_row("strategist_dp", &dp, "us/solve");
    print_row("degradation_fit", &fit, "us/fit");
    println!("floors + verdict ledger: PERF.md (nothing MEASURED on target hardware here)");
}

fn print_row(name: &str, stats: &Stats, unit: &str) {
    println!(
        "{:<26}{:>9}{:>14.2}{:>14.2}{:>12}",
        name, stats.iters, stats.p50_us, stats.p95_us, unit
    );
}

/// T1 — telemetry poll: pull `TELEMETRY_FRAMES` frames from the synthetic
/// source, timing each `next_frame` call (the R-01 polling loop body).
fn bench_telemetry_poll() -> Stats {
    let mut source = SyntheticSource::new(SyntheticConfig::default());
    let mut samples = Vec::with_capacity(TELEMETRY_FRAMES);
    let mut pulled = 0;
    while pulled < TELEMETRY_FRAMES {
        let start = Instant::now();
        let frame = source.next_frame();
        samples.push(start.elapsed().as_secs_f64() * 1e6);
        match frame {
            Ok(Some(_)) => pulled += 1,
            // Race exhausted before the frame budget: fail loudly (bench
            // contract says 20k frames must exist).
            Ok(None) => panic!("synthetic race exhausted after {pulled} frames"),
            Err(error) => panic!("telemetry source error: {error}"),
        }
    }
    Stats::from_samples(&mut samples)
}

/// T2 — overlay model-refresh pipeline, cached: 4k frames through the lap
/// detector; the degradation fit + strategist DP only re-run when a new
/// lap event lands (fit cache keyed on the persisted lap counter), so the
/// p95 captures the refresh spike and p50 the cached path.
fn bench_overlay_model_refresh() -> Stats {
    // Short laps so 4k frames cover ~10 lap boundaries -> ~10 refits.
    let config = SyntheticConfig {
        pace_s: 20.0,
        total_laps: 12,
        ..SyntheticConfig::default()
    };
    let total_laps = config.total_laps as usize;
    let mut source = SyntheticSource::new(config);
    let mut detector = LapBoundaryDetector::new();

    let mut cached_model = DegradationModelFit::default();
    let cached_laps: Vec<LapInput> = fabricated_laps(SEED_LAPS);

    let mut samples = Vec::with_capacity(OVERLAY_FRAMES);
    let mut refreshed = 0;
    let mut dirty = false;
    for _ in 0..OVERLAY_FRAMES {
        let start = Instant::now();
        let frame = source
            .next_frame()
            .expect("telemetry source error")
            .expect("synthetic race exhausted early; lower pace_s or raise total_laps");
        for event in detector.process_frame(&frame) {
            if matches!(event, DetectorEvent::Lap(_)) {
                dirty = true;
            }
        }
        if dirty {
            // Cache miss: refit + resolve (the overlay refresher's job).
            cached_model = fit_degradation_model(&cached_laps);
            let input = StrategyInput::new(cached_model, total_laps);
            let _plan = solve_strategy(&input);
            dirty = false;
            refreshed += 1;
        }
        samples.push(start.elapsed().as_secs_f64() * 1e6);
    }
    assert!(
        refreshed > 0,
        "no model refresh occurred; bench pipeline is misconfigured"
    );
    assert!(
        cached_model.base_time.is_finite(),
        "cached model must stay finite after refreshes"
    );
    Stats::from_samples(&mut samples)
}

/// T3 — cold start: `Store::open` on a fresh SQLite file, one session,
/// a 50-lap batch write and the first filtered snapshot query, timed as
/// one operation per iteration.
fn bench_cold_start_first_snapshot() -> Stats {
    let mut samples = Vec::with_capacity(COLD_START_ITERS);
    let pid = std::process::id();
    for iter in 0..COLD_START_ITERS {
        let db_path = temp_dir().join(format!("lmu-larptimes-bench-{pid}-{iter}.db"));
        let start = Instant::now();

        let store = Store::open(&db_path).expect("store open");
        let session = store
            .insert_session(
                "Circuit de la Sarthe",
                "Porsche 963",
                SessionType::Race,
                1_719_000_000_000,
                None,
            )
            .expect("insert session");
        let rows = fabricated_lap_rows(session.id, 50);
        store.insert_lap_batch(&rows).expect("insert lap batch");
        let filter = LapFilter {
            session_id: Some(session.id),
            ..LapFilter::default()
        };
        let snapshot = store.get_filtered_laps(&filter).expect("first snapshot");

        samples.push(start.elapsed().as_secs_f64() * 1e6);
        assert_eq!(snapshot.len(), 50, "first snapshot must see all laps");
        drop(store);
        let _ = fs::remove_file(&db_path);
    }
    Stats::from_samples(&mut samples)
}

/// T4 — strategist DP: solve an 80-lap race (3-stop budget, fitted model)
/// per iteration.
fn bench_strategist_dp() -> Stats {
    let model = fit_degradation_model(&fabricated_laps(FABRICATED_LAPS));
    for _ in 0..WARMUP_ITERS {
        let _ = solve_strategy(&StrategyInput::new(model, DP_RACE_LAPS));
    }
    let mut samples = Vec::with_capacity(OP_ITERS);
    for _ in 0..OP_ITERS {
        let start = Instant::now();
        let result = solve_strategy(&StrategyInput::new(model, DP_RACE_LAPS));
        samples.push(start.elapsed().as_secs_f64() * 1e6);
        assert!(result.optimal.is_some(), "DP bench race must be feasible");
    }
    Stats::from_samples(&mut samples)
}

/// T5 — degradation fit: centred design + slope prior + plausibility
/// window over the fabricated dataset, per iteration.
fn bench_degradation_fit() -> Stats {
    let laps = fabricated_laps(FABRICATED_LAPS);
    for _ in 0..WARMUP_ITERS {
        let _ = fit_degradation_model(&laps);
    }
    let mut samples = Vec::with_capacity(OP_ITERS);
    for _ in 0..OP_ITERS {
        let start = Instant::now();
        let model = fit_degradation_model(&laps);
        samples.push(start.elapsed().as_secs_f64() * 1e6);
        assert!(model.base_time.is_finite(), "fit must stay finite");
    }
    Stats::from_samples(&mut samples)
}

// ---------------------------------------------------------------------------
// Deterministic fixtures (synthetic, seeded by construction — no PRNG)
// ---------------------------------------------------------------------------

/// Deterministic degradation-shaped lap set (D-01 shape: base + fuel +
/// tyre age + cliff term, plus mild noise and some invalid laps).
fn fabricated_laps(count: usize) -> Vec<LapInput> {
    (0..count)
        .map(|i| {
            let age = (i % 30) as f64;
            let noise = ((i * 7) % 11) as f64 * 0.03;
            let lap_time = 90.0 + 0.045 * age + (age - 22.0).max(0.0) * 0.35 + noise;
            LapInput {
                lap_time_s: lap_time,
                fuel_start_l: 110.0 - 3.0 * age,
                tyre_age_laps: age as usize,
                // Every 17th lap is flagged invalid (D-12 filter path).
                valid: i % 17 != 0,
            }
        })
        .collect()
}

/// Deterministic `LapRow` batch for the store bench (valid JSON sectors).
fn fabricated_lap_rows(session_id: i64, count: u32) -> Vec<LapRow> {
    (1..=count)
        .map(|lap_number| {
            let age = lap_number % 30;
            LapRow {
                id: 0,
                session_id,
                lap_number,
                lap_time_s: Some(90.0 + 0.045 * f64::from(age)),
                fuel_start_l: Some(110.0 - 3.0 * f64::from(age)),
                fuel_end_l: Some(107.0 - 3.0 * f64::from(age)),
                tyre_age_laps: age,
                compound: Some("Hypercar".to_string()),
                wear: [1.0 - 0.01 * f64::from(age); 4],
                temp: [88.0 + f64::from(age); 4],
                damper: [0.0; 4],
                sector_times_json: "{\"s1\":30.0,\"s2\":30.0,\"s3\":30.0}".to_string(),
                valid: true,
                is_deleted: false,
            }
        })
        .collect()
}

/// Scratch directory for the cold-start DB files.
fn temp_dir() -> PathBuf {
    std::env::temp_dir()
}
