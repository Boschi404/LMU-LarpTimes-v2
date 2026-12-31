// src/overlay/icons.rs
//! Lucide icon renderer (docs/UI-ARCH.md section 9: Lucide only, stroke
//! 1.5, NEVER an emoji). The icons the registry uses are embedded here as
//! the exact lucide-static 0.468.0 vector data (ISC license, attribution
//! comment preserved) and drawn as egui Painter vectors: strokes only, no
//! images, no fonts.
//!
//! The embedded `<path d>` strings are walked by a small SVG-path engine
//! (M/m L/l H/h V/v C/c S/s A/a Z/z) that flattens arcs and cubics into
//! polylines, so glyphs keep their true geometry at any size.

use eframe::egui;
use eframe::egui::{Color32, Pos2, Rect, Stroke, Vec2};

/// Lucide viewBox is 24x24; icons draw into a caller-provided square rect.
const VIEWBOX: f32 = 24.0;

/// One embedded vector element of a Lucide icon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Glyph {
    /// `<line x1 y1 x2 y2>`
    Line {
        /// Start x.
        x1: f32,
        /// Start y.
        y1: f32,
        /// End x.
        x2: f32,
        /// End y.
        y2: f32,
    },
    /// `<polyline points="x,y ...">`
    Polyline(&'static [(f32, f32)]),
    /// `<circle cx cy r>`
    Circle {
        /// Center x.
        cx: f32,
        /// Center y.
        cy: f32,
        /// Radius.
        r: f32,
    },
    /// `<rect x y width height rx>`
    Rect {
        /// Left.
        x: f32,
        /// Top.
        y: f32,
        /// Width.
        w: f32,
        /// Height.
        h: f32,
        /// Corner radius.
        rx: f32,
    },
    /// `<path d="...">` (raw lucide-static 0.468.0 path data).
    Path(&'static str),
    /// Degenerate segment rendered as a round dot (lucide "h.01" dots).
    Dot {
        /// Dot x.
        x: f32,
        /// Dot y.
        y: f32,
    },
}

/// An icon definition: the registry's `icon` id maps to one of these.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IconDef {
    /// Lucide icon id (matches `design/panels.json` `icon` values).
    pub name: &'static str,
    /// Embedded vector shapes (exact lucide-static 0.468.0 geometry).
    pub shapes: &'static [Glyph],
}

// ---------------------------------------------------------------------------
// Embedded lucide-static v0.468.0 vector data (ISC license)
// ---------------------------------------------------------------------------

