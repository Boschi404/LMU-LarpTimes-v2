// src/web/svg.rs
//! Server-rendered inline SVG charts built from real store queries
//! (PART E: "Charts as server-rendered inline SVG built from real store
//! queries"). No JS charting: everything here renders to static markup.

use std::fmt::Write as _;

use crate::domain::handling::GripCircle;
use crate::domain::types::WHEEL_LABELS;

/// CSS class of a chart root.
const CHART_CLASS: &str = "chart";

/// One polyline series for [`line_chart`].
pub(crate) struct Series<'a> {
    /// Legend label (rendered top-left).
    pub label: &'a str,
    /// CSS class fragment (`series--blue`, `series--red`, ...).
    pub class: &'a str,
    /// Points as (x, y) in data space.
    pub points: &'a [(f64, f64)],
}

/// Renders a line chart with hairline grid, mono axis labels and a legend.
/// Deterministic scaling from the data extent; empty series render an
/// empty-state box.
pub(crate) fn line_chart(series: &[Series<'_>], width: i32, height: i32, y_label: &str) -> String {
    let all: Vec<(f64, f64)> = series
        .iter()
        .flat_map(|s| s.points.iter().copied())
        .collect();
    if all.is_empty() {
        return "<div class=\"empty\">No samples for this window yet.</div>".to_string();
    }
    let x_min = all.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let x_max = all.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    let y_min = all.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let y_max = all.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
    let (x_lo, x_hi) = range_with_margin(x_min, x_max);
    let (y_lo, y_hi) = range_with_margin(y_min, y_max);

    // Plot area inside the viewBox (room for labels).
    let (left, right, top, bottom) = (46.0, 12.0, 14.0, 22.0);
    let plot_w = f64::from(width) - left - right;
    let plot_h = f64::from(height) - top - bottom;
    let sx = |x: f64| left + (x - x_lo) / (x_hi - x_lo).max(1e-9) * plot_w;
    let sy = |y: f64| top + (y_hi - y) / (y_hi - y_lo).max(1e-9) * plot_h;

    let mut out = String::new();
    let _ = write!(
        out,
        "<svg class=\"{CHART_CLASS}\" viewBox=\"0 0 {width} {height}\" role=\"img\" aria-label=\"{y_label} chart\">"
    );

    // Horizontal grid + y labels (4 lines).
    for i in 0..=3 {
        let y = y_lo + (y_hi - y_lo) * f64::from(i) / 3.0;
        let py = sy(y);
        let _ = write!(
            out,
            "<line class=\"grid-line\" x1=\"{left}\" y1=\"{py:.1}\" x2=\"{}\" y2=\"{py:.1}\"/>",
            f64::from(width) - right
        );
        let _ = write!(
            out,
            "<text x=\"6\" y=\"{:.1}\" font-size=\"10\">{:.0}</text>",
            py + 3.0,
            y
        );
    }
    // X axis + first/last labels.
    let _ = write!(
        out,
        "<line class=\"axis-line\" x1=\"{left}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"/>",
        f64::from(height) - bottom,
        f64::from(width) - right,
        f64::from(height) - bottom
    );
    let _ = write!(
        out,
        "<text x=\"{left}\" y=\"{}\" font-size=\"10\">{:.0}</text><text x=\"{}\" y=\"{}\" font-size=\"10\" text-anchor=\"end\">{:.0}</text>",
        f64::from(height) - 8.0,
        x_lo,
        f64::from(width) - right,
        f64::from(height) - 8.0,
        x_hi
    );

    for s in series {
        if s.points.is_empty() {
            continue;
        }
        let mut path = String::new();
        for (i, (x, y)) in s.points.iter().enumerate() {
            let _ = write!(
                path,
                "{}{:.1},{:.1} ",
                if i == 0 { "M" } else { "L" },
                sx(*x),
                sy(*y)
            );
        }
        let _ = write!(
            out,
            "<path class=\"series {}\" d=\"{path}\"/><text x=\"{left}\" y=\"10\" font-size=\"10\" class=\"legend\">{}</text>",
            s.class,
            crate::web::render::esc(s.label)
        );
    }
    out.push_str("</svg>");
    out
}

/// Data range with a small margin so the series never touches the frame.
fn range_with_margin(lo: f64, hi: f64) -> (f64, f64) {
    if !lo.is_finite() || !hi.is_finite() {
        return (0.0, 1.0);
    }
    if (hi - lo).abs() < 1e-9 {
        return (lo - 1.0, hi + 1.0);
    }
    let margin = (hi - lo) * 0.08;
    (lo - margin, hi + margin)
}

/// Renders the grip circle: a car outline with one circle per corner whose
/// radius and color encode grip, plus the balance bar. Static markup only.
pub(crate) fn grip_circle_svg(circle: &GripCircle) -> String {
    let size = 220.0;
    // Corner centers: FL, FR, RL, RR.
    let centers = [(72.0, 62.0), (148.0, 62.0), (72.0, 158.0), (148.0, 158.0)];
    let mut out = String::new();
    let _ = write!(
        out,
        "<svg class=\"chart grip-svg\" viewBox=\"0 0 {size} {size}\" role=\"img\" aria-label=\"Grip circle per corner\">"
    );
    // Chassis outline (rounded rect + axles).
    let _ = write!(
        out,
        "<rect x=\"48\" y=\"28\" width=\"124\" height=\"164\" rx=\"18\" fill=\"none\" class=\"series series--muted\"/>"
    );
    let _ = write!(
        out,
        "<line x1=\"52\" y1=\"76\" x2=\"168\" y2=\"76\" class=\"series series--muted\"/>"
    );
    let _ = write!(
        out,
        "<line x1=\"52\" y1=\"144\" x2=\"168\" y2=\"144\" class=\"series series--muted\"/>"
    );

    for corner in &circle.corners {
        let Some(&(px, py)) = centers.get(corner.wheel) else {
            continue;
        };
        let r = 16.0 + corner.grip * 22.0;
        // Pastel fill: green when >= 0.8, yellow >= 0.5, red below.
        let fill = if corner.grip >= 0.8 {
            "var(--green-bg)"
        } else if corner.grip >= 0.5 {
            "var(--yellow-bg)"
        } else {
            "var(--red-bg)"
        };
        let stroke = if corner.grip >= 0.8 {
            "var(--green-fg)"
        } else if corner.grip >= 0.5 {
            "var(--yellow-fg)"
        } else {
            "var(--red-fg)"
        };
        let _ = write!(
            out,
            "<circle cx=\"{px}\" cy=\"{py}\" r=\"{r:.1}\" fill=\"{fill}\" stroke=\"{stroke}\" stroke-width=\"1.5\"/>"
        );
        let _ = write!(
            out,
            "<text x=\"{px}\" y=\"{:.1}\" font-size=\"10\" text-anchor=\"middle\">{}</text>",
            py + 3.0,
            WHEEL_LABELS.get(corner.wheel).copied().unwrap_or("?")
        );
        let _ = write!(
            out,
            "<text x=\"{px}\" y=\"{:.1}\" font-size=\"9\" text-anchor=\"middle\" fill=\"var(--muted)\">{:.2}</text>",
            py + 14.0,
            corner.grip
        );
    }

    // Balance bar: front grip vs rear grip.
    let bar_y = size - 14.0;
    let _ = write!(
        out,
        "<line x1=\"48\" y1=\"{bar_y}\" x2=\"172\" y2=\"{bar_y}\" class=\"series series--muted\"/>"
    );
    let mid = (circle.balance.clamp(-1.0, 1.0) + 1.0) / 2.0; // 0..1, 0.5 = balanced
    let marker = 48.0 + mid * 124.0;
    let _ = write!(
        out,
        "<circle cx=\"{marker:.1}\" cy=\"{bar_y}\" r=\"4\" fill=\"var(--blue-fg)\"/>"
    );
    let _ = write!(
        out,
        "<text x=\"176\" y=\"{:.1}\" font-size=\"9\" fill=\"var(--muted)\">F{:+.2}</text>",
        bar_y + 3.0,
        circle.balance
    );
    out.push_str("</svg>");
    out
}

/// Per-micro-sector delta bars: positive (slower) above the axis in red,
/// negative (faster) below in green. Centered axis, one bar per value.
pub(crate) fn delta_bars_svg(values: &[f64], width: i32, height: i32) -> String {
    if values.is_empty() {
        return "<div class=\"empty\">Both laps need equal-length micro-sector arrays.</div>"
            .to_string();
    }
    let max_abs = values.iter().fold(0.0_f64, |m, v| m.max(v.abs())).max(0.05);
    let baseline = f64::from(height) * 0.6;
    let slot = f64::from(width) / values.len() as f64;
    let bar_w = (slot * 0.62).max(1.5);
    let mut out = String::new();
    let _ = write!(
        out,
        "<svg class=\"chart\" viewBox=\"0 0 {width} {height}\" role=\"img\" aria-label=\"Micro-sector deltas\">"
    );
    let _ = write!(
        out,
        "<line class=\"axis-line\" x1=\"0\" y1=\"{baseline:.1}\" x2=\"{width}\" y2=\"{baseline:.1}\"/>"
    );
    for (i, v) in values.iter().enumerate() {
        let px = i as f64 * slot + (slot - bar_w) / 2.0;
        let bar_h = (v.abs() / max_abs) * (baseline - 10.0);
        let (y, fill) = if *v >= 0.0 {
            (baseline - bar_h, "var(--red-fg)")
        } else {
            (baseline, "var(--green-fg)")
        };
        let _ = write!(
            out,
            "<rect x=\"{px:.1}\" y=\"{y:.1}\" width=\"{bar_w:.1}\" height=\"{bar_h:.1}\" rx=\"1\" fill=\"{fill}\"/>"
        );
    }
    // Scale caption.
    let _ = write!(
        out,
        "<text x=\"4\" y=\"12\" font-size=\"10\">+{:.2}s / -{:.2}s scale</text>",
        max_abs, max_abs
    );
    out.push_str("</svg>");
    out
}

/// Horizontal stint composition bar (one colored segment per stint, compound
/// pastels). Deterministic color mapping per compound name.
pub(crate) fn stint_bar_svg(stints: &[(u32, u32, String)], total_laps: u32) -> String {
    if stints.is_empty() || total_laps == 0 {
        return "<div class=\"empty\">No stint plan.</div>".to_string();
    }
    let mut out = String::from("<div class=\"stint-bar\">");
    for (start, end, compound) in stints {
        let laps = end.saturating_sub(*start) + 1;
        let pct = f64::from(laps) / f64::from(total_laps) * 100.0;
        let color = compound_color(compound);
        let _ = write!(
            out,
            "<span style=\"width:{pct:.2}%;background:{color}\" title=\"{} L{start}-L{end}\"></span>",
            crate::web::render::esc(compound),
        );
    }
    out.push_str("</div>");
    out
}

/// Pastel color token per compound name.
fn compound_color(compound: &str) -> &'static str {
    match compound {
        "Soft" => "var(--red-bg)",
        "Medium" => "var(--yellow-bg)",
        "Hard" => "var(--card-alt)",
        "Wet" => "var(--blue-bg)",
        "Intermediate" => "var(--green-bg)",
        _ => "var(--card-alt)",
    }
}
