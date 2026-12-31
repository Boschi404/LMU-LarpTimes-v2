// src/web/selftest.rs
//! `/api/selftest`: re-runs the frozen contract checks (D-rules + the
//! documented T-vectors) against the live domain + store layers and reports
//! them as machine-readable JSON. Store-write checks run on a throwaway
//! in-memory database so the live demo store is never touched.

use crate::domain::degradation::fit_degradation_model;
use crate::domain::handling::{grip_circle, GRIP_STROKE_MM};
use crate::domain::strategist::{solve_strategy, StrategyInput};
use crate::domain::types::{
    Compound, DegradationModelFit, LapInput, CLIFF_THRESHOLD, COMPOUND_TEMP_WINDOWS,
    COMPOUND_WEAR_RATES, DEFAULT_ALPHA, DEFAULT_BETA1, DEFAULT_CLIFF, WEAR_RATE_MEDIUM,
};
use crate::domain::weather_radar::{forecast_weather, WeatherSample};
use crate::error::AppResult;
use crate::store::{LapFilter, LapRow, Store};

/// One executed contract check.
pub(crate) struct ContractCheck {
    /// Stable check id (T-V/D-rule prefixed).
    pub name: &'static str,
    /// True when the check passed.
    pub pass: bool,
    /// Human detail on failure (and short confirmation on pass).
    pub detail: String,
}

/// Runs the full battery. `store` is the live store (read-only checks).
pub(crate) fn run_selftest(store: &Store) -> AppResult<Vec<ContractCheck>> {
    let mut checks = vec![
        check_tv1_model_vector(),
        check_tv5_strategy_vector(),
        check_d03_wear_rates(),
        check_d07_temp_windows(),
        check_d05_compound_life(),
        check_d02_fit_recovers_planted_model(),
        check_grip_circle_symmetry(),
        check_weather_rising_wetness(),
        check_anomaly_flags_outlier(),
    ];
    checks.push(check_store_soft_delete_roundtrip()?);
    checks.push(check_store_batch_atomicity()?);
    checks.push(check_archive_paging_invariant(store)?);
    checks.push(check_demo_seed_present(store)?);
    Ok(checks)
}

/// Wraps a boolean assertion with detail text.
fn verdict(name: &'static str, pass: bool, detail: &str) -> ContractCheck {
    ContractCheck {
        name,
        pass,
        detail: detail.to_string(),
    }
}

/// T-V1: predict(10, 40) on the documented model is exactly 97.70 s.
fn check_tv1_model_vector() -> ContractCheck {
    let model = DegradationModelFit {
        base_time: 95.0,
        alpha: 0.04,
        beta_1: 0.05,
        beta_2: 0.30,
        cliff_lap: 8.0,
    };
    let predicted = model.predict(10.0, 40.0);
    verdict(
        "tv1_model_predict_vector",
        (predicted - 97.70).abs() < 1e-9,
        &format!("predict(10, 40) = {predicted:.4}, expected 97.70"),
    )
}

/// T-V5 (DECISIONS section 3 reading): 20 laps, 10-lap stint life, 40 L
/// tank, 3.0 L/lap, 28 s pit loss -> exactly one stop on lap 10, 1828.0 s.
fn check_tv5_strategy_vector() -> ContractCheck {
    let model = DegradationModelFit {
        base_time: 90.0,
        alpha: 0.0,
        beta_1: 0.0,
        beta_2: 0.0,
        cliff_lap: DEFAULT_CLIFF,
    };
    let mut input = StrategyInput::new(model, 20);
    input.fuel_capacity_l = 40.0;
    input.consumption_l_per_lap = 3.0;
    input.pit_loss_s = 28.0;
    input.max_stint_laps = 10;
    let result = solve_strategy(&input);
    match result.optimal {
        Some(plan) => {
            let one_stop_lap10 = plan.stops == 1 && plan.pit_laps == [10];
            let total_ok = (plan.total_time_s - 1828.0).abs() < 1e-6;
            verdict(
                "tv5_strategy_one_stop_on_lap10",
                one_stop_lap10 && total_ok,
                &format!(
                    "stops={}, pit_laps={:?}, total={:.1}",
                    plan.stops, plan.pit_laps, plan.total_time_s
                ),
            )
        }
        None => verdict(
            "tv5_strategy_one_stop_on_lap10",
            false,
            "no feasible plan for the vector",
        ),
    }
}