/// Icons used by `design/panels.json` plus shell chrome (eye/mouse/save/...).
pub static ICONS: &[IconDef] = &[
    IconDef {
        name: "fuel",
        shapes: &[
            Glyph::Line { x1: 3.0, y1: 22.0, x2: 15.0, y2: 22.0 },
            Glyph::Line { x1: 4.0, y1: 9.0, x2: 14.0, y2: 9.0 },
            Glyph::Path("M14 22V4a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v18"),
            Glyph::Path(
                "M14 13h2a2 2 0 0 1 2 2v2a2 2 0 0 0 2 2a2 2 0 0 0 2-2V9.83a2 2 0 0 0-.59-1.42L18 5",
            ),
        ],
    },
    IconDef {
        name: "trending-down",
        shapes: &[
            Glyph::Polyline(&[(22.0, 17.0), (13.5, 8.5), (8.5, 13.5), (2.0, 7.0)]),
            Glyph::Polyline(&[(16.0, 17.0), (22.0, 17.0), (22.0, 11.0)]),
        ],
    },
    IconDef {
        name: "timer",
        shapes: &[
            Glyph::Line { x1: 10.0, y1: 2.0, x2: 14.0, y2: 2.0 },
            Glyph::Line { x1: 12.0, y1: 14.0, x2: 15.0, y2: 11.0 },
            Glyph::Circle { cx: 12.0, cy: 14.0, r: 8.0 },
        ],
    },
    IconDef {
        name: "git-compare",
        shapes: &[
            Glyph::Circle { cx: 18.0, cy: 18.0, r: 3.0 },
            Glyph::Circle { cx: 6.0, cy: 6.0, r: 3.0 },
            Glyph::Path("M13 6h3a2 2 0 0 1 2 2v7"),
            Glyph::Path("M11 18H8a2 2 0 0 1-2-2V9"),
        ],
    },
    IconDef {
        name: "flag",
        shapes: &[
            Glyph::Path("M4 15s1-1 4-1 5 2 8 2 4-1 4-1V3s-1 1-4 1-5-2-8-2-4 1-4 1z"),
            Glyph::Line { x1: 4.0, y1: 22.0, x2: 4.0, y2: 15.0 },
        ],
    },
    IconDef {
        name: "disc-3",
        shapes: &[
            Glyph::Circle { cx: 12.0, cy: 12.0, r: 10.0 },
            Glyph::Path("M6 12c0-1.7.7-3.2 1.8-4.2"),
            Glyph::Circle { cx: 12.0, cy: 12.0, r: 2.0 },
            Glyph::Path("M18 12c0 1.7-.7 3.2-1.8 4.2"),
        ],
    },
    IconDef {
        name: "wrench",
        shapes: &[Glyph::Path(
            "M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94l-3.76 3.76z",
        )],
    },
    IconDef {
        name: "square-activity",
        shapes: &[
            Glyph::Rect { x: 3.0, y: 3.0, w: 18.0, h: 18.0, rx: 2.0 },
            Glyph::Path("M17 12h-2l-2 5-2-10-2 5H7"),
        ],
    },
    IconDef {
        name: "trophy",
        shapes: &[
            Glyph::Path("M6 9H4.5a2.5 2.5 0 0 1 0-5H6"),
            Glyph::Path("M18 9h1.5a2.5 2.5 0 0 0 0-5H18"),
            Glyph::Path("M4 22h16"),
            Glyph::Path("M10 14.66V17c0 .55-.47.98-.97 1.21C7.85 18.75 7 20.24 7 22"),
            Glyph::Path("M14 14.66V17c0 .55.47.98.97 1.21C16.15 18.75 17 20.24 17 22"),
            Glyph::Path("M18 2H6v7a6 6 0 0 0 12 0V2Z"),
        ],
    },
    IconDef {
        name: "layers",
        shapes: &[
            Glyph::Path(
                "M12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83z",
            ),
            Glyph::Path(
                "M2 12a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 12",
            ),
            Glyph::Path(
                "M2 17a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 17",
            ),
        ],
    },
    IconDef {
        name: "scan-line",
        shapes: &[
            Glyph::Path("M3 7V5a2 2 0 0 1 2-2h2"),
            Glyph::Path("M17 3h2a2 2 0 0 1 2 2v2"),
            Glyph::Path("M21 17v2a2 2 0 0 1-2 2h-2"),
            Glyph::Path("M7 21H5a2 2 0 0 1-2-2v-2"),
            Glyph::Line { x1: 7.0, y1: 12.0, x2: 17.0, y2: 12.0 },
        ],
    },
    IconDef {
        name: "cloud-sun",
        shapes: &[
            Glyph::Path("M12 2v2"),
            Glyph::Path("m4.93 4.93 1.41 1.41"),
            Glyph::Path("M20 12h2"),
            Glyph::Path("m19.07 4.93-1.41 1.41"),
            Glyph::Path("M15.947 12.65a4 4 0 0 0-5.925-4.128"),
            Glyph::Path("M13 22H7a5 5 0 1 1 4.9-6H13a3 3 0 0 1 0 6Z"),
        ],
    },
    IconDef {
        name: "volume-2",
        shapes: &[
            Glyph::Path(
                "M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z",
            ),
            Glyph::Path("M16 9a5 5 0 0 1 0 6"),
            Glyph::Path("M19.364 18.364a9 9 0 0 0 0-12.728"),
        ],
    },
    IconDef {
        name: "circle-gauge",
        shapes: &[
            Glyph::Path("M15.6 2.7a10 10 0 1 0 5.7 5.7"),
            Glyph::Circle { cx: 12.0, cy: 12.0, r: 2.0 },
            Glyph::Path("M13.4 10.6 19 5"),
        ],
    },
    IconDef {
        name: "corner-down-right",
        shapes: &[
            Glyph::Polyline(&[(15.0, 10.0), (20.0, 15.0), (15.0, 20.0)]),
            Glyph::Path("M4 4v7a4 4 0 0 0 4 4h12"),
        ],
    },
    IconDef {
        name: "chart-line",
        shapes: &[
            Glyph::Path("M3 3v16a2 2 0 0 0 2 2h16"),
            Glyph::Path("m19 9-5 5-4-4-3 3"),
        ],
    },
    IconDef {
        name: "triangle-alert",
        shapes: &[
            Glyph::Path(
                "m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3",
            ),
            Glyph::Path("M12 9v4"),
            Glyph::Path("M12 17h.01"),
        ],
    },
    IconDef {
        name: "car",
        shapes: &[
            Glyph::Path(
                "M19 17h2c.6 0 1-.4 1-1v-3c0-.9-.7-1.7-1.5-1.9C18.7 10.6 16 10 16 10s-1.3-1.4-2.2-2.3c-.5-.4-1.1-.7-1.8-.7H5c-.6 0-1.1.4-1.4.9l-1.4 2.9A3.7 3.7 0 0 0 2 12v4c0 .6.4 1 1 1h2",
            ),
            Glyph::Circle { cx: 7.0, cy: 17.0, r: 2.0 },
            Glyph::Line { x1: 9.0, y1: 17.0, x2: 17.0, y2: 17.0 },
            Glyph::Circle { cx: 17.0, cy: 17.0, r: 2.0 },
        ],
    },
    IconDef {
        name: "history",
        shapes: &[
            Glyph::Path("M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"),
            Glyph::Path("M3 3v5h5"),
            Glyph::Path("M12 7v5l4 2"),
        ],
    },
    IconDef {
        name: "table-2",
        shapes: &[Glyph::Path(
            "M9 3H5a2 2 0 0 0-2 2v4m6-6h10a2 2 0 0 1 2 2v4M9 3v18m0 0h10a2 2 0 0 0 2-2V9M9 21H5a2 2 0 0 1-2-2V9m0 0h18",
        )],
    },
    IconDef {
        name: "eye",
        shapes: &[
            Glyph::Path(
                "M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0",
            ),
            Glyph::Circle { cx: 12.0, cy: 12.0, r: 3.0 },
        ],
    },
    IconDef {
        name: "eye-off",
        shapes: &[
            Glyph::Path(
                "M10.733 5.076a10.744 10.744 0 0 1 11.205 6.575 1 1 0 0 1 0 .696 10.747 10.747 0 0 1-1.444 2.49",
            ),
            Glyph::Path("M14.084 14.158a3 3 0 0 1-4.242-4.242"),
            Glyph::Path(
                "M17.479 17.499a10.75 10.75 0 0 1-15.417-5.151 1 1 0 0 1 0-.696 10.75 10.75 0 0 1 4.446-5.143",
            ),
            Glyph::Path("m2 2 20 20"),
        ],
    },
    IconDef {
        name: "mouse-pointer-click",
        shapes: &[
            Glyph::Path("M14 4.1 12 6"),
            Glyph::Path("m5.1 8-2.9-.8"),
            Glyph::Path("m6 12-1.9 2"),
            Glyph::Path("M7.2 2.2 8 5.1"),
            Glyph::Path(
                "M9.037 9.69a.498.498 0 0 1 .653-.653l11 4.5a.5.5 0 0 1-.074.949l-4.349 1.041a1 1 0 0 0-.74.739l-1.04 4.35a.5.5 0 0 1-.95.074z",
            ),
        ],
    },
    IconDef {
        name: "layout-dashboard",
        shapes: &[
            Glyph::Rect { x: 3.0, y: 3.0, w: 7.0, h: 9.0, rx: 1.0 },
            Glyph::Rect { x: 14.0, y: 3.0, w: 7.0, h: 5.0, rx: 1.0 },
            Glyph::Rect { x: 14.0, y: 12.0, w: 7.0, h: 9.0, rx: 1.0 },
            Glyph::Rect { x: 3.0, y: 16.0, w: 7.0, h: 5.0, rx: 1.0 },
        ],
    },
    IconDef {
        name: "pin",
        shapes: &[
            Glyph::Path("M12 17v5"),
            Glyph::Path(
                "M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z",
            ),
        ],
    },
    IconDef {
        name: "x",
        shapes: &[
            Glyph::Path("M18 6 6 18"),
            Glyph::Path("m6 6 12 12"),
        ],
    },
    IconDef {
        name: "minus",
        shapes: &[Glyph::Path("M5 12h14")],
    },
    IconDef {
        name: "plus",
        shapes: &[
            Glyph::Path("M5 12h14"),
            Glyph::Path("M12 5v14"),
        ],
    },
    IconDef {
        name: "settings-2",
        shapes: &[
            Glyph::Path("M20 7h-9"),
            Glyph::Path("M14 17H5"),
            Glyph::Circle { cx: 17.0, cy: 17.0, r: 3.0 },
            Glyph::Circle { cx: 7.0, cy: 7.0, r: 3.0 },
        ],
    },
    IconDef {
        name: "save",
        shapes: &[
            Glyph::Path(
                "M15.2 3a2 2 0 0 1 1.4.6l3.8 3.8a2 2 0 0 1 .6 1.4V19a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z",
            ),
            Glyph::Path("M17 21v-7a1 1 0 0 0-1-1H8a1 1 0 0 0-1 1v7"),
            Glyph::Path("M7 3v4a1 1 0 0 0 1 1h7"),
        ],
    },
    IconDef {
        name: "gauge",
        shapes: &[
            Glyph::Path("m12 14 4-4"),
            Glyph::Path("M3.34 19a10 10 0 1 1 17.32 0"),
        ],
    },
];

