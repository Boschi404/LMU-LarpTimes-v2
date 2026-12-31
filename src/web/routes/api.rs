// src/web/routes/api.rs
//! JSON + action routes: `/api/sessions`, `/api/laps`, `/api/selftest`,
//! `/api/seed`, the soft-delete/restore POST routes and the static assets.

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Json;

use crate::store::{LapFilter, LapOrder};
use crate::web::state::AppState;
use crate::web::{pages, render};

/// `GET /api/sessions` — newest-first list with per-session aggregates.
pub(crate) async fn sessions_json(
    State(app): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let body = app
        .with_store(|store| -> crate::error::AppResult<serde_json::Value> {
            let sessions = store.list_sessions(u32::MAX)?;
            let mut rows = Vec::with_capacity(sessions.len());
            for session in &sessions {
                let laps = crate::web::state::live_laps(store, session.id)?;
                let best = laps
                    .iter()
                    .filter(|l| l.valid)
                    .filter_map(|l| l.lap_time_s)
                    .fold(f64::INFINITY, f64::min);
                let stops = store.list_pit_stops(session.id)?.len();
                rows.push(serde_json::json!({
                    "id": session.id,
                    "uuid": session.uuid,
                    "track": session.track,
                    "car": session.car,
                    "type": session.session_type.as_str(),
                    "started_at": session.started_at,
                    "ended_at": session.ended_at,
                    "lap_count": laps.len(),
                    "best_lap_s": if best.is_finite() { Some(best) } else { None },
                    "pit_stop_count": stops,
                }));
            }
            Ok(serde_json::json!({ "sessions": rows }))
        })
        .await
        .map_err(ApiError)?;
    Ok(Json(body))
}

/// `GET /api/laps` — paged archive rows (`page`, `page_size`, `session`,
/// `deleted`, `sort`, `dir`). Mirrors the archive table's server-side paging.
pub(crate) async fn laps_json(
    State(app): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let params = query;
    let body = app
        .with_store(move |store| laps_json_body(store, &params))
        .await
        .map_err(ApiError)?;
    Ok(Json(body))
}

/// Builds the paged laps payload.
fn laps_json_body(
    store: &crate::store::Store,
    query: &HashMap<String, String>,
) -> crate::error::AppResult<serde_json::Value> {
    let page_size = pages::page_size_from(query);
    let page = pages::page_from(query);
    let show_deleted = pages::query_str(query, "deleted").as_deref() == Some("1");
    let order_by = match (
        pages::query_str(query, "sort").as_deref(),
        pages::query_str(query, "dir").as_deref(),
    ) {
        (Some("time"), Some("desc")) => LapOrder::LapTimeDesc,
        (Some("time"), _) => LapOrder::LapTimeAsc,
        (_, Some("desc")) => LapOrder::LapNumberDesc,
        _ => LapOrder::LapNumberAsc,
    };
    let session_id = match pages::query_str(query, "session") {
        Some(uuid) => Some(
            store
                .get_session_by_uuid(&uuid)?
                .map(|s| s.id)
                .unwrap_or(i64::MAX),
        ),
        None => None,
    };

    let filter = LapFilter {
        session_id,
        is_deleted: if show_deleted { Some(true) } else { None },
        order_by,
        page_size,
        offset: page.saturating_mul(page_size),
        ..LapFilter::default()
    };
    let total = store.count_laps(&filter)?;
    let rows = store.get_filtered_laps(&filter)?;
    let rows_json: Vec<serde_json::Value> = rows
        .iter()
        .map(|row| {
            serde_json::json!({
                "id": row.id,
                "session_id": row.session_id,
                "lap_number": row.lap_number,
                "lap_time_s": row.lap_time_s,
                "tyre_age_laps": row.tyre_age_laps,
                "compound": row.compound,
                "valid": row.valid,
                "is_deleted": row.is_deleted,
            })
        })
        .collect();
    Ok(serde_json::json!({
        "total": total,
        "page": page,
        "page_size": page_size,
        "rows": rows_json,
    }))
}

