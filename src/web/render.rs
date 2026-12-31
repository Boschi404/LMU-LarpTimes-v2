// src/web/render.rs
//! HTML rendering kit: page shell assembly, HTML escaping, formatting of
//! data values, the StateChip component and the Lucide icon sprite.
//!
//! Everything dynamic goes through `esc()`; every data value renders in mono
//! (`fmt_*` helpers); every panel carries skeleton geometry and, where the
//! data quality matters, a StateChip. No JS framework anywhere.

use std::fmt::Write as _;

use crate::domain::types::SessionType;

/// Shell template (command bar / rail / stage), placeholders replaced by
/// [`layout`].
pub(crate) const SHELL: &str = include_str!("templates/shell.html");
/// Command palette dialog template.
pub(crate) const PALETTE: &str = include_str!("templates/palette.html");
/// Token-driven stylesheet (design/tokens.json emitted as CSS variables).
pub(crate) const STYLE_CSS: &str = include_str!("static/style.css");
/// Vanilla enhancement layer (palette + sort + theme).
pub(crate) const APP_JS: &str = include_str!("static/app.js");

// ---------------------------------------------------------------------------
// Escaping + formatting
// ---------------------------------------------------------------------------

/// HTML-escapes a dynamic value (track/car names, compounds, errors, ...).
pub(crate) fn esc(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// Formats a lap time as `m:ss.mmm` (`95.234` -> `1:35.234`).
pub(crate) fn fmt_lap(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "&mdash;".to_string();
    }
    let total_ms = (seconds * 1000.0).round() as i64;
    let minutes = total_ms / 60_000;
    let secs = (total_ms % 60_000) / 1000;
    let millis = total_ms % 1000;
    if minutes > 0 {
        format!("{minutes}:{secs:02}.{millis:03}")
    } else {
        format!("{secs}.{millis:03}")
    }
}

/// Formats an optional lap time; `None` renders the em-dash NO DATA marker.
pub(crate) fn fmt_lap_opt(seconds: Option<f64>) -> String {
    seconds.map_or_else(|| "&mdash;".to_string(), fmt_lap)
}

/// Formats a signed delta as `+0.412` / `-0.188` (mono, sign always shown).
pub(crate) fn fmt_delta(seconds: f64) -> String {
    let sign = if seconds >= 0.0 { "+" } else { "-" };
    format!("{sign}{}", fmt_lap(seconds.abs()))
}

/// Formats a percentage 0..1 as `92.3%`.
pub(crate) fn fmt_pct(fraction: f64) -> String {
    format!("{:.1}%", fraction * 100.0)
}

/// Formats epoch milliseconds as a UTC `YYYY-MM-DD HH:MM` stamp (mono).
/// Civil-from-days (Howard Hinnant's algorithm), no external crates.
pub(crate) fn fmt_dt(epoch_ms: i64) -> String {
    let days = epoch_ms.div_euclid(86_400_000);
    let secs_of_day = epoch_ms.rem_euclid(86_400_000) / 1000;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    let (hh, mm) = (secs_of_day / 3600, (secs_of_day % 3600) / 60);
    format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}")
}

/// Formats an optional epoch stamp; `None` renders as the NO DATA marker.
pub(crate) fn fmt_dt_opt(epoch_ms: Option<i64>) -> String {
    epoch_ms.map_or_else(|| "&mdash;".to_string(), fmt_dt)
}

/// Session type display label ("Race", "Qualifying", "Practice").
pub(crate) fn session_type_label(session_type: SessionType) -> &'static str {
    match session_type {
        SessionType::Race => "Race",
        SessionType::Qualifying => "Qualifying",
        SessionType::Practice => "Practice",
    }
}

/// Pastel chip class for a session type (blue race, yellow qualy, green practice).
pub(crate) fn session_type_class(session_type: SessionType) -> &'static str {
    match session_type {
        SessionType::Race => "chip--blue",
        SessionType::Qualifying => "chip--yellow",
        SessionType::Practice => "chip--green",
    }
}

// ---------------------------------------------------------------------------
// StateChip component
// ---------------------------------------------------------------------------

/// The shared StateChip semantics (UI-ARCH section 2): one component, five
/// data-quality states, plus the model-fit / strategy vocabularies.
/// `Fresh`/`FitStale` appear on live-telemetry surfaces (later wave); the
/// component ships the complete vocabulary now so chips never drift.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum Chip {
    /// Data fresher than 2 s (live surfaces).
    Fresh,
    /// Archive / older-than-2s data.
    Stale,
    /// Model output.
    Estimated,
    /// Flagged lap or missing sensor.
    Invalid,
    /// Never observed.
    NoData,
    /// Model fit: cold.
    FitCold,
    /// Model fit: fresh.
    FitFresh,
    /// Model fit: stale.
    FitStale,
    /// Strategy: ready.
    StrategyReady,
    /// Strategy: invalid.
    StrategyInvalid,
}