/// Resolves a registry `icon` id to its embedded vector data.
pub fn resolve(name: &str) -> Option<&'static IconDef> {
    ICONS.iter().find(|def| def.name == name)
}

/// Resolves a registry icon id, falling back to the neutral dot glyph
/// (an unknown registry icon must never break the shell).
pub fn resolve_or_dot(name: &str) -> &'static IconDef {
    resolve(name).unwrap_or(&FALLBACK)
}

/// Neutral fallback glyph (a single dot) for unknown icon ids.
pub static FALLBACK: IconDef = IconDef {
    name: "dot",
    shapes: &[Glyph::Circle {
        cx: 12.0,
        cy: 12.0,
        r: 3.0,
    }],
};

/// Draws an icon centered in `rect`, scaled to `rect` size, stroke 1.5 at
/// the 24 px reference (scaled proportionally), round caps/joins.
pub fn draw(painter: &egui::Painter, rect: Rect, def: &IconDef, color: Color32) {
    let size = rect.width().min(rect.height());
    if size <= 1.0 {
        return;
    }
    let scale = size / VIEWBOX;
    let stroke = Stroke::new((1.5 * scale).max(1.0), color);
    let center = rect.center();
    let map = |x: f32, y: f32| -> Pos2 {
        Pos2::new(
            center.x + (x - VIEWBOX / 2.0) * scale,
            center.y + (y - VIEWBOX / 2.0) * scale,
        )
    };

    let mut shapes: Vec<egui::Shape> = Vec::new();
    for seg in def.shapes {
        match *seg {
            Glyph::Line { x1, y1, x2, y2 } => {
                let (a, b) = (map(x1, y1), map(x2, y2));
                if a.distance(b) < stroke.width.max(0.75) {
                    // Degenerate segments ("h.01" dots) draw as round dots.
                    shapes.push(egui::Shape::circle_filled(a, stroke.width / 2.0, color));
                } else {
                    shapes.push(egui::Shape::line_segment([a, b], stroke));
                }
            }
            Glyph::Polyline(points) => {
                let mapped: Vec<Pos2> = points.iter().map(|(x, y)| map(*x, *y)).collect();
                shapes.push(egui::Shape::line(mapped, stroke));
            }
            Glyph::Circle { cx, cy, r } => {
                shapes.push(egui::Shape::circle_stroke(map(cx, cy), r * scale, stroke));
            }
            Glyph::Rect { x, y, w, h, rx } => {
                let min = map(x, y);
                let max = map(x + w, y + h);
                let radius = (rx * scale).min(w.min(h) / 2.0 * scale);
                shapes.push(egui::Shape::rect_stroke(
                    Rect::from_min_max(min, max),
                    egui::CornerRadius::same(radius.round() as u8),
                    stroke,
                    egui::StrokeKind::Inside,
                ));
            }
            Glyph::Path(d) => {
                for subpath in flatten_path(d, scale) {
                    let mapped: Vec<Pos2> = subpath
                        .iter()
                        .map(|p| map(p.x as f32, p.y as f32))
                        .collect();
                    if mapped.len() == 1 {
                        shapes.push(egui::Shape::circle_filled(
                            mapped[0],
                            stroke.width / 2.0,
                            color,
                        ));
                    } else {
                        shapes.push(egui::Shape::line(mapped, stroke));
                    }
                }
            }
            Glyph::Dot { x, y } => {
                shapes.push(egui::Shape::circle_filled(
                    map(x, y),
                    stroke.width / 2.0,
                    color,
                ));
            }
        }
    }
    painter.add(egui::Shape::Vec(shapes));
}

