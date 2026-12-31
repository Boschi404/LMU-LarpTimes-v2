// src/web/routes/mod.rs
//! Route table: pages (GET), JSON API, action POST routes and static assets.

pub(crate) mod api;

use axum::routing::{get, post};
use axum::Router;

use crate::web::pages;
use crate::web::state::AppState;

/// Builds the full application router with the given state.
pub(crate) fn application_router(state: AppState) -> Router {
    Router::new()
        // Pages.
        .route("/", get(pages::overview::overview))
        .route("/archive", get(pages::archive::archive))
        .route("/strategy", get(pages::strategy::strategy))
        .route("/handling", get(pages::handling::handling))
        .route("/weather", get(pages::weather::weather))
        .route("/sessions", get(pages::sessions::sessions))
        .route("/compare", get(pages::compare::compare))
        .route("/settings", get(pages::settings::settings))
        // JSON API.
        .route("/api/sessions", get(api::sessions_json))
        .route("/api/laps", get(api::laps_json))
        .route("/api/selftest", get(api::selftest))
        .route("/api/seed", get(api::seed_route).post(api::seed_route))
        // Actions (soft delete / restore, POST only per the store contract).
        .route("/api/laps/{id}/delete", post(api::soft_delete_lap))
        .route("/api/laps/{id}/restore", post(api::restore_lap))
        // Static assets.
        .route("/static/style.css", get(api::style_css))
        .route("/static/app.js", get(api::app_js))
        // Everything else: designed 404.
        .fallback(api::not_found)
        .with_state(state)
}