impl Chip {
    /// Chip label text.
    fn label(self) -> &'static str {
        match self {
            Chip::Fresh => "FRESH",
            Chip::Stale => "STALE",
            Chip::Estimated => "ESTIMATED",
            Chip::Invalid => "INVALID",
            Chip::NoData => "NO DATA",
            Chip::FitCold => "COLD",
            Chip::FitFresh => "FRESH FIT",
            Chip::FitStale => "STALE FIT",
            Chip::StrategyReady => "READY",
            Chip::StrategyInvalid => "INVALID",
        }
    }

    /// Pastel chip class (PART D accent table).
    fn class(self) -> &'static str {
        match self {
            Chip::Fresh | Chip::FitFresh | Chip::StrategyReady => "chip--green",
            Chip::Stale | Chip::FitStale => "chip--yellow",
            Chip::Estimated => "chip--blue",
            Chip::Invalid | Chip::StrategyInvalid => "chip--red",
            Chip::NoData | Chip::FitCold => "chip--muted",
        }
    }
}

/// Renders the StateChip component.
pub(crate) fn chip(kind: Chip) -> String {
    format!(
        "<span class=\"chip {}\">{}</span>",
        kind.class(),
        kind.label()
    )
}

/// Renders a free-label chip with an explicit pastel class (session types,
/// compound names, damper states).
pub(crate) fn label_chip(label: &str, class: &str) -> String {
    format!("<span class=\"chip {class}\">{}</span>", esc(label))
}

// ---------------------------------------------------------------------------
// Icons (Lucide, stroke 1.5)
// ---------------------------------------------------------------------------

