// src/web/pages/settings.rs
//! Settings (`/settings`): panel registry table (derived from
//! design/panels.json — no hard-coded panel list), hotkeys, voice and
//! theme (display-only this wave), data & demo seeding, contract self-test.

use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::response::Html;
use serde::Deserialize;

use crate::web::render::{fmt_dt, kv, kv_grid, label_chip, layout, panel, Chip, Page, PanelSize};
use crate::web::state::AppState;

/// Panel registry (single source of truth, embedded read-only).
const PANELS_JSON: &str = include_str!("../../../design/panels.json");

/// Minimal registry row (only the fields the settings table shows).
#[derive(Deserialize)]
struct RegistryPanel {
    id: String,
    name: String,
    icon: String,
    category: String,
    #[serde(default)]
    surfaces: Vec<String>,
    #[serde(default)]
    drill_down: Option<String>,
}

#[derive(Deserialize)]
struct Registry {
    panels: Vec<RegistryPanel>,
}

/// GET `/settings`.
pub(crate) async fn settings(
    State(app): State<AppState>,
    Query(_query): Query<HashMap<String, String>>,
) -> Result<Html<String>, crate::web::WebError> {
    let body = app.with_store(settings_body).await?;
    Ok(Html(body))
}

/// Builds the page body.
fn settings_body(store: &crate::store::Store) -> crate::error::AppResult<String> {
    let mut panels = String::new();

    // 1. Panel registry (from design/panels.json — the registry pattern).
    let registry: Registry = serde_json::from_str(PANELS_JSON)
        .map_err(|e| crate::error::AppError::config(format!("panels.json unreadable: {e}")))?;
    let mut registry_rows = String::from(
        "<div class=\"table-wrap\"><table class=\"grid\"><thead><tr>\
         <th>Id</th><th>Panel</th><th>Icon</th><th>Category</th><th>Surfaces</th><th>Drill-down</th>\
         </tr></thead><tbody>",
    );
    for entry in &registry.panels {
        registry_rows.push_str(&format!(
            "<tr><td class=\"mono\">{}</td><td>{}</td><td class=\"mono\">{}</td><td>{}</td>\
             <td>{}</td><td class=\"mono\">{}</td></tr>",
            crate::web::render::esc(&entry.id),
            crate::web::render::esc(&entry.name),
            crate::web::render::esc(&entry.icon),
            crate::web::render::esc(&entry.category),
            crate::web::render::esc(&entry.surfaces.join(", ")),
            entry
                .drill_down
                .as_deref()
                .map(crate::web::render::esc)
                .unwrap_or_else(|| "&mdash;".to_string()),
        ));
    }
    registry_rows.push_str("</tbody></table></div>");
    panels.push_str(&panel(
        PanelSize::Full,
        "table",
        "Panel Registry",
        &[Chip::Stale],
        None,
        &registry_rows,
    ));

    // 2. Hotkeys.
    let hotkeys: [(&str, &str); 6] = [
        ("Ctrl+K", "Open the command palette"),
        ("Esc", "Close the palette"),
        ("Arrow keys", "Navigate palette results"),
        ("Enter", "Run the selected palette entry"),
        ("Ctrl+Shift+D", "Dashboard-as-overlay (egui port hotkey)"),
        ("T", "Voice toggle (overlay, OFF by default)"),
    ];
    let mut hotkey_rows = String::new();
    for (keys, what) in hotkeys {
        hotkey_rows.push_str(&format!(
            "<div class=\"note\"><kbd>{}</kbd> {}</div>",
            crate::web::render::esc(keys),
            crate::web::render::esc(what)
        ));
    }
    panels.push_str(&panel(
        PanelSize::Md,
        "keyboard",
        "Hotkeys",
        &[Chip::Stale],
        None,
        &hotkey_rows,
    ));

    // 3. Voice (display-only this wave: OFF by default per contract).
    let voice_body = format!(
        "{}<div class=\"badge-row\">{} {}</div>",
        kv_grid(&[
            kv("Voice assistant", "OFF"),
            kv("TTS engine", "idle"),
            kv("Queue depth", "0"),
        ]),
        label_chip("OFF", "chip--muted"),
        label_chip("DEFAULT", "chip--muted")
    );
    panels.push_str(&panel(
        PanelSize::Md,
        "volume-2",
        "Voice",
        &[Chip::NoData],
        None,
        &voice_body,
    ));

    // 4. Theme (CSS variables only; buttons set the data-theme override).
    let theme_body = format!(
        "{}<div class=\"badge-row\">\
         <button class=\"btn btn-ghost btn--micro\" data-theme-set=\"auto\">Auto</button>\
         <button class=\"btn btn-ghost btn--micro\" data-theme-set=\"light\">Light</button>\
         <button class=\"btn btn-ghost btn--micro\" data-theme-set=\"dark\">Dark</button></div>",
        kv_grid(&[
            kv("Default", "prefers-color-scheme"),
            kv("Tokens", "design/tokens.json"),
        ])
    );
    panels.push_str(&panel(
        PanelSize::Md,
        "sun",
        "Theme",
        &[Chip::Stale],
        None,
        &theme_body,
    ));

    // 5. Data & demo (seed + self-test actions).
    let total = store.count_laps(&crate::store::LapFilter::default())?;
    let sessions = store.list_sessions(u32::MAX)?;
    let data_body = format!(
        "{}<div class=\"badge-row\">\
         <form method=\"post\" action=\"/api/seed\" class=\"inline-form\">\
         <button class=\"btn btn--micro\" type=\"submit\">Seed demo</button></form>\
         <a class=\"btn btn-ghost btn--micro\" href=\"/api/selftest\">Run self-test</a>\
         <a class=\"btn btn-ghost btn--micro\" href=\"/archive\">Open archive</a></div>\
         <div class=\"note\">Seeding only fills an empty store; the first-run seed already ran if the archive is non-empty.</div>",
        kv_grid(&[
            kv("Sessions", &format!("{}", sessions.len())),
            kv("Live laps", &format!("{total}")),
            kv(
                "Newest session",
                &sessions
                    .first()
                    .map(|s| fmt_dt(s.started_at))
                    .unwrap_or_else(|| "&mdash;".to_string()),
            ),
        ])
    );
    panels.push_str(&panel(
        PanelSize::Md,
        "database",
        "Data & Demo",
        &[if total > 0 { Chip::Stale } else { Chip::NoData }],
        None,
        &data_body,
    ));

    Ok(layout(&Page {
        title: "Settings",
        subtitle: format!(
            "registry-derived settings · {} panels registered · contract checks at /api/selftest",
            registry.panels.len()
        ),
        active: "/settings",
        parent: None,
        content: panels,
    }))
}
