// src/web/mod.rs
//! Web dashboard (axum): server-rendered HTML from the same token table
//! (`design/tokens.json`), skeleton loading, StateChip, command palette and
//! the 50k-lap-capable archive. Wave 3, task H.
//!
//! Layers (docs/UI-ARCH.md): command bar → section rail → content stage.
//! Every page is server-rendered HTML; vanilla JS only enhances the palette,
//! the archive sort headers and the theme override. Charts are inline SVG
//! built from real store queries. The store is read per request through a
//! blocking-pool seam ([`state::AppState`]); the first access seeds the
//! synthetic demo when the database is empty (see [`seed`]).
//!
//! Public contract (called by `main.rs`):
//! - [`WebConfig`] — bind address + database path (Clone + Debug),
//! - [`run_server`] — serves the router until a shutdown signal,
//! - [`router`] — the [`axum::Router`] (usable in tests).

pub mod pages;
pub mod render;
pub mod routes;
pub mod seed;
pub mod selftest;
pub mod state;
pub mod svg;

#[cfg(test)]
mod tests;

use std::net::SocketAddr;
use std::path::PathBuf;

use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};

use crate::error::AppError;

/// Configuration handed over by `main.rs` (frozen shape; Clone + Debug).
#[derive(Clone, Debug)]
pub struct WebConfig {
    /// Address to bind (e.g. `127.0.0.1:8080`).
    pub bind_addr: SocketAddr,
    /// SQLite database file backing every page.
    pub db_path: PathBuf,
}

/// Serves the dashboard until Ctrl+C / SIGTERM. Returns when the server has
/// shut down; bind/serve failures surface as [`AppError`].
pub async fn run_server(cfg: WebConfig) -> Result<(), AppError> {
    let app = router(cfg.db_path);
    let listener = tokio::net::TcpListener::bind(cfg.bind_addr)
        .await
        .map_err(AppError::from)?;
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(AppError::from)?;
    Ok(())
}

/// Builds the dashboard router for a database path. Opening the database and
/// the first-run demo seed happen lazily on the first request (see
/// [`state::AppState::with_store`]), so this function cannot fail.
pub fn router(db_path: PathBuf) -> axum::Router {
    routes::application_router(state::AppState::new(db_path))
}

/// Resolves once Ctrl+C or (on unix) SIGTERM fires.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut stream) => {
                stream.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}

/// Handler-level error: renders a designed 500 page (HTML surfaces).
pub(crate) struct WebError(pub(crate) AppError);

impl From<AppError> for WebError {
    fn from(value: AppError) -> Self {
        WebError(value)
    }
}

impl IntoResponse for WebError {
    fn into_response(self) -> Response {
        let content = render::panel(
            render::PanelSize::Full,
            "triangle-alert",
            "Something went wrong",
            &[render::Chip::Invalid],
            Some(("Overview", "/")),
            &format!(
                "<div class=\"empty\">{}</div>",
                render::esc(&self.0.to_string())
            ),
        );
        let page = render::layout(&render::Page {
            title: "Error",
            subtitle: "A store or domain call failed while rendering this page.".to_string(),
            active: "/",
            parent: None,
            content,
        });
        (StatusCode::INTERNAL_SERVER_ERROR, Html(page)).into_response()
    }
}