/// D-03: the wear-rate table matches the frozen constants.
fn check_d03_wear_rates() -> ContractCheck {
    let ok = COMPOUND_WEAR_RATES
        .iter()
        .all(|(compound, rate)| (compound.wear_rate() - *rate).abs() < f64::EPSILON)
        && (WEAR_RATE_MEDIUM - 0.065).abs() < f64::EPSILON;
    verdict(
        "d03_wear_rate_table",
        ok,
        "per-compound rates match D-03 constants",
    )
}

/// D-07: the temperature-window table matches the compound methods.
fn check_d07_temp_windows() -> ContractCheck {
    let ok = COMPOUND_TEMP_WINDOWS
        .iter()
        .all(|(compound, window)| compound.temp_window() == *window);
    verdict(
        "d07_temp_window_table",
        ok,
        "per-compound windows match D-07 constants",
    )
}

/// D-05: medium compound life from full tread = floor(0.70/0.065) = 10 laps.
fn check_d05_compound_life() -> ContractCheck {
    let life = crate::domain::strategist::compound_life_laps(Compound::Medium);
    let expected = ((1.0 - CLIFF_THRESHOLD) / WEAR_RATE_MEDIUM).floor() as usize;
    verdict(
        "d05_compound_life_medium",
        life == expected && expected == 10,
        &format!("medium life = {life} laps (expected {expected})"),
    )
}

/// D-02: the IRLS fit recovers an exactly-planted linear model (base 95,
/// alpha 0.04, beta1 0.05) on 30 clean laps.
fn check_d02_fit_recovers_planted_model() -> ContractCheck {
    let laps: Vec<LapInput> = (1_usize..=30)
        .map(|age| LapInput {
            lap_time_s: 95.0 + 0.04 * 40.0 + 0.05 * age as f64,
            fuel_start_l: 40.0,
            tyre_age_laps: age,
            valid: true,
        })
        .collect();
    let model = fit_degradation_model(&laps);
    let ok = (model.base_time - 95.0).abs() < 1e-6
        && (model.alpha - DEFAULT_ALPHA).abs() < 1e-4
        && (model.beta_1 - DEFAULT_BETA1).abs() < 1e-4;
    verdict(
        "d02_fit_recovers_planted_model",
        ok,
        &format!(
            "base={:.4} alpha={:.4} beta1={:.4}",
            model.base_time, model.alpha, model.beta_1
        ),
    )
}

/// Handling: symmetric inputs give exact balance and a neutral summary.
fn check_grip_circle_symmetry() -> ContractCheck {
    let wear = [1.0, 1.0, 1.0, 1.0];
    let temp = [90.0, 90.0, 90.0, 90.0];
    let damper = [GRIP_STROKE_MM * 0.5; 4];
    let circle = grip_circle(wear, temp, damper);
    verdict(
        "grip_circle_symmetric_is_balanced",
        circle.balance.abs() < 1e-9
            && circle.summary == crate::domain::handling::BalanceSummary::Balanced,
        &format!(
            "balance={:.4} summary={}",
            circle.balance,
            circle.summary.as_str()
        ),
    )
}

/// A-5: a rising wetness ramp must leave the dry band by the horizon.
fn check_weather_rising_wetness() -> ContractCheck {
    let samples: Vec<WeatherSample> = (0..10)
        .map(|i| WeatherSample {
            minute: i as f64,
            track_temp_c: 30.0,
            ambient_temp_c: 20.0,
            wetness: (i as f64) * 0.05,
        })
        .collect();
    let forecast = forecast_weather(&samples);
    verdict(
        "weather_rising_wetness_leaves_dry",
        forecast.available && forecast.rain_risk != crate::domain::weather_radar::RainRisk::Dry,
        &format!(
            "risk={:?} wetness@horizon={:.2}",
            forecast.rain_risk, forecast.wetness
        ),
    )
}

/// MAD anomaly scan flags one planted outlier among clean laps.
fn check_anomaly_flags_outlier() -> ContractCheck {
    let mut laps: Vec<crate::domain::sectors::LapRecord> = (1_u32..=12)
        .map(|n| crate::domain::sectors::LapRecord {
            lap_number: n,
            lap_time_s: Some(95.0),
            valid: true,
            tyre_age: n,
            fuel_start_l: Some(40.0),
            ..crate::domain::sectors::LapRecord::default()
        })
        .collect();
    laps.push(crate::domain::sectors::LapRecord {
        lap_number: 13,
        lap_time_s: Some(120.0),
        valid: true,
        tyre_age: 13,
        fuel_start_l: Some(40.0),
        ..crate::domain::sectors::LapRecord::default()
    });
    let report = crate::domain::anomaly::detect_lap_time_anomalies(&laps);
    let flagged = report.flags.iter().any(|flag| flag.lap_number == 13);
    verdict(
        "anomaly_scan_flags_outlier",
        flagged,
        &format!(
            "{} flags over {} laps",
            report.flags.len(),
            report.evaluated
        ),
    )
}

