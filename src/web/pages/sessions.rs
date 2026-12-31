// src/web/pages/sessions.rs
//! Sessions (`/sessions?session=`): timeline of every stored session plus
//! the race-director detail for the selected one (events, stints, pit
//! stops, weather timeline). 5 detail panels max.

use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::response::Html;

use crate::domain::race_director::build_race_timeline;
use crate::web::pages;
use crate::web::render::{
    empty_note, fmt_dt, fmt_lap_opt, kv, kv_grid, layout, panel, Chip, Page, PanelSize,
};
use crate::web::state::AppState;

/// GET `/sessions`.
pub(crate) async fn sessions(
    State(app): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Html<String>, crate::web::WebError> {
    let session_uuid = pages::query_str(&query, "session");
    let body = app
        .with_store(move |store| sessions_body(store, session_uuid.as_deref()))
        .await?;
    Ok(Html(body))
}

/// Builds the page body.
fn sessions_body(
    store: &crate::store::Store,
    session_uuid: Option<&str>,
) -> crate::error::AppResult<String> {
    let ctx = pages::load_session_ctx(store, session_uuid)?;

    // ------------------------------------------------------ session timeline
    let mut rows = String::from(
        "<div class=\"table-wrap\"><table class=\"grid\"><thead><tr>\
         <th>When (UTC)</th><th>Type</th><th>Track</th><th>Car</th><th>Laps</th>\
         <th>Best</th><th>Stops</th><th></th></tr></thead><tbody>",
    );
    for session in &ctx.sessions {
        let is_selected = session.id == ctx.session.id;
        let session_laps = crate::web::state::live_laps(store, session.id)?;
        let best = session_laps
            .iter()
            .filter(|l| l.valid)
            .filter_map(|l| l.lap_time_s)
            .fold(f64::INFINITY, f64::min);
        let stops = store.list_pit_stops(session.id)?.len();
        rows.push_str(&format!(
            "<tr{selected}><td class=\"mono\">{}</td><td>{}</td><td>{}</td><td>{}</td>\
             <td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{stops}</td>\
             <td><a class=\"btn btn-ghost btn--micro\" href=\"/sessions?session={}\">{}</a></td></tr>",
            fmt_dt(session.started_at),
            pages::session_chip(session.session_type),
            crate::web::render::esc(&session.track),
            crate::web::render::esc(&session.car),
            session_laps.len(),
            if best.is_finite() { fmt_lap_opt(Some(best)) } else { "&mdash;".to_string() },
            crate::web::render::esc(&session.uuid),
            if is_selected { "Open" } else { "View" },
            selected = if is_selected { " class=\"is-selected\"" } else { "" },
        ));
    }
    rows.push_str("</tbody></table></div>");

    let mut panels = String::new();
    panels.push_str(&panel(
        PanelSize::Full,
        "history",
        "Session Timeline",
        &[if ctx.sessions.is_empty() {
            Chip::NoData
        } else {
            Chip::Stale
        }],
        Some(("Archive", "/archive")),
        &rows,
    ));

    // ------------------------------------------- race director (selected)
    let race_summary = build_race_timeline(&ctx.laps, &ctx.session.uuid);
    match race_summary {
        None => {
            panels.push_str(&panel(
                PanelSize::Lg,
                "flag",
                "Race Director",
                &[Chip::NoData],
                None,
                "",
            ));
            panels.push_str(&panel(
                PanelSize::Md,
                "layers",
                "Stints",
                &[Chip::NoData],
                None,
                "",
            ));
        }
        Some(summary) => {
            // 1. Events feed.
            let mut events = String::new();
            for event in summary.events.iter().take(20) {
                let (chip_label, class) = match event.severity {
                    crate::domain::race_director::EventSeverity::Info => ("INFO", "chip--muted"),
                    crate::domain::race_director::EventSeverity::Warning => {
                        ("WARN", "chip--yellow")
                    }
                    crate::domain::race_director::EventSeverity::Critical => ("CRIT", "chip--red"),
                };
                events.push_str(&format!(
                    "<div class=\"note\"><span class=\"chip {class}\">{chip_label}</span> \
                     L{} — {} {}</div>",
                    event.lap_number,
                    crate::web::render::esc(&event.description),
                    event
                        .lap_time
                        .map(|t| format!("({})", fmt_lap_opt(Some(t))))
                        .unwrap_or_default()
                ));
            }
            panels.push_str(&panel(
                PanelSize::Lg,
                "flag",
                "Race Director Events",
                &[if summary.events.is_empty() {
                    Chip::NoData
                } else {
                    Chip::Stale
                }],
                None,
                &if events.is_empty() {
                    empty_note("No timeline events for this session.")
                } else {
                    events
                },
            ));

            // 2. Stint table.
            let mut stints = String::from(
                "<div class=\"table-wrap\"><table class=\"grid\"><thead><tr>\
                 <th>#</th><th>Compound</th><th>Laps</th><th>Range</th><th>Best</th><th>Mean</th>\
                 </tr></thead><tbody>",
            );
            for stint in &summary.stints {
                stints.push_str(&format!(
                    "<tr><td class=\"num\">{}</td><td>{}</td><td class=\"num\">{}</td>\
                     <td class=\"num\">L{}–L{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td></tr>",
                    stint.stint_number,
                    crate::web::render::esc(&stint.compound),
                    stint.laps_in_stint,
                    stint.start_lap,
                    stint.end_lap,
                    stint.best_lap_time.map_or_else(|| "&mdash;".to_string(), |t| fmt_lap_opt(Some(t))),
                    stint.avg_lap_time.map_or_else(|| "&mdash;".to_string(), |t| fmt_lap_opt(Some(t))),
                ));
            }
            stints.push_str("</tbody></table></div>");
            panels.push_str(&panel(
                PanelSize::Lg,
                "layers",
                "Stints",
                &[if summary.stints.is_empty() {
                    Chip::NoData
                } else {
                    Chip::Stale
                }],
                Some(("Strategy", "/strategy")),
                &stints,
            ));

            // 3. Weather timeline (deduplicated).
            let mut weather = String::new();
            for entry in &summary.weather_timeline {
                weather.push_str(&format!(
                    "<div class=\"note\">L{} · {} · track {:.1} °C · rain {:.2}</div>",
                    entry.lap_number,
                    crate::web::render::esc(&entry.weather),
                    entry.track_temp.unwrap_or(0.0),
                    entry.rain_intensity
                ));
            }
            panels.push_str(&panel(
                PanelSize::Md,
                "cloud-sun",
                "Weather Log",
                &[if summary.weather_timeline.is_empty() {
                    Chip::NoData
                } else {
                    Chip::Stale
                }],
                Some(("Weather", "/weather")),
                &if weather.is_empty() {
                    empty_note("No weather changes recorded.")
                } else {
                    weather
                },
            ));
        }
    }

    // 4. Pit stops (with stationary + loss).
    let pits_body = if ctx.stops.is_empty() {
        empty_note("No pit stops recorded for this session.")
    } else {
        let mut table = String::from(
            "<div class=\"table-wrap\"><table class=\"grid\"><thead><tr>\
             <th>Lap</th><th>Stationary</th><th>Total loss</th></tr></thead><tbody>",
        );
        for stop in &ctx.stops {
            table.push_str(&format!(
                "<tr><td class=\"num\">L{}</td><td class=\"num\">{:.1} s</td><td class=\"num\">{:.1} s</td></tr>",
                stop.lap, stop.duration_s, stop.loss_s
            ));
        }
        table.push_str("</tbody></table></div>");
        table
    };
    panels.push_str(&panel(
        PanelSize::Md,
        "wrench",
        "Pit Stops",
        &[if ctx.stops.is_empty() {
            Chip::NoData
        } else {
            Chip::Stale
        }],
        None,
        &pits_body,
    ));

    // 5. Session facts.
    let facts = kv_grid(&[
        kv("UUID", &crate::web::render::esc(&ctx.session.uuid)),
        kv("Started", &fmt_dt(ctx.session.started_at)),
        kv(
            "Ended",
            &crate::web::render::fmt_dt_opt(ctx.session.ended_at),
        ),
        kv("Car", &crate::web::render::esc(&ctx.session.car)),
    ]);
    panels.push_str(&panel(
        PanelSize::Sm,
        "database",
        "Session Facts",
        &[Chip::Stale],
        None,
        &facts,
    ));

    let subtitle = format!(
        "{} sessions stored · selected: {} · {}",
        ctx.sessions.len(),
        ctx.session.track,
        crate::web::render::session_type_label(ctx.session.session_type)
    );
    Ok(layout(&Page {
        title: "Sessions",
        subtitle,
        active: "/sessions",
        parent: None,
        content: panels,
    }))
}
