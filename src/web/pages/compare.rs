// src/web/pages/compare.rs
//! Compare (`/compare?session=&a=&b=`): two laps of one session compared by
//! total, sector and micro-sector deltas plus the speed-trace delta.

use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::response::Html;

use crate::domain::sectors::{compare_laps, LapRecord};
use crate::web::render::{
    fmt_delta, fmt_lap_opt, kv, kv_grid, layout, panel, Chip, Page, PanelSize,
};
use crate::web::state::AppState;
use crate::web::{pages, svg};

/// GET `/compare`.
pub(crate) async fn compare(
    State(app): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Html<String>, crate::web::WebError> {
    let session_uuid = pages::query_str(&query, "session");
    let a = pages::query_str(&query, "a").and_then(|v| v.parse::<u32>().ok());
    let b = pages::query_str(&query, "b").and_then(|v| v.parse::<u32>().ok());
    let body = app
        .with_store(move |store| compare_body(store, session_uuid.as_deref(), a, b))
        .await?;
    Ok(Html(body))
}

/// Lap option label: `L12 · 1:35.234 · Medium`.
fn lap_label(lap: &LapRecord) -> String {
    format!(
        "L{} · {} · {}",
        lap.lap_number,
        fmt_lap_opt(lap.lap_time_s),
        lap.compound.as_deref().unwrap_or("?")
    )
}

/// Delta cell class: green when the left lap is faster, red when slower.
fn delta_cell(delta: f64) -> String {
    let class = if delta > 0.0 {
        "delta-pos"
    } else if delta < 0.0 {
        "delta-neg"
    } else {
        ""
    };
    format!("<span class=\"{class}\">{}</span>", fmt_delta(delta))
}

/// Builds the page body.
fn compare_body(
    store: &crate::store::Store,
    session_uuid: Option<&str>,
    a_number: Option<u32>,
    b_number: Option<u32>,
) -> crate::error::AppResult<String> {
    let ctx = pages::load_session_ctx(store, session_uuid)?;
    let laps = &ctx.laps;

    // Picker: two selects over the session's laps (compare stays inside one
    // session — sector arrays are track-specific, documented).
    let mut picker = String::from("<form class=\"filters\" method=\"get\" action=\"/compare\">");
    picker.push_str(&format!(
        "<div class=\"field\"><label>Session</label><select name=\"session\">{}</select></div>",
        pages::session_options(&ctx)
    ));
    let options = |selected: Option<u32>| -> String {
        let mut out = String::new();
        for lap in laps {
            let sel = if selected == Some(lap.lap_number) {
                " selected"
            } else {
                ""
            };
            out.push_str(&format!(
                "<option value=\"{}\"{sel}>{}</option>",
                lap.lap_number,
                crate::web::render::esc(&lap_label(lap))
            ));
        }
        out
    };
    picker.push_str(&format!(
        "<div class=\"field\"><label>Lap A (reference)</label><select name=\"a\">{}</select></div>",
        options(a_number)
    ));
    picker.push_str(&format!(
        "<div class=\"field\"><label>Lap B</label><select name=\"b\">{}</select></div>",
        options(b_number)
    ));
    picker.push_str("<button class=\"btn\" type=\"submit\">Compare</button></form>");

    let find = |number: Option<u32>| -> Option<&LapRecord> {
        match number {
            Some(n) => laps.iter().find(|l| l.lap_number == n),
            // Default: best valid (A) vs second best (B).
            None => {
                let mut valid: Vec<&LapRecord> = laps
                    .iter()
                    .filter(|l| l.valid && l.lap_time_s.is_some())
                    .collect();
                valid.sort_by(|x, y| {
                    x.lap_time_s
                        .unwrap_or(f64::INFINITY)
                        .total_cmp(&y.lap_time_s.unwrap_or(f64::INFINITY))
                });
                if valid.len() >= 2 {
                    Some(valid[1])
                } else {
                    valid.first().copied()
                }
            }
        }
    };

    let mut panels = String::new();
    match (find(a_number), find(b_number)) {
        (Some(lap_a), Some(lap_b)) if lap_a.lap_number != lap_b.lap_number => {
            let cmp = compare_laps(lap_a, lap_b);

            // 1. Head-to-head values.
            let head = kv_grid(&[
                kv(
                    "A",
                    &format!(
                        "L{} · {} · {}",
                        lap_a.lap_number,
                        fmt_lap_opt(lap_a.lap_time_s),
                        lap_a.compound.as_deref().unwrap_or("?")
                    ),
                ),
                kv(
                    "B",
                    &format!(
                        "L{} · {} · {}",
                        lap_b.lap_number,
                        fmt_lap_opt(lap_b.lap_time_s),
                        lap_b.compound.as_deref().unwrap_or("?")
                    ),
                ),
                kv("Delta (A-B)", &delta_cell(cmp.delta_s)),
            ]);
            panels.push_str(&panel(
                PanelSize::Md,
                "git-compare",
                "Head to Head",
                &[Chip::Stale],
                None,
                &head,
            ));

            // 2. Sector deltas.
            let mut sector_rows = Vec::new();
            let names = ["S1", "S2", "S3"];
            for (i, delta) in cmp.sector_deltas.iter().enumerate() {
                sector_rows.push(kv(names[i], &delta_cell(*delta)));
            }
            panels.push_str(&panel(
                PanelSize::Md,
                "timer",
                "Sector Deltas",
                &[if cmp.micro_deltas.is_empty() {
                    Chip::NoData
                } else {
                    Chip::Stale
                }],
                None,
                &kv_grid(&sector_rows),
            ));

            // 3. Micro-sector delta chart.
            let micro_body = format!(
                "{}<div class=\"note\">red = A slower, green = A faster</div>",
                svg::delta_bars_svg(&cmp.micro_deltas, 920, 180)
            );
            panels.push_str(&panel(
                PanelSize::Full,
                "chart-line",
                "Micro-Sector Deltas",
                &[if cmp.micro_deltas.is_empty() {
                    Chip::NoData
                } else {
                    Chip::Stale
                }],
                None,
                &micro_body,
            ));

            // 4. Speed trace delta (when both laps carry speed samples).
            let speed_panel = if cmp.speed_delta.is_empty() {
                panel(
                    PanelSize::Full,
                    "car",
                    "Speed Trace Delta",
                    &[Chip::NoData],
                    None,
                    "",
                )
            } else {
                let points: Vec<(f64, f64)> = cmp
                    .speed_delta
                    .iter()
                    .enumerate()
                    .map(|(i, v)| (i as f64, *v))
                    .collect();
                panel(
                    PanelSize::Full,
                    "car",
                    "Speed Trace Delta",
                    &[Chip::Stale],
                    None,
                    &svg::line_chart(
                        &[svg::Series {
                            label: "A - B km/h",
                            class: "series--green",
                            points: &points,
                        }],
                        920,
                        180,
                        "speed delta",
                    ),
                )
            };
            panels.push_str(&speed_panel);
        }
        _ => {
            panels.push_str(&panel(
                PanelSize::Full,
                "git-compare",
                "Comparison",
                &[Chip::NoData],
                None,
                "",
            ));
        }
    }

    let subtitle = format!(
        "{} · {} · pick two laps (default: two best valid)",
        crate::web::render::session_type_label(ctx.session.session_type),
        ctx.session.track
    );
    Ok(layout(&Page {
        title: "Compare",
        subtitle,
        active: "/compare",
        parent: None,
        content: format!("{picker}{panels}"),
    }))
}