/// `GET /api/selftest` — contract checks as JSON.
pub(crate) async fn selftest(
    State(app): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let body = app
        .with_store(|store| -> crate::error::AppResult<serde_json::Value> {
            let checks = crate::web::selftest::run_selftest(store)?;
            let passed = checks.iter().filter(|c| c.pass).count();
            let failed = checks.len() - passed;
            Ok(serde_json::json!({
                "passed": passed,
                "failed": failed,
                "checks": checks
                    .iter()
                    .map(|c| serde_json::json!({
                        "name": c.name,
                        "pass": c.pass,
                        "detail": c.detail,
                    }))
                    .collect::<Vec<_>>(),
            }))
        })
        .await
        .map_err(ApiError)?;
    Ok(Json(body))
}

/// `GET|POST /api/seed` — seeds the synthetic demo into an empty store.
pub(crate) async fn seed_route(
    State(app): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let body = app
        .with_store(|store| -> crate::error::AppResult<serde_json::Value> {
            let seeded = crate::web::seed::ensure_seeded(store)?;
            let sessions = store.list_sessions(10)?.len();
            let laps = store.count_laps(&LapFilter::default())?;
            if seeded {
                Ok(serde_json::json!({
                    "seeded": true,
                    "sessions": sessions,
                    "laps": laps,
                }))
            } else {
                Ok(serde_json::json!({
                    "seeded": false,
                    "reason": "store not empty",
                    "sessions": sessions,
                    "laps": laps,
                }))
            }
        })
        .await
        .map_err(ApiError)?;
    Ok(Json(body))
}

/// Shared handler for the soft-delete/restore POST routes. `deleted` selects
/// the store operation; `?back=/...` turns the response into a redirect so
/// the archive forms land back on the table.
async fn set_lap_deleted(
    app: AppState,
    id: i64,
    deleted: bool,
    back: Option<String>,
) -> Result<Response, ApiError> {
    let (changed, back) = app
        .with_store(move |store| {
            let changed = if deleted {
                store.soft_delete_lap(id)?
            } else {
                store.restore_lap(id)?
            };
            Ok((changed, back))
        })
        .await
        .map_err(ApiError)?;

    // Open-redirect guard: only same-site absolute paths are honoured.
    let safe_back = back.filter(|url| url.starts_with('/') && !url.starts_with("//"));
    if let Some(url) = safe_back {
        return Ok(Redirect::to(&url).into_response());
    }
    Ok(
        Json(serde_json::json!({ "id": id, "deleted": deleted, "changed": changed }))
            .into_response(),
    )
}

/// `POST /api/laps/{id}/delete`.
pub(crate) async fn soft_delete_lap(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    set_lap_deleted(app, id, true, pages::query_str(&query, "back")).await
}

/// `POST /api/laps/{id}/restore`.
pub(crate) async fn restore_lap(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    set_lap_deleted(app, id, false, pages::query_str(&query, "back")).await
}

/// `GET /static/style.css`.
pub(crate) async fn style_css() -> Response {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        render::STYLE_CSS,
    )
        .into_response()
}

/// `GET /static/app.js`.
pub(crate) async fn app_js() -> Response {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        render::APP_JS,
    )
        .into_response()
}

/// Fallback for unknown routes: a designed 404 (no bare error text).
pub(crate) async fn not_found() -> Response {
    let page = render::layout(&render::Page {
        title: "Not Found",
        subtitle: "The route you requested does not exist.".to_string(),
        active: "/",
        parent: None,
        content: render::panel(
            render::PanelSize::Full,
            "search",
            "Lost on track",
            &[render::Chip::NoData],
            Some(("Overview", "/")),
            "<div class=\"empty\">Back to the Overview.</div>",
        ),
    });
    (StatusCode::NOT_FOUND, Html(page)).into_response()
}

/// JSON error envelope for the API routes.
pub(crate) struct ApiError(crate::error::AppError);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({
                "error": self.0.to_string(),
            })),
        )
            .into_response()
    }
}
