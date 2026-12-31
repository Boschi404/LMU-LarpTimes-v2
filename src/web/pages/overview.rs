// src/web/pages/overview.rs
//! Overview (`/`): bento of key values + StateChips from the newest (or
//! ?session=) session. Exactly 7 primary panels (scale law).

use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::response::Html;

use crate::domain::strategist::StrategyInput;
use crate::domain::summary::{forecast_from_thermal, summarize_practice, thermal_timeline};
use crate::domain::types::{normalize_compound, DEFAULT_CAPACITY_L};
use crate::web::render::{empty_note, icon, kv, kv_grid, layout, panel, Chip, Page, PanelSize};
use crate::web::state::AppState;
use crate::web::{pages, svg};

/// GET `/`.
pub(crate) async fn overview(
    State(app): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Html<String>, crate::web::WebError> {
    let session_uuid = pages::query_str(&query, "session");
    let page = app
        .with_store(move |store| overview_body(store, session_uuid.as_deref()))
        .await?;
    Ok(Html(page))
}

/// Builds the overview page markup against an open store.
fn overview_body(
    store: &crate::store::Store,
    session_uuid: Option<&str>,
) -> crate::error::AppResult<String> {
    let ctx = pages::load_session_ctx(store, session_uuid)?;
    let laps = &ctx.laps;
    let latest = laps.last();
    let total_laps = store.count_laps(&crate::store::LapFilter::default())?;
    let total_sessions = ctx.sessions.len();

    // Shared model for the pace + pit-window panels.
    let inputs = pages::fit_inputs(laps);
    let model = crate::domain::degradation::fit_degradation_model(&inputs);
    let practice = summarize_practice(laps, Some(&model));

    let mut panels = String::new();

    // 1. Fuel.
    let fuel_body = match latest {
        Some(lap) => {
            let consumption = pages::mean_consumption(laps);
            let fuel_end = lap.fuel_end_l.unwrap_or(0.0);
            let fuel_laps = if consumption > f64::EPSILON {
                fuel_end / consumption
            } else {
                0.0
            };
            kv_grid(&[
                kv("Fuel on board", &format!("{:.1} L", fuel_end)),
                kv("Fuel laps left", &format!("{fuel_laps:.1}")),
                kv(
                    "Consumption",
                    &format!(
                        "{:.2} L/lap",
                        if consumption > f64::EPSILON {
                            consumption
                        } else {
                            0.0
                        }
                    ),
                ),
                kv("Tank capacity", &format!("{DEFAULT_CAPACITY_L:.0} L")),
            ])
        }
        None => String::new(),
    };
    panels.push_str(&panel(
        PanelSize::Md,
        "fuel",
        "Fuel",
        &[if latest.is_some() {
            Chip::Stale
        } else {
            Chip::NoData
        }],
        Some(("Strategy", "/strategy")),
        &fuel_body,
    ));

    // 2. Tyres (compound + wear + temp status of the latest lap).
    let tyres_body = match latest {
        Some(lap) => {
            let compound = normalize_compound(lap.compound.as_deref().unwrap_or("Medium"));
            let avg_wear = lap.wear.iter().sum::<f64>() / 4.0;
            let avg_temp = lap.temp.iter().sum::<f64>() / 4.0;
            let (lo, hi) = compound.temp_window();
            let temp_status = if avg_temp > f64::from(hi) + 2.0 {
                ("HOT", "chip--yellow")
            } else if avg_temp < f64::from(lo) {
                ("COLD", "chip--blue")
            } else {
                ("IN WINDOW", "chip--green")
            };
            let wear_chip = if avg_wear <= crate::domain::types::CLIFF_THRESHOLD {
                ("AT CLIFF", "chip--red")
            } else {
                ("OK", "chip--green")
            };
            let badges = format!(
                "<div class=\"badge-row\">{}{}</div>",
                crate::web::render::label_chip(temp_status.0, temp_status.1),
                crate::web::render::label_chip(wear_chip.0, wear_chip.1)
            );
            format!(
                "{}{badges}",
                kv_grid(&[
                    kv("Compound", &crate::web::render::esc(compound.as_str())),
                    kv("Tyre age", &format!("{} laps", lap.tyre_age)),
                    kv("Avg wear", &crate::web::render::fmt_pct(avg_wear)),
                    kv("Avg temp", &format!("{avg_temp:.1} °C")),
                ])
            )
        }
        None => String::new(),
    };
    panels.push_str(&panel(
        PanelSize::Md,
        "disc-3",
        "Compound / Tyres",
        &[if latest.is_some() {
            Chip::Stale
        } else {
            Chip::NoData
        }],
        Some(("Handling", "/handling")),
        &tyres_body,
    ));

    // 3. Best lap.
    let best = laps
        .iter()
        .filter(|l| l.valid)
        .filter_map(|l| l.lap_time_s.map(|t| (l.lap_number, t)))
        .min_by(|a, b| a.1.total_cmp(&b.1));
    let best_body = match best {
        Some((lap_number, time)) => format!(
            "<div class=\"value value--hero\">{}</div><div class=\"note\">lap {lap_number}</div>",
            crate::web::render::fmt_lap(time)
        ),
        None => String::new(),
    };
    panels.push_str(&panel(
        PanelSize::Sm,
        "timer",
        "Best Lap",
        &[if best.is_some() {
            Chip::Stale
        } else {
            Chip::NoData
        }],
        Some(("Compare", "/compare")),
        &best_body,
    ));

    // 4. Pace (median green + consistency).
    let pace_body = match practice.median_green_s {
        Some(median) => format!(
            "{}{}",
            kv_grid(&[
                kv("Median green", &crate::web::render::fmt_lap(median)),
                kv(
                    "Consistency (MAD)",
                    &practice
                        .consistency_s
                        .map_or("&mdash;".to_string(), |m| format!("{:.3} s", m)),
                ),
                kv(
                    "Long-run pace",
                    &practice
                        .long_run_pace_s
                        .map_or("&mdash;".to_string(), crate::web::render::fmt_lap),
                ),
                kv("Green laps", &format!("{}", practice.green_laps)),
            ]),
            String::new()
        ),
        None => String::new(),
    };
    panels.push_str(&panel(
        PanelSize::Sm,
        "trending-down",
        "Pace",
        &[if practice.green_laps > 0 {
            Chip::Stale
        } else {
            Chip::NoData
        }],
        Some(("Archive", "/archive")),
        &pace_body,
    ));

    // 5. Pit window (ESTIMATED: strategy solve on the recorded distance).
    let pit_body = if laps.len() < 3 {
        String::new()
    } else {
        let input = StrategyInput::new(model, laps.len());
        let result = crate::domain::strategist::solve_strategy(&input);
        match result.optimal {
            Some(plan) => {
                let next_pit = plan.pit_laps.first().copied();
                format!(
                    "{}{}",
                    kv_grid(&[
                        kv(
                            "Next pit lap",
                            &next_pit.map_or("&mdash;".to_string(), |p| format!("L{p}")),
                        ),
                        kv("Planned stops", &format!("{}", plan.stops)),
                        kv(
                            "Plan total",
                            &crate::web::render::fmt_lap(plan.total_time_s),
                        ),
                        kv("Pit loss", &format!("{:.0} s", input.pit_loss_s)),
                    ]),
                    svg::stint_bar_svg(
                        &plan
                            .stints
                            .iter()
                            .map(|s| (s.start_lap, s.end_lap, s.compound.as_str().to_string()))
                            .collect::<Vec<_>>(),
                        plan.total_laps,
                    )
                )
            }
            None => empty_note("No feasible plan inside the stop budget."),
        }
    };
    panels.push_str(&panel(
        PanelSize::Md,
        "wrench",
        "Pit Window",
        &[if laps.len() < 3 {
            Chip::NoData
        } else {
            Chip::Estimated
        }],
        Some(("Strategy", "/strategy")),
        &pit_body,
    ));

    // 6. Weather (ESTIMATED: thermal-timeline forecast).
    let weather_body = {
        let points = thermal_timeline(laps);
        let forecast = forecast_from_thermal(&points);
        let risk = match forecast.rain_risk {
            crate::domain::weather_radar::RainRisk::Dry => ("DRY", "chip--green"),
            crate::domain::weather_radar::RainRisk::Damp => ("DAMP", "chip--yellow"),
            crate::domain::weather_radar::RainRisk::Wet => ("WET", "chip--red"),
        };
        if !forecast.available {
            String::new()
        } else {
            let badge = format!(
                "<div class=\"badge-row\">{}</div>",
                crate::web::render::label_chip(risk.0, risk.1)
            );
            format!(
                "{}{badge}",
                kv_grid(&[
                    kv(
                        "Track temp (30 min)",
                        &format!("{:.1} °C", forecast.track_temp_c),
                    ),
                    kv("Wetness", &crate::web::render::fmt_pct(forecast.wetness)),
                    kv("Advice", &crate::web::render::esc(&forecast.advice)),
                ])
            )
        }
    };
    panels.push_str(&panel(
        PanelSize::Md,
        "cloud-sun",
        "Weather",
        &[if laps.len() >= 2 {
            Chip::Estimated
        } else {
            Chip::NoData
        }],
        Some(("Weather", "/weather")),
        &weather_body,
    ));

    // 7. Archive stats.
    let archive_link = format!(
        "<div class=\"badge-row\"><a class=\"btn btn-ghost btn--micro\" href=\"/archive\">{} Open archive</a></div>",
        icon("table")
    );
    let archive_body = format!(
        "{}{archive_link}",
        kv_grid(&[
            kv("Sessions", &format!("{total_sessions}")),
            kv("Live laps", &format!("{total_laps}")),
        ])
    );
    panels.push_str(&panel(
        PanelSize::Md,
        "database",
        "Archive",
        &[if total_laps > 0 {
            Chip::Stale
        } else {
            Chip::NoData
        }],
        Some(("Archive", "/archive")),
        &archive_body,
    ));

    let subtitle = format!(
        "{} · {} · {} laps logged",
        crate::web::render::session_type_label(ctx.session.session_type),
        ctx.session.track,
        laps.len()
    );
    Ok(layout(&Page {
        title: "Overview",
        subtitle,
        active: "/",
        parent: None,
        content: panels,
    }))
}
