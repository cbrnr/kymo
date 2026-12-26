//! The kymograph drum in the corner below the channel names: an upright cylinder with a
//! trace around it, which turns as the traces move.

use std::f32::consts::{PI, TAU};
use std::ops::Range;

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, Visuals, pos2, vec2};

/// The drum's height, in points, and its width: as wide as the names column allows.
const HEIGHT: f32 = 26.0;
const NARROWEST: f32 = 18.0;
const WIDEST: f32 = 42.0;
/// The least room to the axis' first label, right of it.
const GAP: f32 = 6.0;
/// The height it is centered in, from the corner's top; the minimap can make that taller.
const CORNER_HEIGHT: f32 = 46.0;
/// Half the height of the ellipse its top looks like.
const TILT: f32 = 3.5;
/// The fastest it turns, in points of its surface per second: beyond, the trace on it would
/// flicker instead of moving.
const FASTEST: f32 = 360.0;
/// Points of its outline and its trace, per half turn.
const STEPS: usize = 48;
/// The trace's farthest from the middle of the drum's side, as a share of the side's height.
const REACH: f32 = 0.36;

/// Where the drum is in `corner`, below the channel names, which start `padding` from its
/// left edge, as the drum does; `None` where that is too small.
pub fn place(corner: Rect, padding: f32) -> Option<Rect> {
    let height = corner.height().min(CORNER_HEIGHT);
    let width = (corner.width() - padding - GAP).min(WIDEST);
    if width < NARROWEST || height < HEIGHT {
        return None;
    }
    let top = corner.top() + (height - HEIGHT) / 2.0;
    let left = corner.left() + padding;
    Some(Rect::from_min_size(pos2(left, top), vec2(width, HEIGHT)))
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
        let radius = rect.width() / 2.0;
        let middle = rect.center().x;
        let (top, bottom) = (rect.top() + TILT, rect.bottom() - TILT);
        // Points at `angle` from the front, on the circle at `y`.
        let at = |angle: f32, y: f32| pos2(middle + radius * angle.sin(), y + TILT * angle.cos());
        let front = |y: f32| (0..=STEPS).map(move |i| at(PI * (i as f32 / STEPS as f32 - 0.5), y));

        let edge = Stroke::new(1.0, visuals.weak_text_color());
        let paper = visuals.extreme_bg_color;
        let mut side: Vec<Pos2> = front(bottom).collect();
        side.extend([at(PI / 2.0, top), at(-PI / 2.0, top)]);
        painter.add(Shape::convex_polygon(side, paper, edge));

        let accent = trace_color(visuals);
        let height = (bottom - top) * REACH;
        let points: Vec<(Pos2, Color32)> = (0..=2 * STEPS)
            .map(|i| {
                let angle = PI * (i as f32 / (2 * STEPS) as f32 - 0.5);
                let turn = angle + self.turned;
                let point = at(angle, (top + bottom) / 2.0 - height * trace(turn));
                // Fading where the side turns away.
                (point, accent.gamma_multiply(angle.cos().sqrt().max(0.15)))
            })
            .collect();
        for pair in points.windows(2) {
            painter.line_segment([pair[0].0, pair[1].0], Stroke::new(1.25, pair[0].1));
        }

        let cap: Vec<Pos2> = (0..2 * STEPS)
            .map(|i| at(TAU * i as f32 / (2 * STEPS) as f32, top))
            .collect();
        painter.add(Shape::convex_polygon(
            cap,
            paper.lerp_to_gamma(visuals.weak_text_color(), 0.3),
            edge,
        ));
    }
}

/// The trace around the drum, from -1 to 1, at `angle` around it: a fixed drawing, not the
/// recording's signal. A slow rhythm with a burst on it, the same after a full turn.
fn trace(angle: f32) -> f32 {
    let burst = (-(angle.sin() / 0.3).powi(2)).exp() * f32::from(angle.cos() > 0.0);
    let slow = 0.3 * (3.0 * angle).sin() + 0.15 * (7.0 * angle + 1.0).sin();
    (slow + 0.8 * burst * (19.0 * angle).sin()).clamp(-1.0, 1.0)
}

/// The icon's purple, light enough for a dark theme.
fn trace_color(visuals: &Visuals) -> Color32 {
    if visuals.dark_mode {
        Color32::from_rgb(0xB3, 0xAA, 0xFF)
    } else {
        Color32::from_rgb(0x46, 0x36, 0xD6)
    }
}