// ---------------------------------------------------------------------------
// SVG path engine: tokens -> flattened subpaths
// ---------------------------------------------------------------------------

/// Flattens an SVG path `d` string into subpaths of view-box points
/// (scaled by `scale` only for the degenerate-dot threshold later; the
/// returned points stay in 24-unit view-box space).
fn flatten_path(d: &str, _scale: f32) -> Vec<Vec<Pos2>> {
    let tokens = tokenize(d);
    let mut walker = PathWalker::new(tokens);
    walker.run();
    walker.subpaths
}

/// One path token: a command letter or a number.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Tok {
    /// Command letter (M, m, L, l, ...).
    Cmd(char),
    /// Coordinate number.
    Num(f64),
}

/// Splits a `d` string into command/number tokens (lucide paths use
/// compact notation like `0 0 0-2-2H6`, so `-` and `.` start new numbers).
fn tokenize(d: &str) -> Vec<Tok> {
    let mut tokens = Vec::new();
    let mut number = String::new();
    let mut chars = d.chars();
    let flush = |number: &mut String, tokens: &mut Vec<Tok>| {
        if !number.is_empty() {
            if let Ok(v) = number.parse::<f64>() {
                tokens.push(Tok::Num(v));
            }
            number.clear();
        }
    };
    while let Some(c) = chars.next() {
        if c.is_ascii_alphabetic() {
            flush(&mut number, &mut tokens);
            tokens.push(Tok::Cmd(c));
        } else if c.is_ascii_digit()
            || c == '-'
            || c == '.'
            || ((c == 'e' || c == 'E')
                && !number.is_empty()
                && !number.ends_with('e')
                && !number.ends_with('E'))
        {
            // A second '.' or a sign right after digits starts a new number.
            if c == '-' && number.ends_with(|ch: char| ch.is_ascii_digit())
                || c == '.' && number.contains('.')
            {
                flush(&mut number, &mut tokens);
            }
            number.push(c);
        }
        // whitespace and commas are separators
    }
    flush(&mut number, &mut tokens);
    tokens
}

