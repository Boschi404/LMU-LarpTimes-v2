// src/web/tests.rs
//! Dashboard tests: router builds, skeleton classes on `/`, `/api/sessions`
//! JSON shape, archive paging bounds, soft-delete/restore POST routes,
//! self-test all-green, seeded store serves a non-empty archive, and every
//! page renders 200.
//!
//! Harness: each test serves the real router on an ephemeral localhost port
//! (`axum::serve`) and talks to it with a minimal hand-rolled HTTP/1.1
//! client over a blocking `std::net::TcpStream` — no extra test crates and
//! no extra tokio features needed.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;

use serde_json::Value;

use crate::store::test_support::{remove_db_files, temp_db_path};
use crate::web::{router, WebConfig};

/// One served router on 127.0.0.1:<ephemeral>.
struct TestServer {
    addr: std::net::SocketAddr,
    handle: tokio::task::JoinHandle<()>,
    path: PathBuf,
}

impl TestServer {
    /// Binds + serves the router; returns once the port accepts connections.
    async fn start(tag: &str) -> TestServer {
        let path = temp_db_path(tag);
        let app = router(path.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        // The listener is already bound above, so a connect succeeds as soon
        // as the OS backlog accepts; the serve task drains it in order.
        let stream = TcpStream::connect(addr).unwrap();
        drop(stream);
        TestServer { addr, handle, path }
    }

    /// One request/response round trip (no request body; Connection: close).
    /// Uses a blocking std socket: no extra tokio features required.
    fn request(&self, method: &str, uri: &str) -> (u16, String) {
        let mut stream = TcpStream::connect(self.addr).unwrap();
        let request = format!(
            "{method} {uri} HTTP/1.1\r\nHost: dashboard.test\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).unwrap();
        stream.flush().unwrap();
        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).unwrap();
        let text = String::from_utf8_lossy(&buf).to_string();
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((text.as_str(), ""));
        let status: u16 = head
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        (status, body.to_string())
    }

    /// GET helper.
    async fn get(&self, uri: &str) -> (u16, String) {
        self.request("GET", uri)
    }

    /// POST helper.
    async fn post(&self, uri: &str) -> (u16, String) {
        self.request("POST", uri)
    }
}

/// Aborts the serve task and removes the database files.
fn shutdown(server: TestServer) {
    server.handle.abort();
    remove_db_files(&server.path);
}

/// The task contract: router builds and `/` renders 200 with skeleton
/// classes present.
#[tokio::test]
async fn router_builds_and_overview_renders_skeletons() {
    let server = TestServer::start("web_router_overview").await;
    let (status, body) = server.get("/").await;
    assert_eq!(status, 200);
    assert!(
        body.contains("class=\"skel"),
        "skeleton classes must be present"
    );
    assert!(body.contains("chip"), "StateChip markup must be present");
    assert!(
        body.contains("palette"),
        "command palette markup must be present"
    );
    assert!(body.contains("cmdbar"), "command bar layer must be present");
    assert!(body.contains("rail"), "section rail layer must be present");
    assert!(body.contains("panel"), "bento panels must be present");
    shutdown(server);
}

/// Every page route returns 200 after the first-request seed.
#[tokio::test]
async fn every_page_returns_200() {
    let server = TestServer::start("web_pages_all").await;
    for uri in [
        "/",
        "/archive",
        "/strategy",
        "/handling",
        "/weather",
        "/sessions",
        "/compare",
        "/settings",
        "/static/style.css",
        "/static/app.js",
    ] {
        let (status, _) = server.get(uri).await;
        assert_eq!(status, 200, "GET {uri} must render");
    }
    let (status, _) = server.get("/no-such-page").await;
    assert_eq!(status, 404);
    shutdown(server);
}

/// `/api/sessions` JSON shape: sessions array with the D-11 fields.
#[tokio::test]
async fn api_sessions_json_shape() {
    let server = TestServer::start("web_api_sessions").await;
    let (_, body) = server.get("/api/sessions").await;
    let parsed: Value = serde_json::from_str(&body).expect("sessions payload must be JSON");
    let sessions = parsed
        .get("sessions")
        .and_then(Value::as_array)
        .expect("payload must carry a sessions array");
    assert!(!sessions.is_empty(), "seeded store must list sessions");
    let first = &sessions[0];
    for field in [
        "id",
        "uuid",
        "track",
        "car",
        "type",
        "started_at",
        "lap_count",
    ] {
        assert!(
            first.get(field).is_some(),
            "session row missing field {field}"
        );
    }
    assert_eq!(
        first.get("track").and_then(Value::as_str),
        Some("Circuit de la Sarthe")
    );
    shutdown(server);
}

/// Archive paging never exceeds the requested page size (HTML + JSON).
#[tokio::test]
async fn archive_paging_respects_page_size() {
    let server = TestServer::start("web_archive_paging").await;

    let (_, body) = server.get("/api/laps?page_size=5&page=0").await;
    let parsed: Value = serde_json::from_str(&body).unwrap();
    let rows = parsed.get("rows").and_then(Value::as_array).unwrap();
    let total = parsed.get("total").and_then(Value::as_u64).unwrap();
    assert!(rows.len() <= 5, "page must hold at most page_size rows");
    assert!(total >= rows.len() as u64);

    // HTML endpoint: server-side paging through the same filter.
    let (_, html) = server.get("/archive?page_size=10&page=0").await;
    let row_count = html.matches("data-lap-id=").count();
    assert!(
        row_count <= 10,
        "HTML table must not exceed page size, got {row_count}"
    );
    shutdown(server);
}

/// Soft delete via POST hides a lap; restore brings it back.
#[tokio::test]
async fn soft_delete_and_restore_via_post_routes() {
    let server = TestServer::start("web_soft_delete").await;
    let (_, body) = server.get("/api/laps?page_size=1&page=0").await;
    let parsed: Value = serde_json::from_str(&body).unwrap();
    let id = parsed
        .pointer("/rows/0/id")
        .and_then(Value::as_i64)
        .expect("seeded archive must expose a lap id");

    let (status, body) = server.post(&format!("/api/laps/{id}/delete")).await;
    assert_eq!(status, 200);
    let payload: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(payload.get("changed").and_then(Value::as_bool), Some(true));

    // Hidden from the default view now.
    let (_, body) = server.get("/api/laps?page_size=100&page=0").await;
    let parsed: Value = serde_json::from_str(&body).unwrap();
    let ids: Vec<i64> = parsed
        .get("rows")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(|row| row.get("id").and_then(Value::as_i64))
        .collect();
    assert!(
        !ids.contains(&id),
        "deleted lap must leave the default view"
    );

    // Restore puts it back.
    let (status, body) = server.post(&format!("/api/laps/{id}/restore")).await;
    assert_eq!(status, 200);
    let payload: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(payload.get("changed").and_then(Value::as_bool), Some(true));

    // The `back` parameter redirects instead of returning JSON (form flow).
    let (status, _) = server
        .post(&format!("/api/laps/{id}/delete?back=%2Farchive%3Fpage%3D0"))
        .await;
    assert_eq!(status, 303, "back param must redirect (see other)");
    shutdown(server);
}

/// `/api/selftest` reports every contract check green.
#[tokio::test]
async fn selftest_reports_all_checks_passing() {
    let server = TestServer::start("web_selftest").await;
    let (status, body) = server.get("/api/selftest").await;
    assert_eq!(status, 200);
    let parsed: Value = serde_json::from_str(&body).unwrap();
    let failed = parsed.get("failed").and_then(Value::as_u64).unwrap();
    let passed = parsed.get("passed").and_then(Value::as_u64).unwrap();
    let checks = parsed.get("checks").and_then(Value::as_array).unwrap();
    assert_eq!(checks.len() as u64, passed + failed);
    assert_eq!(failed, 0, "all contract checks must pass, got: {body}");
    assert!(passed >= 10, "expected a full battery, got {passed} checks");
    shutdown(server);
}

/// A seeded store serves a non-empty archive; `/api/seed` on a filled store
/// is a no-op reporting `seeded: false`.
#[tokio::test]
async fn seeded_store_serves_non_empty_archive() {
    let server = TestServer::start("web_seed_archive").await;
    // First request triggers the first-run seed.
    let (status, html) = server.get("/archive").await;
    assert_eq!(status, 200);
    let rows = html.matches("data-lap-id=").count();
    assert!(rows > 0, "seeded store must serve a non-empty archive");

    let (_, body) = server.post("/api/seed").await;
    let parsed: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(parsed.get("seeded").and_then(Value::as_bool), Some(false));
    shutdown(server);
}

/// WebConfig keeps the frozen shape and derives Clone + Debug.
#[test]
fn web_config_shape() {
    let cfg = WebConfig {
        bind_addr: std::net::SocketAddr::from(([127, 0, 0, 1], 8080)),
        db_path: PathBuf::from("demo.db"),
    };
    let cloned = cfg.clone();
    assert_eq!(cloned.db_path, cfg.db_path);
    assert!(format!("{cfg:?}").contains("8080"));
}

/// The overview defaults to the newest session (the seeded race).
#[tokio::test]
async fn overview_defaults_to_newest_session() {
    let server = TestServer::start("web_overview_default").await;
    let (_, body) = server.get("/").await;
    assert!(body.contains("Race"), "newest seeded session is the race");
    assert!(body.contains("Circuit de la Sarthe"));
    shutdown(server);
}

/// Compare renders sector + micro deltas for two seeded laps.
#[tokio::test]
async fn compare_renders_deltas() {
    let server = TestServer::start("web_compare").await;
    let (_, body) = server.get("/api/laps?page_size=2&page=0").await;
    let parsed: Value = serde_json::from_str(&body).unwrap();
    let a = parsed
        .pointer("/rows/0/lap_number")
        .and_then(Value::as_u64)
        .unwrap();
    let b = parsed
        .pointer("/rows/1/lap_number")
        .and_then(Value::as_u64)
        .unwrap();
    let (status, html) = server.get(&format!("/compare?a={a}&b={b}")).await;
    assert_eq!(status, 200);
    assert!(html.contains("Micro-Sector Deltas"));
    assert!(html.contains("Sector Deltas"));
    shutdown(server);
}

/// The archive deleted view exposes the seeded soft-deleted laps.
#[tokio::test]
async fn archive_deleted_view_shows_seed_deleted_laps() {
    let server = TestServer::start("web_archive_deleted").await;
    let (_, live) = server.get("/api/laps?page_size=100&page=0").await;
    let parsed: Value = serde_json::from_str(&live).unwrap();
    let total = parsed.get("total").and_then(Value::as_u64).unwrap();

    let (_, deleted) = server.get("/api/laps?page_size=100&page=0&deleted=1").await;
    let parsed: Value = serde_json::from_str(&deleted).unwrap();
    let deleted_total = parsed.get("total").and_then(Value::as_u64).unwrap();
    assert!(deleted_total >= 2, "seed soft-deletes two practice laps");
    assert!(
        deleted_total < total,
        "deleted subset must be smaller than the live set"
    );
    shutdown(server);
}
