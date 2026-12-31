// src/web/pages/handling.rs
//! Handling (`/handling?session=&lap=`): grip circle as inline SVG, damper
//! traces per wheel across the session, balance summary and corner ranking
//! (time lost vs the optimal lap). 5 primary panels.

use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::response::Html;

use crate::domain::handling::{classify_damper, grip_circle};
use crate::domain::sectors::optimal_lap;
use crate::domain::trackmap::track_map;
use crate::web::render::{kv, kv_grid, label_chip, layout, panel, Chip, Page, PanelSize};
use crate::web::state::AppState;
use crate::web::{pages, svg};

/// GET `/handling`.
pub(crate) async fn handling(
    State(app): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Html<String>, crate::web::WebError> {
    let session_uuid = pages::query_str(&query, "session");
    let lap = pages::query_str(&query, "lap").and_then(|v| v.parse::<u32>().ok());
    let body = app
        .with_store(move |store| handling_body(store, session_uuid.as_deref(), lap))
        .await?;
    Ok(Html(body))
}

/// Picks the analysed lap: explicit ?lap=, else the best valid lap.
fn pick_lap(
    laps: &[crate::domain::sectors::LapRecord],
    lap_number: Option<u32>,
) -> Option<&crate::domain::sectors::LapRecord> {
    match lap_number {
        Some(number) => laps.iter().find(|l| l.lap_number == number),
        None => laps.iter().filter(|l| l.valid).min_by(|a, b| {
            let ta = a.lap_time_s.unwrap_or(f64::INFINITY);
            let tb = b.lap_time_s.unwrap_or(f64::INFINITY);
            ta.total_cmp(&tb)
        }),
    }
}

/// Builds the page body.
fn handling_body(
    store: &crate::store::Store,
    session_uuid: Option<&str>,
    lap_number: Option<u32>,
) -> crate::error::AppResult<String> {
    let ctx = pages::load_session_ctx(store, session_uuid)?;
    let laps = &ctx.laps;

    let mut picker = String::from("<form class=\"filters\" method=\"get\" action=\"/handling\">");
    picker.push_str(&format!(
        "<div class=\"field\"><label>Session</label><select name=\"session\">{}</select></div>",
        pages::session_options(&ctx)
    ));
    let mut lap_opts = String::from("<option value=\"\">Best valid</option>");
    for lap in laps.iter().rev().take(40) {
        let selected = if lap_number == Some(lap.lap_number) {
            " selected"
        } else {
            ""
        };
        lap_opts.push_str(&format!(
            "<option value=\"{}\"{selected}>L{} · {}</option>",
            lap.lap_number,
            lap.lap_number,
            crate::web::render::fmt_lap_opt(lap.lap_time_s)
        ));
    }
    picker.push_str(&format!(
        "<div class=\"field\"><label>Lap</label><select name=\"lap\">{lap_opts}</select></div>"
    ));
    picker.push_str("<button class=\"btn\" type=\"submit\">Load</button></form>");

    let mut panels = String::new();

    match pick_lap(laps, lap_number) {
        None => {
            panels.push_str(&panel(
                PanelSize::Full,
                "gauge",
                "Grip Circle",
                &[Chip::NoData],
                None,
                "",
            ));
            panels.push_str(&panel(
                PanelSize::Full,
                "car",
                "Damper Traces",
                &[Chip::NoData],
                None,
                "",
            ));
        }
        Some(selected) => {
            let circle = grip_circle(selected.wear, selected.temp, selected.damper);

            // 1. Grip circle (per-corner grip from wear/temp).
            let summary_label = match circle.summary {
                crate::domain::handling::BalanceSummary::Balanced => ("BALANCED", "chip--green"),
                crate::domain::handling::BalanceSummary::Understeer => ("UNDERSTEER", "chip--blue"),
                crate::domain::handling::BalanceSummary::Oversteer => ("OVERSTEER", "chip--red"),
            };
            let grip_body = format!(
                "{}<div class=\"badge-row\">{}</div>",
                svg::grip_circle_svg(&circle),
                label_chip(summary_label.0, summary_label.1)
            );
            panels.push_str(&panel(
                PanelSize::Sm,
                "gauge",
                "Grip Circle",
                &[Chip::Stale],
                None,
                &grip_body,
            ));

            // 2. Balance summary.
            let balance_body = kv_grid(&[
                kv("Front avg", &format!("{:.2}", circle.front_avg)),
                kv("Rear avg", &format!("{:.2}", circle.rear_avg)),
                kv("Left avg", &format!("{:.2}", circle.left_avg)),
                kv("Right avg", &format!("{:.2}", circle.right_avg)),
                kv("Balance (F-R)", &format!("{:+.3}", circle.balance)),
                kv(
                    "Weakest corner",
                    crate::domain::types::WHEEL_LABELS
                        .get(circle.worst_corner)
                        .copied()
                        .unwrap_or("?"),
                ),
            ]);
            panels.push_str(&panel(
                PanelSize::Sm,
                "activity",
                "Balance",
                &[Chip::Estimated],
                None,
                &balance_body,
            ));

            // 3. Damper verdicts of the selected lap.
            let mut damper_rows = Vec::new();
            for verdict in &circle.dampers {
                let class = match verdict.state {
                    crate::domain::handling::DamperState::Bottoming => "chip--red",
                    crate::domain::handling::DamperState::High => "chip--yellow",
                    crate::domain::handling::DamperState::Working => "chip--green",
                    crate::domain::handling::DamperState::Idle => "chip--muted",
                };
                damper_rows.push(kv(
                    &verdict.label,
                    &format!(
                        "{:.1} mm <span class=\"chip {class}\">{}</span>",
                        verdict.deflection_mm,
                        verdict.state.as_str()
                    ),
                ));
            }
            panels.push_str(&panel(
                PanelSize::Sm,
                "car",
                "Dampers (lap)",
                &[Chip::Stale],
                None,
                &kv_grid(&damper_rows),
            ));

            // 4. Damper traces across the whole session (4 mini sparklines).
            let mut traces_body = String::new();
            for wheel in 0..crate::domain::types::WHEEL_COUNT {
                let points: Vec<(f64, f64)> = laps
                    .iter()
                    .map(|l| (f64::from(l.lap_number), l.damper[wheel]))
                    .collect();
                let verdict = classify_damper(wheel, selected.damper[wheel]);
                traces_body.push_str(&format!(
                    "<div class=\"note\">{} — now {:.1} mm ({})</div>",
                    crate::domain::types::WHEEL_LABELS[wheel],
                    selected.damper[wheel],
                    verdict.state.as_str()
                ));
                traces_body.push_str(&svg::line_chart(
                    &[svg::Series {
                        label: "deflection mm",
                        class: "series--muted",
                        points: &points,
                    }],
                    480,
                    110,
                    "damper",
                ));
            }
            panels.push_str(&panel(
                PanelSize::Lg,
                "car",
                "Damper Traces",
                &[if laps.is_empty() {
                    Chip::NoData
                } else {
                    Chip::Stale
                }],
                None,
                &traces_body,
            ));

            // 5. Corner ranking (time lost vs optimal lap).
            let map = track_map(&ctx.session.track);
            let optimal = optimal_lap(laps);
            let ranking = crate::domain::handling::rank_corners(
                selected,
                optimal.as_ref(),
                &map,
                Some(&circle),
            );
            let ranking_body = if ranking.is_empty() {
                crate::web::render::empty_note(
                    "This lap has no micro-sector array; corner ranking needs it.",
                )
            } else {
                let mut table = String::from(
                    "<div class=\"table-wrap\"><table class=\"grid\"><thead><tr>\
                     <th>Corner</th><th>Lost</th><th>Time</th><th>Ref</th><th>Dominant</th><th>Hint</th>\
                     </tr></thead><tbody>",
                );
                for corner in ranking.iter().take(10) {
                    let dominant_chip = match corner.damper_state {
                        crate::domain::handling::DamperState::Bottoming => "chip--red",
                        crate::domain::handling::DamperState::High => "chip--yellow",
                        crate::domain::handling::DamperState::Working => "chip--green",
                        crate::domain::handling::DamperState::Idle => "chip--muted",
                    };
                    table.push_str(&format!(
                        "<tr><td>{}</td><td class=\"num\">+{:.2} s</td><td class=\"num\">{:.2} s</td>\
                         <td class=\"num\">{:.2} s</td>\
                         <td>{} <span class=\"chip {dominant_chip}\">{:.2}</span></td>\
                         <td>{}</td></tr>",
                        crate::web::render::esc(&corner.name),
                        corner.loss_s,
                        corner.time_s,
                        corner.reference_s,
                        crate::domain::types::WHEEL_LABELS
                            .get(corner.dominant_wheel)
                            .copied()
                            .unwrap_or("?"),
                        corner.dominant_grip,
                        crate::web::render::esc(&corner.hint)
                    ));
                }
                table.push_str("</tbody></table></div>");
                table
            };
            panels.push_str(&panel(
                PanelSize::Full,
                "corner-down-right",
                "Corner Time Loss",
                &[if ranking.is_empty() {
                    Chip::NoData
                } else {
                    Chip::Stale
                }],
                None,
                &ranking_body,
            ));
        }
    }

    let subtitle = format!(
        "{} · {} · analysed lap: {}",
        crate::web::render::session_type_label(ctx.session.session_type),
        ctx.session.track,
        pick_lap(laps, lap_number)
            .map(|l| format!("L{}", l.lap_number))
            .unwrap_or_else(|| "none".to_string())
    );
    Ok(layout(&Page {
        title: "Handling",
        subtitle,
        active: "/handling",
        parent: None,
        content: format!("{picker}{panels}"),
    }))
}