/// State of the path walker.
struct PathWalker {
    tokens: Vec<Tok>,
    pos: usize,
    /// Current pen position.
    x: f64,
    y: f64,
    /// Start point of the current subpath (Z returns here).
    sx: f64,
    sy: f64,
    /// Last cubic control point (S/s smooth-cubic reflection source).
    last_cx: f64,
    last_cy: f64,
    /// Completed subpaths.
    subpaths: Vec<Vec<Pos2>>,
    /// Subpath currently being built.
    current: Vec<Pos2>,
}

impl PathWalker {
    fn new(tokens: Vec<Tok>) -> Self {
        PathWalker {
            tokens,
            pos: 0,
            x: 0.0,
            y: 0.0,
            sx: 0.0,
            sy: 0.0,
            last_cx: 0.0,
            last_cy: 0.0,
            subpaths: Vec::new(),
            current: Vec::new(),
        }
    }

    fn peek_cmd(&self) -> Option<char> {
        match self.tokens.get(self.pos) {
            Some(Tok::Cmd(c)) => Some(*c),
            _ => None,
        }
    }

    fn next_cmd(&mut self) -> Option<char> {
        if let Some(Tok::Cmd(c)) = self.tokens.get(self.pos) {
            let c = *c;
            self.pos += 1;
            Some(c)
        } else {
            None
        }
    }

    /// Takes the next `n` numbers; returns None (and rewinds nothing) when
    /// the path is truncated (defensive: a malformed path must not panic).
    fn nums<const N: usize>(&mut self) -> Option<[f64; N]> {
        let mut out = [0.0; N];
        for slot in &mut out {
            match self.tokens.get(self.pos) {
                Some(Tok::Num(v)) => {
                    *slot = *v;
                    self.pos += 1;
                }
                _ => return None,
            }
        }
        Some(out)
    }

    fn start_subpath(&mut self, x: f64, y: f64) {
        if !self.current.is_empty() {
            self.subpaths.push(std::mem::take(&mut self.current));
        }
        self.x = x;
        self.y = y;
        self.sx = x;
        self.sy = y;
        self.current.push(Pos2::new(x as f32, y as f32));
    }

    fn line_to(&mut self, x: f64, y: f64) {
        self.x = x;
        self.y = y;
        self.current.push(Pos2::new(x as f32, y as f32));
    }

    fn close_subpath(&mut self) {
        if !self.current.is_empty() {
            self.current.push(Pos2::new(self.sx as f32, self.sy as f32));
            self.subpaths.push(std::mem::take(&mut self.current));
        }
        self.x = self.sx;
        self.y = self.sy;
    }

    fn cubic_to(&mut self, cx1: f64, cy1: f64, cx2: f64, cy2: f64, x: f64, y: f64) {
        let p0 = (self.x, self.y);
        let points = flatten_cubic((p0.0, p0.1), (cx1, cy1), (cx2, cy2), (x, y), FLATTEN_STEPS);
        for p in points {
            self.current.push(Pos2::new(p.0 as f32, p.1 as f32));
        }
        self.last_cx = cx2;
        self.last_cy = cy2;
        self.x = x;
        self.y = y;
    }