/// Lucide icon bodies (24x24, stroke applied on the symbol). Subset actually
/// used by the dashboard; adding an icon = one row here.
const ICONS: [(&str, &str); 27] = [
    ("activity", "<path d=\"M22 12h-4l-3 9L9 3l-3 9H2\"/>"),
    (
        "car",
        "<path d=\"M19 17h2c.6 0 1-.4 1-1v-3c0-.9-.7-1.7-1.5-1.9C18.7 10.6 16 10 16 10s-1.3-1.4-2.2-2.3c-.5-.4-1.1-.7-1.8-.7H5c-.6 0-1.1.4-1.4.9l-1.4 2.9A3.7 3.7 0 0 0 2 12v4c0 .6.4 1 1 1h2\"/><circle cx=\"7\" cy=\"17\" r=\"2\"/><path d=\"M9 17h6\"/><circle cx=\"17\" cy=\"17\" r=\"2\"/>",
    ),
    (
        "chart-line",
        "<path d=\"M3 3v16a2 2 0 0 0 2 2h16\"/><path d=\"m19 9-5 5-4-4-3 3\"/>",
    ),
    ("chevron-down", "<path d=\"m6 9 6 6 6-6\"/>"),
    ("chevron-right", "<path d=\"m9 18 6-6-6-6\"/>"),
    ("chevron-up", "<path d=\"m18 15-6-6-6 6\"/>"),
    (
        "cloud-sun",
        "<path d=\"M12 2v2\"/><path d=\"m4.93 4.93 1.41 1.41\"/><path d=\"M20 12h2\"/><path d=\"m19.07 4.93-1.41 1.41\"/><path d=\"M15.947 12.65a4 4 0 0 0-5.925-4.293\"/><path d=\"M13 22a7 7 0 0 0 7-7\"/><path d=\"M5 22a7 7 0 0 1 7-7\"/>",
    ),
    (
        "command",
        "<path d=\"M15 6v12a3 3 0 1 0 3-3H6a3 3 0 1 0 3 3V6a3 3 0 1 0-3 3h12a3 3 0 1 0-3-3\"/>",
    ),
    (
        "corner-down-right",
        "<polyline points=\"15 10 20 15 15 20\"/><path d=\"M4 4v7a4 4 0 0 0 4 4h12\"/>",
    ),
    (
        "database",
        "<ellipse cx=\"12\" cy=\"5\" rx=\"9\" ry=\"3\"/><path d=\"M3 5v14a9 3 0 0 0 18 0V5\"/><path d=\"M3 12a9 3 0 0 0 18 0\"/>",
    ),
    (
        "disc-3",
        "<circle cx=\"12\" cy=\"12\" r=\"10\"/><circle cx=\"12\" cy=\"12\" r=\"2\"/><path d=\"M12 6c1.7 0 3.2.7 4.2 1.8\"/><path d=\"M18 12c0 1.7-.7 3.2-1.8 4.2\"/><path d=\"M12 18c-1.7 0-3.2-.7-4.2-1.8\"/><path d=\"M6 12c0-1.7.7-3.2 1.8-4.2\"/>",
    ),
    (
        "flag",
        "<path d=\"M4 15s1-1 4-1 5 2 8 2 4-1 4-1V3s-1 1-4 1-5-2-8-2-4 1-4 1z\"/><line x1=\"4\" x2=\"4\" y1=\"22\" y2=\"15\"/>",
    ),
    (
        "fuel",
        "<line x1=\"3\" x2=\"15\" y1=\"22\" y2=\"22\"/><line x1=\"4\" x2=\"14\" y1=\"9\" y2=\"9\"/><path d=\"M14 22V4a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v18\"/><path d=\"M14 13h2a2 2 0 0 1 2 2v2a2 2 0 0 0 2 2a2 2 0 0 0 2-2V9.83a2 2 0 0 0-.59-1.42L18 5\"/>",
    ),
    (
        "gauge",
        "<path d=\"m12 14 4-4\"/><path d=\"M3.34 19a10 10 0 1 1 17.32 0\"/>",
    ),
    (
        "git-compare",
        "<circle cx=\"18\" cy=\"18\" r=\"3\"/><circle cx=\"6\" cy=\"6\" r=\"3\"/><path d=\"M13 6h3a2 2 0 0 1 2 2v7\"/><path d=\"M11 18H8a2 2 0 0 1-2-2V9\"/>",
    ),
    (
        "history",
        "<path d=\"M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8\"/><path d=\"M3 3v5h5\"/><path d=\"M12 7v5l4 2\"/>",
    ),
    (
        "keyboard",
        "<rect width=\"20\" height=\"16\" x=\"2\" y=\"4\" rx=\"2\"/><path d=\"M6 10h.01\"/><path d=\"M10 10h.01\"/><path d=\"M14 10h.01\"/><path d=\"M18 10h.01\"/><path d=\"M8 14h8\"/>",
    ),
    (
        "layers",
        "<path d=\"m12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83Z\"/><path d=\"m22 17.65-9.17 4.16a2 2 0 0 1-1.66 0L2 17.65\"/><path d=\"m22 12.65-9.17 4.16a2 2 0 0 1-1.66 0L2 12.65\"/>",
    ),
    (
        "rotate-ccw",
        "<path d=\"M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8\"/><path d=\"M3 3v5h5\"/>",
    ),
    ("search", "<circle cx=\"11\" cy=\"11\" r=\"8\"/><path d=\"m21 21-4.3-4.3\"/>"),
    (
        "sliders-horizontal",
        "<line x1=\"21\" x2=\"14\" y1=\"4\" y2=\"4\"/><line x1=\"10\" x2=\"3\" y1=\"4\" y2=\"4\"/><line x1=\"21\" x2=\"12\" y1=\"12\" y2=\"12\"/><line x1=\"8\" x2=\"3\" y1=\"12\" y2=\"12\"/><line x1=\"21\" x2=\"16\" y1=\"20\" y2=\"20\"/><line x1=\"12\" x2=\"3\" y1=\"20\" y2=\"20\"/><line x1=\"14\" x2=\"14\" y1=\"2\" y2=\"6\"/><line x1=\"8\" x2=\"8\" y1=\"10\" y2=\"14\"/><line x1=\"16\" x2=\"16\" y1=\"18\" y2=\"22\"/>",
    ),
    (
        "sun",
        "<circle cx=\"12\" cy=\"12\" r=\"4\"/><path d=\"M12 2v2\"/><path d=\"M12 20v2\"/><path d=\"m4.93 4.93 1.41 1.41\"/><path d=\"m17.66 17.66 1.41 1.41\"/><path d=\"M2 12h2\"/><path d=\"M20 12h2\"/><path d=\"m6.34 17.66-1.41 1.41\"/><path d=\"m19.07 4.93-1.41 1.41\"/>",
    ),
    (
        "table",
        "<path d=\"M12 3v18\"/><rect width=\"18\" height=\"18\" x=\"3\" y=\"3\" rx=\"2\"/><path d=\"M3 9h18\"/><path d=\"M3 15h18\"/>",
    ),
    (
        "timer",
        "<line x1=\"10\" x2=\"14\" y1=\"2\" y2=\"2\"/><line x1=\"12\" x2=\"15\" y1=\"14\" y2=\"11\"/><circle cx=\"12\" cy=\"14\" r=\"8\"/>",
    ),
    (
        "trash-2",
        "<path d=\"M3 6h18\"/><path d=\"M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6\"/><path d=\"M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2\"/><line x1=\"10\" x2=\"10\" y1=\"11\" y2=\"17\"/><line x1=\"14\" x2=\"14\" y1=\"11\" y2=\"17\"/>",
    ),
    (
        "trending-down",
        "<polyline points=\"22 17 13.5 8.5 8.5 13.5 2 7\"/><polyline points=\"16 17 22 17 22 11\"/>",
    ),
    (
        "volume-2",
        "<polygon points=\"11 5 6 9 2 9 2 15 6 15 11 19 11 5\"/><path d=\"M15.54 8.46a5 5 0 0 1 0 7.07\"/>",
    ),
];