/// Store: soft delete hides a lap and restore brings it back (in-memory db).
fn check_store_soft_delete_roundtrip() -> AppResult<ContractCheck> {
    let store = Store::open_in_memory()?;
    let session = store.insert_session(
        "Sebring",
        "Porsche 963",
        crate::domain::types::SessionType::Practice,
        1_000,
        None,
    )?;
    let rows = [fixture_lap(session.id, 1, 95.0)];
    let ids = store.insert_lap_batch(&rows)?;
    let default_filter = LapFilter::default();
    let before = store.count_laps(&default_filter)?;
    store.soft_delete_lap(ids[0])?;
    let during = store.count_laps(&default_filter)?;
    store.restore_lap(ids[0])?;
    let after = store.count_laps(&default_filter)?;
    Ok(verdict(
        "store_soft_delete_roundtrip",
        before == 1 && during == 0 && after == 1,
        &format!("counts before/during/after = {before}/{during}/{after}"),
    ))
}

/// Store: a failing batch rolls the whole transaction back (FK violation).
fn check_store_batch_atomicity() -> AppResult<ContractCheck> {
    let store = Store::open_in_memory()?;
    let session = store.insert_session(
        "Spa",
        "Ferrari 499P",
        crate::domain::types::SessionType::Race,
        2_000,
        None,
    )?;
    let good = fixture_lap(session.id, 1, 96.0);
    let mut bad = fixture_lap(session.id, 2, 97.0);
    bad.session_id = 999_999; // FK violation
    let count_before = store.count_laps(&LapFilter::default())?;
    let batch_failed = store.insert_lap_batch(&[good, bad]).is_err();
    let count_after = store.count_laps(&LapFilter::default())?;
    Ok(verdict(
        "store_batch_is_atomic",
        batch_failed && count_before == count_after,
        &format!("batch rejected={batch_failed}, counts {count_before}/{count_after}"),
    ))
}

/// Archive: paging windows partition the total without overlap on the demo
/// store (uses the smallest page size over the first pages).
fn check_archive_paging_invariant(store: &Store) -> AppResult<ContractCheck> {
    let total = store.count_laps(&LapFilter::default())?;
    let page_size = 10_u32;
    let first = store.get_filtered_laps(&LapFilter {
        page_size,
        offset: 0,
        ..LapFilter::default()
    })?;
    let second = store.get_filtered_laps(&LapFilter {
        page_size,
        offset: page_size,
        ..LapFilter::default()
    })?;
    let no_overlap = first.iter().all(|a| second.iter().all(|b| a.id != b.id));
    let sized = first.len() <= page_size as usize && second.len() <= page_size as usize;
    Ok(verdict(
        "archive_paging_invariant",
        no_overlap && sized,
        &format!("total={total}, page sizes {}/{}", first.len(), second.len()),
    ))
}

/// The live store carries the demo seed (archive is non-empty).
fn check_demo_seed_present(store: &Store) -> AppResult<ContractCheck> {
    let total = store.count_laps(&LapFilter::default())?;
    let sessions = store.list_sessions(10)?;
    Ok(verdict(
        "demo_seed_present",
        total > 0 && !sessions.is_empty(),
        &format!("{} live laps across {}+ sessions", total, sessions.len()),
    ))
}

/// Fixture lap (mirrors the store test fixture shape).
fn fixture_lap(session_id: i64, lap_number: u32, lap_time_s: f64) -> LapRow {
    let sectors = crate::domain::sectors::SectorTimes {
        s1: 30.0,
        s2: 31.0,
        s3: 32.0,
        ms: Some(vec![8.5; 24]),
        speed: None,
    };
    LapRow {
        id: 0,
        session_id,
        lap_number,
        lap_time_s: Some(lap_time_s),
        fuel_start_l: Some(50.0),
        fuel_end_l: Some(47.0),
        tyre_age_laps: lap_number,
        compound: Some("Medium".to_string()),
        wear: [1.0, 0.99, 0.98, 0.97],
        temp: [90.0, 91.0, 92.0, 93.0],
        damper: [1.0, 1.1, 1.2, 1.3],
        sector_times_json: serde_json::to_string(&sectors).unwrap_or_default(),
        valid: true,
        is_deleted: false,
    }
}