    fn run(&mut self) {
        // The first command of a path must be a moveto; anything else is
        // treated as an absolute moveto start.
        let mut last_cmd = 'M';
        while self.pos < self.tokens.len() {
            let cmd = match self.peek_cmd() {
                Some(_) => self.next_cmd().unwrap_or('M'),
                None => last_cmd, // implicit repeat of the last command
            };
            let absolute = cmd.is_ascii_uppercase();
            match cmd.to_ascii_lowercase() {
                'm' => {
                    if let Some([dx, dy]) = self.nums::<2>() {
                        let (tx, ty) = if absolute {
                            (dx, dy)
                        } else {
                            (self.x + dx, self.y + dy)
                        };
                        self.start_subpath(tx, ty);
                    }
                }
                'l' => {
                    if let Some([dx, dy]) = self.nums::<2>() {
                        let (tx, ty) = if absolute {
                            (dx, dy)
                        } else {
                            (self.x + dx, self.y + dy)
                        };
                        self.line_to(tx, ty);
                    }
                }
                'h' => {
                    if let Some([dx]) = self.nums::<1>() {
                        let tx = if absolute { dx } else { self.x + dx };
                        self.line_to(tx, self.y);
                    }
                }
                'v' => {
                    if let Some([dy]) = self.nums::<1>() {
                        let ty = if absolute { dy } else { self.y + dy };
                        self.line_to(self.x, ty);
                    }
                }
                'c' => {
                    if let Some([a, b, c, d, e, f]) = self.nums::<6>() {
                        let (cx1, cy1, cx2, cy2, tx, ty) = if absolute {
                            (a, b, c, d, e, f)
                        } else {
                            (
                                self.x + a,
                                self.y + b,
                                self.x + c,
                                self.y + d,
                                self.x + e,
                                self.y + f,
                            )
                        };
                        self.cubic_to(cx1, cy1, cx2, cy2, tx, ty);
                    }
                }
                's' => {
                    if let Some([a, b, c, d]) = self.nums::<4>() {
                        let (rcx, rcy) = if matches!(last_cmd, 'c' | 'C' | 's' | 'S') {
                            (2.0 * self.x - self.last_cx, 2.0 * self.y - self.last_cy)
                        } else {
                            (self.x, self.y)
                        };
                        let (cx2, cy2, tx, ty) = if absolute {
                            (a, b, c, d)
                        } else {
                            (self.x + a, self.y + b, self.x + c, self.y + d)
                        };
                        self.cubic_to(rcx, rcy, cx2, cy2, tx, ty);
                    }
                }
                'a' => {
                    if let Some([rx, ry, rot, large, sweep, dx, dy]) = self.nums::<7>() {
                        let (ex, ey) = if absolute {
                            (dx, dy)
                        } else {
                            (self.x + dx, self.y + dy)
                        };
                        let points = flatten_arc(
                            self.x,
                            self.y,
                            rx,
                            ry,
                            rot,
                            large != 0.0,
                            sweep != 0.0,
                            ex,
                            ey,
                        );
                        for p in points {
                            self.current.push(Pos2::new(p.0 as f32, p.1 as f32));
                        }
                        self.x = ex;
                        self.y = ey;
                    }
                }
                'z' => self.close_subpath(),
                _ => {}
            }
            last_cmd = cmd;
        }
        if !self.current.is_empty() {
            self.subpaths.push(std::mem::take(&mut self.current));
        }
    }
}

/// Cubic flattening resolution (per bezier).
const FLATTEN_STEPS: usize = 12;

/// Flattens a cubic bezier into `steps` points (endpoints excluded).
fn flatten_cubic(
    p0: (f64, f64),
    p1: (f64, f64),
    p2: (f64, f64),
    p3: (f64, f64),
    steps: usize,
) -> Vec<(f64, f64)> {
    let mut out = Vec::with_capacity(steps);
    for step in 1..=steps {
        let t = step as f64 / steps as f64;
        let mt = 1.0 - t;
        let a = mt * mt * mt;
        let b = 3.0 * mt * mt * t;
        let c = 3.0 * mt * t * t;
        let d = t * t * t;
        out.push((
            a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0,
            a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1,
        ));
    }
    out
}

