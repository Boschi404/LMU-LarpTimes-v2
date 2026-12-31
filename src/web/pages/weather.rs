// src/web/pages/weather.rs
//! Weather (`/weather?session=`): forecast from the stored thermal timeline,
//! rain windows + pit recommendation, compound advice and the timeline
//! chart. 6 primary panels.

use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::response::Html;

use crate::domain::summary::{forecast_from_thermal, thermal_timeline};
use crate::domain::types::normalize_compound;
use crate::domain::weather_radar::{
    analyze_rain_risk, crossing_laps, get_pit_recommendation, recommended_wet_compound,
};
use crate::web::render::{kv, kv_grid, label_chip, layout, panel, Chip, Page, PanelSize};
use crate::web::state::AppState;
use crate::web::{pages, svg};

/// GET `/weather`.
pub(crate) async fn weather(
    State(app): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Html<String>, crate::web::WebError> {
    let session_uuid = pages::query_str(&query, "session");
    let body = app
        .with_store(move |store| weather_body(store, session_uuid.as_deref()))
        .await?;
    Ok(Html(body))
}

/// Builds the page body.
fn weather_body(
    store: &crate::store::Store,
    session_uuid: Option<&str>,
) -> crate::error::AppResult<String> {
    let ctx = pages::load_session_ctx(store, session_uuid)?;
    let laps = &ctx.laps;
    let points = thermal_timeline(laps);

    let mut picker = String::from("<form class=\"filters\" method=\"get\" action=\"/weather\">");
    picker.push_str(&format!(
        "<div class=\"field\"><label>Session</label><select name=\"session\">{}</select></div>",
        pages::session_options(&ctx)
    ));
    picker.push_str("<button class=\"btn\" type=\"submit\">Load</button></form>");

    let mut panels = String::new();

    let forecast = forecast_from_thermal(&points);
    let risk_chip = match forecast.rain_risk {
        crate::domain::weather_radar::RainRisk::Dry => ("DRY", "chip--green"),
        crate::domain::weather_radar::RainRisk::Damp => ("DAMP", "chip--yellow"),
        crate::domain::weather_radar::RainRisk::Wet => ("WET", "chip--red"),
    };

    // 1. Now (latest thermal point, ESTIMATED: inferred from core temps).
    let now_body = match points.last() {
        Some(point) => kv_grid(&[
            kv("Lap", &format!("L{}", point.lap_number)),
            kv("Tyre core mean", &format!("{:.1} °C", point.tyre_temp_c)),
            kv(
                "Wetness (compound)",
                &crate::web::render::fmt_pct(point.wetness),
            ),
        ]),
        None => String::new(),
    };
    panels.push_str(&panel(
        PanelSize::Sm,
        "cloud-sun",
        "Now",
        &[if points.is_empty() {
            Chip::NoData
        } else {
            Chip::Estimated
        }],
        None,
        &now_body,
    ));

    // 2. Forecast at the horizon.
    let forecast_body = if forecast.available {
        kv_grid(&[
            kv("Horizon", &format!("{:.0} min", forecast.horizon_min)),
            kv(
                "Track temp",
                &format!(
                    "{:.1} °C ({:+.2}/min)",
                    forecast.track_temp_c, forecast.track_trend_per_min
                ),
            ),
            kv("Wetness", &crate::web::render::fmt_pct(forecast.wetness)),
            kv("Advice", &crate::web::render::esc(&forecast.advice)),
        ])
    } else {
        String::new()
    };
    panels.push_str(&panel(
        PanelSize::Md,
        "trending-down",
        "Forecast (30 min)",
        &[if forecast.available {
            Chip::Estimated
        } else {
            Chip::NoData
        }],
        None,
        &forecast_body,
    ));

    // 3. Rain windows (v1 analyzer fed with the forecast wetness).
    let windows = analyze_rain_risk(forecast.wetness, None);
    let mut windows_body = String::new();
    for window in &windows {
        let intensity = match window.intensity {
            crate::domain::weather_radar::RainIntensity::Light => "LIGHT",
            crate::domain::weather_radar::RainIntensity::Moderate => "MODERATE",
            crate::domain::weather_radar::RainIntensity::Heavy => "HEAVY",
        };
        windows_body.push_str(&format!(
            "<div class=\"note\"><span class=\"chip chip--yellow\">{intensity}</span> {} \
             (p {:.0}%, start {})</div>",
            crate::web::render::esc(&window.recommendation),
            window.probability * 100.0,
            window
                .expected_start_min
                .map(|m| format!("{m} min"))
                .unwrap_or_else(|| "unknown".to_string())
        ));
    }
    panels.push_str(&panel(
        PanelSize::Md,
        "flag",
        "Rain Windows",
        &[if forecast.available {
            Chip::Estimated
        } else {
            Chip::NoData
        }],
        None,
        &windows_body,
    ));

    // 4. Pit recommendation for the current compound.
    let current_compound = laps
        .last()
        .and_then(|l| l.compound.as_deref())
        .unwrap_or("Medium");
    let recommendation = get_pit_recommendation(&windows, current_compound);
    let mut crossing = "&mdash;".to_string();
    if forecast.available && forecast.crossing_minutes.is_some() {
        let avg = crate::domain::sectors::recent_pace(laps);
        if let Some(laps_to_cross) = crossing_laps(forecast.crossing_minutes, avg) {
            crossing = format!("{laps_to_cross} laps");
        }
    }
    let pit_body = format!(
        "{}<div class=\"note\">crossing in {} · current compound: {}</div>",
        kv_grid(&[kv(
            "Recommendation",
            &crate::web::render::esc(&recommendation)
        )]),
        crossing,
        crate::web::render::esc(current_compound)
    );
    panels.push_str(&panel(
        PanelSize::Md,
        "wrench",
        "Pit for Weather?",
        &[if forecast.available {
            Chip::Estimated
        } else {
            Chip::NoData
        }],
        Some(("Strategy", "/strategy")),
        &pit_body,
    ));

    // 5. Compound advice (D-07 / wet thresholds).
    let advice_body = {
        let wetness_now = forecast.now.wetness;
        let compound = normalize_compound(current_compound);
        let (lo, hi) = compound.temp_window();
        let recommended = recommended_wet_compound(wetness_now)
            .map(|c| c.as_str().to_string())
            .unwrap_or_else(|| "stay on slicks".to_string());
        format!(
            "{}<div class=\"badge-row\">{} {}</div>",
            kv_grid(&[
                kv("Fitted", &crate::web::render::esc(compound.as_str())),
                kv("Temp window", &format!("laps {lo}–{hi}"),),
            ]),
            label_chip(risk_chip.0, risk_chip.1),
            label_chip(&recommended, "chip--blue")
        )
    };
    panels.push_str(&panel(
        PanelSize::Sm,
        "disc-3",
        "Compound",
        &[if points.is_empty() {
            Chip::NoData
        } else {
            Chip::Estimated
        }],
        None,
        &advice_body,
    ));

    // 6. Thermal timeline chart (tyre core mean + wetness band as legend).
    let temp_points: Vec<(f64, f64)> = points.iter().map(|p| (p.minute, p.tyre_temp_c)).collect();
    let wet_points: Vec<(f64, f64)> = points
        .iter()
        .map(|p| (p.minute, p.wetness * 100.0))
        .collect();
    let chart_body = svg::line_chart(
        &[
            svg::Series {
                label: "tyre core °C",
                class: "series--red",
                points: &temp_points,
            },
            svg::Series {
                label: "wetness %",
                class: "series--blue",
                points: &wet_points,
            },
        ],
        920,
        220,
        "thermal timeline",
    );
    panels.push_str(&panel(
        PanelSize::Full,
        "activity",
        "Thermal Timeline",
        &[if points.is_empty() {
            Chip::NoData
        } else {
            Chip::Stale
        }],
        None,
        &chart_body,
    ));

    let subtitle = format!(
        "{} · {} · {} laps of thermal history",
        crate::web::render::session_type_label(ctx.session.session_type),
        ctx.session.track,
        laps.len()
    );
    Ok(layout(&Page {
        title: "Weather",
        subtitle,
        active: "/weather",
        parent: None,
        content: format!("{picker}{panels}"),
    }))
}
