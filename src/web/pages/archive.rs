// src/web/pages/archive.rs
//! Archive (`/archive`): 50k-lap-capable lap table with server-side paging,
//! whitelisted sorting, session/compound/validity/deleted filters and
//! soft-delete / restore actions posting to the `/api/laps/{id}/...` routes.

use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::response::Html;

use crate::store::{LapFilter, LapOrder};
use crate::web::pages;
use crate::web::render::{
    esc, fmt_dt, fmt_lap, fmt_lap_opt, fmt_pct, icon, label_chip, layout, panel, Chip, Page,
    PanelSize,
};
use crate::web::state::AppState;

/// Canonical compound filter options (v1 order).
const COMPOUND_OPTIONS: [&str; 5] = ["Soft", "Medium", "Hard", "Wet", "Intermediate"];

/// GET `/archive`.
pub(crate) async fn archive(
    State(app): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Html<String>, crate::web::WebError> {
    let params = query;
    let body = app
        .with_store(move |store| archive_body(store, &params))
        .await?;
    Ok(Html(body))
}

/// Parsed + whitelisted view state for one archive request.
struct ArchiveView {
    filter: LapFilter,
    session_uuid: Option<String>,
    valid_param: Option<&'static str>,
    show_deleted: bool,
    sort: &'static str,
    dir: &'static str,
    page: u32,
    page_size: u32,
}

impl ArchiveView {
    /// URL preserving every current view parameter (pager / action "back").
    fn url(&self, page: u32) -> String {
        let mut url = String::from("/archive?");
        if let Some(session) = &self.session_uuid {
            url.push_str(&format!("session={session}&"));
        }
        if let Some(compound) = &self.filter.compound {
            url.push_str(&format!("compound={compound}&"));
        }
        if let Some(valid) = self.valid_param {
            url.push_str(&format!("valid={valid}&"));
        }
        if self.show_deleted {
            url.push_str("deleted=1&");
        }
        url.push_str(&format!(
            "sort={}&dir={}&page={page}&page_size={}",
            self.sort, self.dir, self.page_size
        ));
        url
    }
}

/// Parses and whitelists the query; the session uuid is resolved against the
/// store inside [`archive_body`] (an unknown uuid filters to an empty view
/// rather than erroring).
fn parse_query(query: &HashMap<String, String>) -> ArchiveView {
    let session_uuid = pages::query_str(query, "session");
    let compound =
        pages::query_str(query, "compound").filter(|c| COMPOUND_OPTIONS.contains(&c.as_str()));
    let (valid_param, valid) = match pages::query_str(query, "valid").as_deref() {
        Some("1") => (Some("1"), Some(true)),
        Some("0") => (Some("0"), Some(false)),
        _ => (None, None),
    };
    let show_deleted = pages::query_str(query, "deleted").as_deref() == Some("1");
    let (sort, dir, order_by) = match (
        pages::query_str(query, "sort").as_deref(),
        pages::query_str(query, "dir").as_deref(),
    ) {
        (Some("time"), Some("desc")) => ("time", "desc", LapOrder::LapTimeDesc),
        (Some("time"), _) => ("time", "asc", LapOrder::LapTimeAsc),
        (_, Some("desc")) => ("lap", "desc", LapOrder::LapNumberDesc),
        _ => ("lap", "asc", LapOrder::LapNumberAsc),
    };
    let page_size = pages::page_size_from(query);
    let page = pages::page_from(query);

    let filter = LapFilter {
        compound,
        valid,
        is_deleted: if show_deleted { Some(true) } else { None },
        order_by,
        page_size,
        offset: page.saturating_mul(page_size),
        ..LapFilter::default()
    };
    ArchiveView {
        filter,
        session_uuid,
        valid_param,
        show_deleted,
        sort,
        dir,
        page,
        page_size,
    }
}

/// Builds the page body against an open store.
fn archive_body(
    store: &crate::store::Store,
    query: &HashMap<String, String>,
) -> crate::error::AppResult<String> {
    let mut view = parse_query(query);

    // Resolve the session uuid to a row id (empty uuid = all sessions).
    if let Some(uuid) = &view.session_uuid {
        view.filter.session_id = Some(match store.get_session_by_uuid(uuid)? {
            Some(session) => session.id,
            None => i64::MAX, // matches nothing: honest empty view, no error
        });
    }

    let total = store.count_laps(&view.filter)?;
    let rows = store.get_filtered_laps(&view.filter)?;
    let sessions = store.list_sessions(u32::MAX)?;
    let track_of = |session_id: i64| -> String {
        sessions
            .iter()
            .find(|s| s.id == session_id)
            .map(|s| {
                format!(
                    "{} · {}",
                    s.track,
                    crate::web::render::session_type_label(s.session_type)
                )
            })
            .unwrap_or_else(|| format!("#{session_id}"))
    };

    // ------------------------------------------------------------------ filters
    let mut session_opts = String::from("<option value=\"\">All sessions</option>");
    for session in &sessions {
        let selected = if view.session_uuid.as_deref() == Some(session.uuid.as_str()) {
            " selected"
        } else {
            ""
        };
        session_opts.push_str(&format!(
            "<option value=\"{}\"{selected}>{}</option>",
            esc(&session.uuid),
            esc(&format!(
                "{} · {} · {}",
                crate::web::render::session_type_label(session.session_type),
                session.track,
                fmt_dt(session.started_at)
            ))
        ));
    }
    let mut compound_opts = String::from("<option value=\"\">All compounds</option>");
    for compound in COMPOUND_OPTIONS {
        let selected = if view.filter.compound.as_deref() == Some(compound) {
            " selected"
        } else {
            ""
        };
        compound_opts.push_str(&format!(
            "<option value=\"{compound}\"{selected}>{compound}</option>"
        ));
    }

    let mut filter_form =
        String::from("<form class=\"filters\" method=\"get\" action=\"/archive\">");
    filter_form.push_str(&format!(
        "<div class=\"field\"><label>Session</label><select name=\"session\">{session_opts}</select></div>"
    ));
    filter_form.push_str(&format!(
        "<div class=\"field\"><label>Compound</label><select name=\"compound\">{compound_opts}</select></div>"
    ));
    filter_form.push_str(&format!(
        "<div class=\"field\"><label>Validity</label><select name=\"valid\">\
         <option value=\"\"{}>All</option><option value=\"1\"{}>Valid only</option>\
         <option value=\"0\"{}>Invalid only</option></select></div>",
        if view.valid_param.is_none() {
            " selected"
        } else {
            ""
        },
        if view.valid_param == Some("1") {
            " selected"
        } else {
            ""
        },
        if view.valid_param == Some("0") {
            " selected"
        } else {
            ""
        },
    ));
    filter_form.push_str(&format!(
        "<div class=\"field\"><label>View</label><select name=\"deleted\">\
         <option value=\"\"{}>Live laps</option><option value=\"1\"{}>Soft-deleted (restore)</option></select></div>",
        if !view.show_deleted { " selected" } else { "" },
        if view.show_deleted { " selected" } else { "" },
    ));
    filter_form.push_str(&format!(
        "<div class=\"field\"><label>Page size</label><select name=\"page_size\">{}</select></div>",
        [10usize, 25, 50]
            .iter()
            .map(|size| format!(
                "<option value=\"{size}\"{}>{size}</option>",
                if *size == view.page_size as usize {
                    " selected"
                } else {
                    ""
                }
            ))
            .collect::<String>()
    ));
    filter_form.push_str(&format!(
        "<input type=\"hidden\" name=\"sort\" value=\"{}\"><input type=\"hidden\" name=\"dir\" value=\"{}\">",
        view.sort, view.dir
    ));
    filter_form.push_str("<button class=\"btn\" type=\"submit\">Apply</button></form>");

    if rows.is_empty() {
        return Ok(layout(&Page {
            title: "Archive",
            subtitle: format!("{total} laps match"),
            active: "/archive",
            parent: Some(("Settings", "/settings")),
            content: panel(
                PanelSize::Full,
                "table",
                "Lap Archive",
                &[if total > 0 { Chip::Stale } else { Chip::NoData }],
                None,
                &format!(
                    "{filter_form}{}",
                    crate::web::render::empty_note(
                        "No laps match these filters. Seed the demo from Settings if the store is empty."
                    )
                ),
            ),
        }));
    }

    // ------------------------------------------------------------------- table
    let back_url = view.url(view.page);
    let mut table = String::from(
        "<div class=\"table-wrap\"><table class=\"grid\"><thead><tr>\
         <th>#</th><th>Session</th><th data-sort-key=\"lap\">Lap</th>\
         <th data-sort-key=\"time\">Time</th><th>S1</th><th>S2</th><th>S3</th>\
         <th>Fuel</th><th>Age</th><th>Compound</th><th>Wear</th><th>Temp</th>\
         <th>State</th><th>Actions</th></tr></thead><tbody>",
    );
    for row in &rows {
        let sectors: crate::domain::sectors::SectorTimes =
            serde_json::from_str(&row.sector_times_json).unwrap_or_default();
        let avg_wear = row.wear.iter().sum::<f64>() / 4.0;
        let avg_temp = row.temp.iter().sum::<f64>() / 4.0;
        let state_chip = if row.is_deleted {
            label_chip("DELETED", "chip--muted")
        } else if row.valid {
            label_chip("VALID", "chip--green")
        } else {
            label_chip("INVALID", "chip--red")
        };
        let (action_route, action_label, action_class, icon_name) = if row.is_deleted {
            (
                format!("/api/laps/{}/restore", row.id),
                "Restore",
                "btn",
                "rotate-ccw",
            )
        } else {
            (
                format!("/api/laps/{}/delete", row.id),
                "Delete",
                "btn btn-danger",
                "trash-2",
            )
        };
        let fuel = match (row.fuel_start_l, row.fuel_end_l) {
            (Some(a), Some(b)) => format!("{:.1}", a - b),
            _ => "&mdash;".to_string(),
        };
        let avg_temp_str = format!("{avg_temp:.0}");
        table.push_str(&format!(
            "<tr data-lap-id=\"{id}\">\
             <td class=\"num\">{}</td>\
             <td>{}</td>\
             <td class=\"num\">{}</td>\
             <td class=\"num\">{}</td>\
             <td class=\"num\">{}</td>\
             <td class=\"num\">{}</td>\
             <td class=\"num\">{}</td>\
             <td class=\"num\">{fuel}</td>\
             <td class=\"num\">{}</td>\
             <td>{}</td>\
             <td class=\"num\">{}</td>\
             <td class=\"num\">{}</td>\
             <td>{state_chip}</td>\
             <td><form method=\"post\" action=\"{action_route}?back={back}\">\
             <button class=\"{action_class} btn--micro\" type=\"submit\">{icon_name} {action_label}</button></form></td>\
             </tr>",
            row.lap_number,
            esc(&track_of(row.session_id)),
            row.lap_number,
            fmt_lap_opt(row.lap_time_s),
            fmt_lap(sectors.s1),
            fmt_lap(sectors.s2),
            fmt_lap(sectors.s3),
            row.tyre_age_laps,
            esc(row.compound.as_deref().unwrap_or("-")),
            fmt_pct(avg_wear),
            avg_temp_str,
            id = row.id,
            back = esc(&back_url),
            icon_name = icon(icon_name),
        ));
    }
    table.push_str("</tbody></table></div>");

    // ------------------------------------------------------------------ pager
    let pages_count = if total == 0 {
        1
    } else {
        (total as u32).div_ceil(view.page_size)
    };
    let mut pager = String::from("<div class=\"pager\">");
    pager.push_str(&format!(
        "<span class=\"pager-info\">page {} of {} · {} laps</span>",
        view.page + 1,
        pages_count,
        total
    ));
    if view.page > 0 {
        pager.push_str(&format!(
            "<a class=\"btn btn-ghost btn--micro\" href=\"{}\">&larr; Prev</a>",
            view.url(view.page - 1)
        ));
    }
    if view.page + 1 < pages_count {
        pager.push_str(&format!(
            "<a class=\"btn btn-ghost btn--micro\" href=\"{}\">Next &rarr;</a>",
            view.url(view.page + 1)
        ));
    }
    pager.push_str("</div>");

    let body = format!("{filter_form}{table}{pager}");
    Ok(layout(&Page {
        title: "Archive",
        subtitle: format!(
            "{total} laps match · page {}/{} · server-side paging over the whole store",
            view.page + 1,
            pages_count
        ),
        active: "/archive",
        parent: Some(("Settings", "/settings")),
        content: panel(
            PanelSize::Full,
            "table",
            "Lap Archive",
            &[if total > 0 { Chip::Stale } else { Chip::NoData }],
            None,
            &body,
        ),
    }))
}