/// Flattens an SVG elliptical arc (endpoint parametrization per the SVG
/// 1.1 spec appendix) into polyline points, splitting at most half-circle
/// segments so the approximation error stays sub-pixel.
#[allow(clippy::too_many_arguments)]
fn flatten_arc(
    x1: f64,
    y1: f64,
    rx_in: f64,
    ry_in: f64,
    rotation_deg: f64,
    large_arc: bool,
    sweep: bool,
    x2: f64,
    y2: f64,
) -> Vec<(f64, f64)> {
    if (x1 - x2).abs() < 1e-9 && (y1 - y2).abs() < 1e-9 {
        return Vec::new();
    }
    let mut rx = rx_in.abs();
    let mut ry = ry_in.abs();
    if rx < 1e-9 || ry < 1e-9 {
        return vec![(x2, y2)];
    }
    let phi = rotation_deg.to_radians();
    let (sin_phi, cos_phi) = phi.sin_cos();

    let dx2 = (x1 - x2) / 2.0;
    let dy2 = (y1 - y2) / 2.0;
    let x1p = cos_phi * dx2 + sin_phi * dy2;
    let y1p = -sin_phi * dx2 + cos_phi * dy2;

    // Scale radii up when the endpoints are too far apart.
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let factor = lambda.sqrt();
        rx *= factor;
        ry *= factor;
    }

    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let numerator = rx2 * ry2 - rx2 * y1p * y1p - ry2 * x1p * x1p;
    let denominator = rx2 * y1p * y1p + ry2 * x1p * x1p;
    if denominator.abs() < 1e-12 {
        return vec![(x2, y2)];
    }
    let factor = (numerator / denominator).max(0.0).sqrt();
    let sign = if large_arc != sweep { 1.0 } else { -1.0 };
    let cxp = sign * factor * rx * y1p / ry;
    let cyp = -sign * factor * ry * x1p / rx;
    let cx = cos_phi * cxp - sin_phi * cyp + (x1 + x2) / 2.0;
    let cy = sin_phi * cxp + cos_phi * cyp + (y1 + y2) / 2.0;

    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    let theta1 = angle_of(1.0, 0.0, ux, uy);
    let mut delta = angle_of(ux, uy, vx, vy);
    if !sweep && delta > 0.0 {
        delta -= std::f64::consts::TAU;
    } else if sweep && delta < 0.0 {
        delta += std::f64::consts::TAU;
    }

    let segments = (delta.abs() / (std::f64::consts::FRAC_PI_2))
        .ceil()
        .max(1.0) as usize;
    let step = delta / segments as f64;
    let mut out = Vec::with_capacity(segments * FLATTEN_STEPS);
    let mut theta = theta1;
    for _ in 0..segments {
        let t0 = theta;
        let t1 = theta + step;
        // Each segment as a cubic with the standard kappa control handles.
        let kappa = (4.0 / 3.0) * (step / 4.0).tan();
        let p0 = arc_point(cx, cy, rx, ry, phi, t0);
        let p3 = arc_point(cx, cy, rx, ry, phi, t1);
        let d1x = rx * (-phi.sin() * p0.sin_term - phi.cos() * p0.cos_term);
        let d1y = ry * (phi.cos() * p0.sin_term - phi.sin() * p0.cos_term);
        let d3x = rx * (-phi.sin() * p3.sin_term - phi.cos() * p3.cos_term);
        let d3y = ry * (phi.cos() * p3.sin_term - phi.sin() * p3.cos_term);
        let p1 = (p0.x + kappa * d1x, p0.y + kappa * d1y);
        let p2 = (p3.x - kappa * d3x, p3.y - kappa * d3y);
        out.extend(flatten_cubic(
            (p0.x, p0.y),
            p1,
            p2,
            (p3.x, p3.y),
            FLATTEN_STEPS,
        ));
        theta = t1;
    }
    out.push((x2, y2));
    out
}

/// One point on the (rotated) ellipse, with its sin/cos terms cached for
/// the tangent computation.
struct ArcPoint {
    /// x coordinate.
    x: f64,
    /// y coordinate.
    y: f64,
    /// sin(theta) at the point.
    sin_term: f64,
    /// cos(theta) at the point.
    cos_term: f64,
}

/// Evaluates the ellipse point at parameter `theta`.
fn arc_point(cx: f64, cy: f64, rx: f64, ry: f64, phi: f64, theta: f64) -> ArcPoint {
    let (sin_theta, cos_theta) = theta.sin_cos();
    ArcPoint {
        x: cx + rx * cos_theta * phi.cos() - ry * sin_theta * phi.sin(),
        y: cy + rx * cos_theta * phi.sin() + ry * sin_theta * phi.cos(),
        sin_term: sin_theta,
        cos_term: cos_theta,
    }
}

/// Angle from vector (ux, uy) to vector (vx, vy).
fn angle_of(ux: f64, uy: f64, vx: f64, vy: f64) -> f64 {
    let dot = ux * vx + uy * vy;
    let len = (ux * ux + uy * uy).sqrt() * (vx * vx + vy * vy).sqrt();
    if len < 1e-12 {
        return 0.0;
    }
    let mut angle = (dot / len).clamp(-1.0, 1.0).acos();
    if ux * vy - uy * vx < 0.0 {
        angle = -angle;
    }
    angle
}

/// Total pixel footprint a glyph occupies (helper for layouts/tests).
pub fn icon_size_for(text_size: f32) -> f32 {
    (text_size * 1.15).round().clamp(14.0, 20.0)
}

