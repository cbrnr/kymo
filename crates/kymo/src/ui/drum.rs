//! The kymograph drum in the corner below the channel names: an upright cylinder seen from
//! the front, with traces around it, which turns as the traces of the recording move.

use std::f32::consts::{PI, TAU};
use std::ops::Range;

use eframe::egui::emath::GuiRounding as _;
use eframe::egui::{Color32, Mesh, Painter, Rect, Shape, Stroke, StrokeKind, Visuals, pos2, vec2};

/// The drum's width, in points: narrower where the names column is.
const WIDTH: f32 = 22.0;
const NARROWEST: f32 = 16.0;
/// The least height it is drawn at.
const LOWEST: f32 = 20.0;
/// The least room right of it, to the axis' first label.
const GAP: f32 = 6.0;
/// The room above it, below the channel names.
const ABOVE: f32 = 4.0;
/// The fastest it turns, in points of its surface per second: beyond, the traces on it would
/// flicker instead of moving.
const FASTEST: f32 = 300.0;
/// The height a trace on it has at least, in points: a higher drum has more of them.
const TRACE_HEIGHT: f32 = 20.0;
/// Pieces the half turn in view is drawn in.
const STEPS: usize = 64;
/// How much darker (lighter in a dark theme) the surface is at the edges, where it turns
/// away, from 0 to 1.
const SHADE: f32 = 0.7;

/// Where the drum is in `corner`, below the channel names, which start `padding` from its
/// left edge, as the drum does: down to the corner's bottom, so it grows with the minimap.
/// `None` where that is too small.
pub fn place(corner: Rect, padding: f32) -> Option<Rect> {
    let height = corner.height() - ABOVE;
    let width = (corner.width() - padding - GAP).min(WIDTH);
    if width < NARROWEST || height < LOWEST {
        return None;
    }
    let left_top = corner.left_top() + vec2(padding, ABOVE);
    Some(Rect::from_min_size(left_top, vec2(width, height)))
}

/// How far the drum has turned, and the window it last followed.
#[derive(Clone, Debug, Default)]
pub struct Drum {
    /// The angle, in radians, within one turn.
    turned: f32,
    window: Option<Range<f64>>,
}

impl Drum {
    /// The angle it has turned by, in radians, within one turn.
    pub fn turned(&self) -> f32 {
        self.turned
    }

    /// Turns the drum, `radius` points wide from its middle, as far as the traces moved since
    /// the last frame, `seconds` ago, now that they show `window` on `width` points. A zoom
    /// doesn't turn it.
    pub fn follow(&mut self, window: Range<f64>, width: f32, seconds: f32, radius: f32) {
        let span = window.end - window.start;
        if let Some(last) = &self.window
            && span > 0.0
            && ((last.end - last.start) / span - 1.0).abs() < 1e-6
        {
            let moved = ((window.start - last.start) / span) as f32 * width;
            let most = FASTEST * seconds;
            self.turned = (self.turned + moved.clamp(-most, most) / radius).rem_euclid(TAU);
        }
        self.window = Some(window);
    }

    /// Draws the drum in `rect`, as [`place`] gives it.
    pub fn draw(&self, painter: &Painter, rect: Rect, visuals: &Visuals) {
        let rect = rect.round_to_pixels(painter.pixels_per_point());
        let radius = rect.width() / 2.0;
        // The half turn in view, from edge to edge: evenly spaced angles, which the view from
        // the front brings closer together towards the edges.
        let angles = (0..=STEPS).map(|i| PI * (i as f32 / STEPS as f32 - 0.5));
        let columns: Vec<(f32, f32)> = angles
            .map(|angle| (angle, rect.center().x + radius * angle.sin()))
            .collect();

        let paper = visuals.extreme_bg_color;
        let mut surface = Mesh::default();
        for &(angle, x) in &columns {
            let shade = SHADE * (1.0 - angle.cos());
            let color = paper.lerp_to_gamma(visuals.weak_text_color(), shade);
            let next = surface.vertices.len() as u32;
            surface.colored_vertex(pos2(x, rect.top()), color);
            surface.colored_vertex(pos2(x, rect.bottom()), color);
            if next > 0 {
                surface.add_triangle(next - 2, next - 1, next);
                surface.add_triangle(next - 1, next, next + 1);
            }
        }
        painter.add(Shape::mesh(surface));

        let inside = painter.with_clip_rect(rect.shrink(1.0).intersect(painter.clip_rect()));
        let traces = (rect.height() / TRACE_HEIGHT).floor().max(1.0);
        let row = rect.height() / traces;
        let accent = trace_color(visuals);
        for i in 0..traces as usize {
            let middle = rect.top() + (i as f32 + 0.5) * row;
            let point = |&(angle, x): &(f32, f32)| {
                pos2(x, middle - 0.4 * row * trace(angle + self.turned, i))
            };
            for pair in columns.windows(2) {
                // Fading where the surface turns away.
                let color = accent.gamma_multiply(0.25 + 0.75 * pair[0].0.cos());
                let ends = [point(&pair[0]), point(&pair[1])];
                inside.line_segment(ends, Stroke::new(1.25, color));
            }
        }
        let edge = Stroke::new(1.0, visuals.weak_text_color().gamma_multiply(0.6));
        painter.rect_stroke(rect, 2.0, edge, StrokeKind::Inside);
    }
}

/// The `row`th trace around the drum, from -1 to 1, at `angle` around it: a fixed drawing,
/// not the recording's signal. A slow rhythm with two bursts, the same after a full turn.
fn trace(angle: f32, row: usize) -> f32 {
    let shift = 0.9 * row as f32;
    let angle = angle + shift;
    let burst = (-(angle.sin() / 0.45).powi(2)).exp();
    let slow = 0.25 * (2.0 * angle + shift).sin() + 0.15 * (5.0 * angle).sin();
    (slow + 0.75 * burst * (11.0 * angle).sin()).clamp(-1.0, 1.0)
}

/// The icon's purple, light enough for a dark theme.
fn trace_color(visuals: &Visuals) -> Color32 {
    if visuals.dark_mode {
        Color32::from_rgb(0xB3, 0xAA, 0xFF)
    } else {
        Color32::from_rgb(0x46, 0x36, 0xD6)
    }
}