/// Inline `<use>` reference into the sprite (16 px standard size).
pub(crate) fn icon(name: &str) -> String {
    icon_sized(name, 16)
}

/// Icon at an explicit pixel size (14 dense / 16 standard / 20 headers).
pub(crate) fn icon_sized(name: &str, px: u8) -> String {
    let class = match px {
        14 => "icon icon--14",
        20 => "icon icon--20",
        _ => "icon",
    };
    format!("<svg class=\"{class}\" aria-hidden=\"true\"><use href=\"#i-{name}\"></use></svg>")
}

/// The hidden SVG sprite embedded once per page (icon audit: Lucide only).
pub(crate) fn icon_sprite() -> String {
    let mut out = String::from(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" style=\"display:none\" aria-hidden=\"true\">",
    );
    for (name, body) in ICONS {
        let _ = write!(
            out,
            "<symbol id=\"i-{name}\" viewBox=\"0 0 24 24\" fill=\"none\" \
             stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\" \
             stroke-linejoin=\"round\">{body}</symbol>"
        );
    }
    out.push_str("</svg>");
    out
}

// ---------------------------------------------------------------------------
// Shell assembly
// ---------------------------------------------------------------------------

/// Primary rail entries: (route, icon, label).
const RAIL: [(&str, &str, &str); 8] = [
    ("/", "activity", "Overview"),
    ("/strategy", "chart-line", "Strategy"),
    ("/handling", "gauge", "Handling"),
    ("/weather", "cloud-sun", "Weather"),
    ("/sessions", "history", "Sessions"),
    ("/compare", "git-compare", "Compare"),
    ("/archive", "table", "Archive"),
    ("/settings", "sliders-horizontal", "Settings"),
];

/// Command palette entries: (route or "#action", icon, label, hint).
pub(crate) const PALETTE_ITEMS: [(&str, &str, &str, &str); 11] = [
    ("/", "activity", "Go to Overview", "page"),
    ("/strategy", "chart-line", "Go to Strategy", "page"),
    ("/handling", "gauge", "Go to Handling", "page"),
    ("/weather", "cloud-sun", "Go to Weather", "page"),
    ("/sessions", "history", "Go to Sessions", "page"),
    ("/compare", "git-compare", "Go to Compare", "page"),
    ("/archive", "table", "Go to Archive", "page"),
    ("/settings", "sliders-horizontal", "Go to Settings", "page"),
    (
        "/archive?deleted=1",
        "trash-2",
        "Archive: show deleted laps",
        "view",
    ),
    (
        "#action-seed",
        "database",
        "Seed demo data (empty store only)",
        "action",
    ),
    (
        "#action-selftest",
        "keyboard",
        "Run the contract self-test",
        "action",
    ),
];

/// One page context handed to [`layout`].
pub(crate) struct Page {
    /// Page title (head + h1).
    pub title: &'static str,
    /// Muted sub-line under the h1.
    pub subtitle: String,
    /// Rail entry considered active (exact route match).
    pub active: &'static str,
    /// Breadcrumb: (parent label, parent route) + current page.
    pub parent: Option<(&'static str, &'static str)>,
    /// Panel markup (the bento children).
    pub content: String,
}

