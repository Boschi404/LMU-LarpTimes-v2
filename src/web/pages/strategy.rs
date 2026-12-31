// src/web/pages/strategy.rs
//! Strategy (`/strategy?session=`): degradation model, plan + alternatives
//! (D-08 solve over the recorded distance), race pace, fuel stats and the
//! actual pit history. 7 primary panels.

use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::response::Html;

use crate::domain::strategist::{race_pace, solve_strategy, StrategyInput};
use crate::domain::types::{DEFAULT_CAPACITY_L, DEFAULT_MAX_STOPS};
use crate::web::render::{fmt_lap, kv, kv_grid, layout, panel, Chip, Page, PanelSize};
use crate::web::state::AppState;
use crate::web::{pages, svg};

/// GET `/strategy`.
pub(crate) async fn strategy(
    State(app): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Html<String>, crate::web::WebError> {
    let session_uuid = pages::query_str(&query, "session");
    let body = app
        .with_store(move |store| strategy_body(store, session_uuid.as_deref()))
        .await?;
    Ok(Html(body))
}

/// Builds the page body.
fn strategy_body(
    store: &crate::store::Store,
    session_uuid: Option<&str>,
) -> crate::error::AppResult<String> {
    let ctx = pages::load_session_ctx(store, session_uuid)?;
    let laps = &ctx.laps;

    let inputs = pages::fit_inputs(laps);
    let model = crate::domain::degradation::fit_degradation_model(&inputs);
    let clean_points = crate::domain::degradation::to_fit_points(&inputs);
    let fit_tier = if clean_points.len() >= crate::domain::types::TIER_MIN_FULL {
        ("FULL (cliff fit)", Chip::FitFresh)
    } else if clean_points.len() >= crate::domain::types::TIER_MIN_DEFAULT {
        ("LINEAR", Chip::FitFresh)
    } else {
        ("DEFAULTS", Chip::FitCold)
    };

    let mut picker = String::from("<form class=\"filters\" method=\"get\" action=\"/strategy\">");
    picker.push_str(&format!(
        "<div class=\"field\"><label>Session</label><select name=\"session\">{}</select></div>",
        pages::session_options(&ctx)
    ));
    picker.push_str("<button class=\"btn\" type=\"submit\">Load</button></form>");

    let mut panels = String::new();

    // 1. Degradation fit (D-01/D-02).
    let model_rows = kv_grid(&[
        kv("Base time", &fmt_lap(model.base_time)),
        kv("Fuel effect (alpha)", &format!("{:.4} s/L", model.alpha)),
        kv("Tyre effect (beta1)", &format!("{:.4} s/lap", model.beta_1)),
        kv(
            "Cliff effect (beta2)",
            &format!("{:.4} s/lap", model.beta_2),
        ),
        kv(
            "Cliff lap",
            &if model.cliff_lap >= crate::domain::types::DEFAULT_CLIFF {
                "none".to_string()
            } else {
                format!("L{}", model.cliff_lap)
            },
        ),
        kv("Clean laps used", &format!("{}", clean_points.len())),
    ]);
    panels.push_str(&panel(
        PanelSize::Md,
        "chart-line",
        "Degradation Fit",
        &[fit_tier.1],
        None,
        &model_rows,
    ));

    // 2. Model curve: predicted pace vs tyre age at half tank.
    let half_tank = DEFAULT_CAPACITY_L / 2.0;
    let curve: Vec<(f64, f64)> = (0..=20)
        .map(|age| (f64::from(age), model.predict(f64::from(age), half_tank)))
        .collect();
    let curve_body = format!(
        "{}<div class=\"note\">prediction at {} L fuel</div>",
        svg::line_chart(
            &[svg::Series {
                label: "predicted lap",
                class: "series--blue",
                points: &curve
            }],
            480,
            180,
            "lap time"
        ),
        half_tank
    );
    panels.push_str(&panel(
        PanelSize::Lg,
        "gauge",
        "Model Curve",
        &[Chip::Estimated],
        None,
        &curve_body,
    ));

    // 3. Race pace summary.
    let pace_body = if laps.is_empty() {
        String::new()
    } else {
        let pace = race_pace(&model, DEFAULT_CAPACITY_L);
        let green: Vec<f64> = laps
            .iter()
            .filter(|l| l.valid && crate::domain::summary::is_green_lap(l))
            .filter_map(|l| l.lap_time_s)
            .collect();
        let median = if green.is_empty() {
            None
        } else {
            let mut sorted = green.clone();
            sorted.sort_by(f64::total_cmp);
            Some(sorted[sorted.len() / 2])
        };
        kv_grid(&[
            kv("Race pace (half tank)", &fmt_lap(pace)),
            kv(
                "Median green",
                &median.map_or_else(|| "&mdash;".to_string(), fmt_lap),
            ),
            kv("Degradation", &format!("{:.3} s/lap", model.beta_1)),
            kv("Cliff loss", &format!("{:.3} s/lap", model.beta_2)),
        ])
    };
    panels.push_str(&panel(
        PanelSize::Md,
        "timer",
        "Race Pace",
        &[if laps.is_empty() {
            Chip::NoData
        } else {
            Chip::Stale
        }],
        None,
        &pace_body,
    ));

    // 4. Optimal plan (D-08) over the recorded distance.
    let plan_panel = if laps.len() < 2 {
        panel(
            PanelSize::Lg,
            "layers",
            "Optimal Plan",
            &[Chip::NoData],
            None,
            "",
        )
    } else {
        let input = StrategyInput::new(model, laps.len());
        let result = solve_strategy(&input);
        match result.optimal {
            Some(plan) => {
                let mut table = String::from(
                    "<div class=\"table-wrap\"><table class=\"grid\"><thead><tr>\
                     <th>Stint</th><th>Compound</th><th>Laps</th><th>From</th><th>To</th>\
                     </tr></thead><tbody>",
                );
                for stint in &plan.stints {
                    table.push_str(&format!(
                        "<tr><td class=\"num\">{}</td><td>{}</td><td class=\"num\">{}</td>\
                         <td class=\"num\">L{}</td><td class=\"num\">L{}</td></tr>",
                        stint.number,
                        crate::web::render::label_chip(
                            stint.compound.as_str(),
                            compound_class(stint.compound)
                        ),
                        stint.end_lap - stint.start_lap + 1,
                        stint.start_lap,
                        stint.end_lap
                    ));
                }
                table.push_str("</tbody></table></div>");
                table.push_str(&format!(
                    "<div class=\"badge-row\"><span class=\"chip chip--blue\">{} stops</span>\
                     <span class=\"mono\">total {}</span></div>",
                    plan.stops,
                    fmt_lap(plan.total_time_s)
                ));
                table.push_str(&svg::stint_bar_svg(
                    &plan
                        .stints
                        .iter()
                        .map(|s| (s.start_lap, s.end_lap, s.compound.as_str().to_string()))
                        .collect::<Vec<_>>(),
                    plan.total_laps,
                ));
                panel(
                    PanelSize::Lg,
                    "layers",
                    "Optimal Plan",
                    &[Chip::StrategyReady, Chip::Estimated],
                    None,
                    &table,
                )
            }
            None => panel(
                PanelSize::Lg,
                "layers",
                "Optimal Plan",
                &[Chip::StrategyInvalid],
                None,
                &crate::web::render::empty_note(
                    "No feasible plan inside the stop budget for this distance.",
                ),
            ),
        }
    };
    panels.push_str(&plan_panel);

    // 5. Alternatives (per feasible stop count).
    let alt_panel = if laps.len() < 2 {
        panel(
            PanelSize::Md,
            "git-compare",
            "Alternatives",
            &[Chip::NoData],
            None,
            "",
        )
    } else {
        let input = StrategyInput::new(model, laps.len());
        let result = solve_strategy(&input);
        if result.alternatives.is_empty() {
            panel(
                PanelSize::Md,
                "git-compare",
                "Alternatives",
                &[Chip::NoData],
                None,
                &crate::web::render::empty_note("No alternative stop counts are feasible."),
            )
        } else {
            let mut table = String::from(
                "<div class=\"table-wrap\"><table class=\"grid\"><thead><tr>\
                 <th>Stops</th><th>Total</th><th>Pit laps</th></tr></thead><tbody>",
            );
            for plan in result.alternatives.iter().take(5) {
                let pit_laps = plan
                    .pit_laps
                    .iter()
                    .map(|p| format!("L{p}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                table.push_str(&format!(
                    "<tr><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"mono\">{}</td></tr>",
                    plan.stops,
                    fmt_lap(plan.total_time_s),
                    if pit_laps.is_empty() { "&mdash;".to_string() } else { pit_laps }
                ));
            }
            table.push_str("</tbody></table></div>");
            panel(
                PanelSize::Md,
                "git-compare",
                "Alternatives",
                &[Chip::Estimated],
                None,
                &table,
            )
        }
    };
    panels.push_str(&alt_panel);

    // 6. Fuel stats.
    let consumption = pages::mean_consumption(laps);
    let fuel_laps = if consumption > f64::EPSILON {
        (DEFAULT_CAPACITY_L / consumption).floor() as u32
    } else {
        0
    };
    let fuel_body = kv_grid(&[
        kv("Tank capacity", &format!("{DEFAULT_CAPACITY_L:.0} L")),
        kv("Consumption", &format!("{consumption:.2} L/lap")),
        kv("Fuel laps (L_fuel)", &format!("{fuel_laps}")),
        kv("Stop budget", &format!("{DEFAULT_MAX_STOPS}")),
    ]);
    panels.push_str(&panel(
        PanelSize::Sm,
        "fuel",
        "Fuel",
        &[if laps.is_empty() {
            Chip::NoData
        } else {
            Chip::Stale
        }],
        None,
        &fuel_body,
    ));

    // 7. Actual pit history.
    let pits_body = if ctx.stops.is_empty() {
        crate::web::render::empty_note("No pit stops recorded for this session.")
    } else {
        let mut table = String::from(
            "<div class=\"table-wrap\"><table class=\"grid\"><thead><tr>\
             <th>Lap</th><th>Stationary</th><th>Loss</th></tr></thead><tbody>",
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
        PanelSize::Sm,
        "wrench",
        "Pit History",
        &[if ctx.stops.is_empty() {
            Chip::NoData
        } else {
            Chip::Stale
        }],
        Some(("Sessions", "/sessions")),
        &pits_body,
    ));

    let subtitle = format!(
        "{} · {} · plan over the recorded distance ({} laps)",
        crate::web::render::session_type_label(ctx.session.session_type),
        ctx.session.track,
        laps.len()
    );
    Ok(layout(&Page {
        title: "Strategy",
        subtitle,
        active: "/strategy",
        parent: None,
        content: format!("{picker}{panels}"),
    }))
}

/// Pastel chip class per compound (matches the svg stint bar palette).
fn compound_class(compound: crate::domain::types::Compound) -> &'static str {
    match compound {
        crate::domain::types::Compound::Soft => "chip--red",
        crate::domain::types::Compound::Medium => "chip--yellow",
        crate::domain::types::Compound::Hard => "chip--muted",
        crate::domain::types::Compound::Wet => "chip--blue",
        crate::domain::types::Compound::Intermediate => "chip--green",
    }
}