/// Draw helper used by panels: a 16 px standard glyph (docs/UI-ARCH.md
/// section 9: 14 dense / 16 standard / 20 headers).
pub fn draw_16(painter: &egui::Painter, center: Pos2, def: &IconDef, color: Color32) {
    draw(
        painter,
        Rect::from_center_size(center, Vec2::splat(16.0)),
        def,
        color,
    );
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Every registry icon id resolves to embedded vector data, and the
    /// fallback covers unknown ids (the shell never draws an emoji).
    #[test]
    fn all_registry_icons_resolve() {
        let registry = crate::overlay::registry::PanelRegistry::embedded().unwrap();
        for panel in &registry.panels {
            assert!(
                resolve(&panel.icon).is_some(),
                "icon {} (panel {}) is not embedded",
                panel.icon,
                panel.id
            );
        }
        assert_eq!(resolve_or_dot("no-such-icon").name, "dot");
    }

    /// The path tokenizer handles compact lucide notation (sign-packed
    /// numbers, exponent notation, multiple dots).
    #[test]
    fn tokenizer_splits_compact_numbers() {
        let tokens = tokenize("M12 2v2a2 2 0 0 0-2-2H6.5.5A1e2-3");
        let nums: Vec<f64> = tokens
            .iter()
            .filter_map(|t| match t {
                Tok::Num(v) => Some(*v),
                Tok::Cmd(_) => None,
            })
            .collect();
        assert_eq!(
            nums,
            vec![12.0, 2.0, 2.0, 2.0, 2.0, 0.0, 0.0, 0.0, -2.0, -2.0, 6.5, 0.5, 100.0, -3.0]
        );
        assert_eq!(
            tokens.iter().filter(|t| matches!(t, Tok::Cmd(_))).count(),
            6
        );
    }

    /// The walker flattens a fuel-style path (lines, cubics and arcs) into
    /// subpaths with plausible geometry inside the 24-unit view box.
    #[test]
    fn path_engine_flattens_fuel_icon() {
        let def = resolve("fuel").unwrap();
        for seg in def.shapes {
            if let Glyph::Path(d) = seg {
                let subpaths = flatten_path(d, 1.0);
                assert!(!subpaths.is_empty(), "path {d:?} produced no subpaths");
                for subpath in &subpaths {
                    assert!(subpath.len() >= 2);
                    for point in subpath {
                        assert!(
                            point.x.abs() <= 30.0 && point.y.abs() <= 30.0,
                            "point {point:?} escaped the view box in {d:?}"
                        );
                    }
                }
            }
        }
    }

    /// The flag path (relative smooth cubics via `s`) and the table path
    /// (multiple movetos) both flatten into multiple subpaths.
    #[test]
    fn path_engine_handles_s_and_multi_moveto() {
        let flag = resolve("flag").unwrap();
        let d = match flag.shapes[0] {
            Glyph::Path(d) => d,
            other => panic!("flag shape 0 is {other:?}"),
        };
        let subpaths = flatten_path(d, 1.0);
        assert_eq!(subpaths.len(), 1);
        assert!(subpaths[0].len() > 12, "flag outline needs a real curve");

        let table = resolve("table-2").unwrap();
        let d = match table.shapes[0] {
            Glyph::Path(d) => d,
            other => panic!("table shape 0 is {other:?}"),
        };
        assert!(flatten_path(d, 1.0).len() >= 6, "table-2 has many movetos");
    }

    /// Arc flattening produces a full circle for a half-arc pair and stays
    /// on the ellipse radius.
    #[test]
    fn arc_flattener_traces_the_ellipse() {
        let pts = flatten_arc(12.0, 2.0, 10.0, 10.0, 0.0, true, true, 12.0, 22.0);
        assert!(pts.len() >= 48, "half circle should be densely sampled");
        for (x, y) in &pts {
            let dist = ((x - 12.0).powi(2) + (y - 12.0).powi(2)).sqrt();
            assert!(
                (dist - 10.0).abs() < 0.2,
                "point ({x},{y}) is {dist} from the center"
            );
        }
        // A zero-length arc yields no points; zero radius degrades to a line.
        assert!(flatten_arc(5.0, 5.0, 3.0, 3.0, 0.0, false, false, 5.0, 5.0).is_empty());
        assert_eq!(
            flatten_arc(5.0, 5.0, 0.0, 3.0, 0.0, false, false, 5.0, 9.0),
            vec![(5.0, 9.0)]
        );
    }

    /// Every embedded icon renders headless into an egui pass without
    /// panicking and produces visible tessellation.
    #[test]
    fn all_icons_render_headless() {
        let ctx = egui::Context::default();
        let output = ctx.run_pass(egui::RawInput::default(), |_ctx| {
            let layer = egui::LayerId::new(egui::Order::Background, egui::Id::unique("icons"));
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 200.0));
            let painter = egui::Painter::new(ctx.clone(), layer, rect);
            for (index, def) in ICONS.iter().enumerate() {
                let cell = Rect::from_min_size(
                    Pos2::new(((index % 16) * 24) as f32, ((index / 16) * 24) as f32),
                    Vec2::splat(16.0),
                );
                draw(&painter, cell, def, Color32::WHITE);
            }
            draw(&painter, rect, resolve_or_dot("bogus"), Color32::GRAY);
            draw(
                &painter,
                Rect::from_min_size(Pos2::ZERO, Vec2::ZERO),
                def_of("x"),
                Color32::WHITE,
            );
        });
        let tessellated = ctx.tessellate(output.shapes, 1.0);
        assert!(
            !tessellated.is_empty(),
            "icon pass produced no tessellation"
        );
    }

    fn def_of(name: &str) -> &'static IconDef {
        resolve_or_dot(name)
    }
}