/// Assembles the full page HTML from the shell template.
pub(crate) fn layout(page: &Page) -> String {
    let mut crumbs = String::new();
    if let Some((label, route)) = page.parent {
        crumbs.push_str(&format!(
            "<a class=\"crumb-parent\" href=\"{route}\">{}</a>",
            esc(label)
        ));
        crumbs.push_str(&icon_sized("chevron-right", 14));
    }
    let _ = write!(
        crumbs,
        "<span class=\"crumb-here\">{}</span>",
        esc(page.title)
    );

    let mut rail = String::new();
    for (route, icon_name, label) in RAIL {
        let active = if route == page.active {
            " is-active"
        } else {
            ""
        };
        let _ = write!(
            rail,
            "<a href=\"{route}\" class=\"{active}\">{icon}<span>{}</span></a>",
            esc(label),
            icon = icon(icon_name)
        );
    }
    let _ = write!(
        rail,
        "<div class=\"rail-note\">drill-downs live inside their owning panels</div>"
    );

    let appbar = String::from(
        "<span class=\"appbar-chip\"><span class=\"dot dot--muted\"></span>source: disconnected</span>\
         <span class=\"appbar-chip\"><span class=\"dot dot--green\"></span>voice: off</span>",
    );

    let mut palette_items = String::new();
    for (href, icon_name, label, hint) in PALETTE_ITEMS {
        let _ = write!(
            palette_items,
            "<li data-label=\"{label}\" data-href=\"{href}\" tabindex=\"0\">{icon}<span>{}</span><span class=\"palette-hint\">{hint}</span></li>",
            esc(label),
            icon = icon(icon_name)
        );
    }
    let palette = PALETTE.replace("{{PALETTE_ITEMS}}", &palette_items);

    SHELL
        .replace("{{TITLE}}", &esc(page.title))
        .replace("{{SPRITE}}", &icon_sprite())
        .replace("{{BREADCRUMB}}", &crumbs)
        .replace("{{APPBAR}}", &appbar)
        .replace("{{RAIL}}", &rail)
        .replace("{{HEADING}}", &esc(page.title))
        .replace("{{STAGE_SUB}}", &esc(&page.subtitle))
        .replace("{{CONTENT}}", &page.content)
        .replace("{{PALETTE}}", &palette)
}

// ---------------------------------------------------------------------------
// Panel + skeleton primitives
// ---------------------------------------------------------------------------

/// Panel size (scale law: every screen keeps <= 7 primary panels).
#[derive(Clone, Copy)]
pub(crate) enum PanelSize {
    /// 3 of 12 columns.
    Sm,
    /// 4 of 12 columns.
    Md,
    /// 6 of 12 columns.
    Lg,
    /// Full row.
    Full,
}

impl PanelSize {
    fn class(self) -> &'static str {
        match self {
            PanelSize::Sm => "panel--sm",
            PanelSize::Md => "panel--md",
            PanelSize::Lg => "panel--lg",
            PanelSize::Full => "panel--full",
        }
    }
}

/// Renders one registered panel: header (icon + title + chips + optional
/// drill-down link), body, and skeleton geometry that shows only when the
/// body is empty (CSS `:has` rule; identical geometry, zero layout shift).
pub(crate) fn panel(
    size: PanelSize,
    icon_name: &str,
    title: &str,
    chips: &[Chip],
    drill: Option<(&str, &str)>,
    body: &str,
) -> String {
    let mut head_chips = String::new();
    for kind in chips {
        head_chips.push_str(&chip(*kind));
    }

    let drill_html = match drill {
        Some((label, route)) => format!(
            "<a class=\"drill\" href=\"{route}\">{label}{}</a>",
            icon_sized("chevron-right", 14)
        ),
        None => String::new(),
    };

    let chips_and_drill = if head_chips.is_empty() {
        drill_html
    } else {
        format!(
            "<span class=\"chips-and-drill\"><span class=\"panel-chips\">{head_chips}</span>{drill_html}</span>"
        )
    };

    let body_class = if body.trim().is_empty() {
        "panel-body is-empty"
    } else {
        "panel-body"
    };

    format!(
        "<section class=\"panel {size_class}\">\
           <header class=\"panel-head\">{icon}<h2>{title}</h2>{chips_and_drill}</header>\
           <div class=\"{body_class}\">{body}</div>\
           <div class=\"skel-stack\">\
             <div class=\"skel skel-box\"></div>\
             <div class=\"skel skel-line\" style=\"width:82%\"></div>\
             <div class=\"skel skel-line\" style=\"width:64%\"></div>\
           </div>\
         </section>",
        size_class = size.class(),
        icon = icon(icon_name),
        title = esc(title),
    )
}

/// Key/value row of a panel body (`dt` label, mono value).
pub(crate) fn kv(label: &str, value: &str) -> String {
    format!("<dt>{}</dt><dd class=\"mono\">{value}</dd>", esc(label))
}

/// Wraps key/value rows into the grid definition list.
pub(crate) fn kv_grid(rows: &[String]) -> String {
    format!("<dl class=\"kv\">{}</dl>", rows.concat())
}

/// Small empty-state note used instead of a table when there is no data.
pub(crate) fn empty_note(text: &str) -> String {
    format!("<div class=\"empty\">{}</div>", esc(text))
}
