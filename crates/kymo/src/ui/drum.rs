//! The kymograph drum left of the minimap: an upright cylinder seen from the front with the
//! minimap around it. Its front is the middle of the window on screen, so it turns as the
//! window moves.

use std::f32::consts::PI;

use eframe::egui::emath::GuiRounding as _;
use eframe::egui::{Color32, Mesh, Painter, Rect, Shape, Stroke, TextureId, Visuals, pos2, vec2};

/// The drum's width, in points: narrower where the names column is.
const WIDTH: f32 = 22.0;
const NARROWEST: f32 = 16.0;
/// The least room between it and the minimap.
const GAP: f32 = 6.0;
/// How fast the drum's front turns while the recording plays in real time, in points per
/// second, whatever the recording's length: so much wider than in the minimap the recording is
/// around it, within [`MAGNIFIED`].
const SPEED: f32 = 4.0;
/// The least and the most that the recording is wider there than in the minimap: beyond, too
/// few of the minimap's columns would be in view.
const MAGNIFIED: (f32, f32) = (1.0, 12.0);
/// How strongly the surface is squeezed together towards the edges: at 0 not at all, as on a
/// flat strip. More than on a real cylinder, so it shows on one this narrow.
const CURVE: f32 = 1.0;
/// How bright the surface is at the edges, where it turns away; 1 at the front.
const EDGE_LIGHT: f32 = 0.4;
/// Half the size of the play and pause symbols, in points.
const SYMBOL: f32 = 5.0;
/// Seconds in which a drum let go while turning slows down to about a third.
const SLOWS: f32 = 0.5;
/// The slowest it still turns by itself, in points per second.
const RESTS: f32 = 8.0;
/// Strips the surface is drawn in.
const STEPS: usize = 48;

/// Where the drum is beside `minimap`, `padding` from `left`, the left edge of the channel
/// names, as those are; `None` where they leave too little room.
pub fn place(minimap: Rect, left: f32, padding: f32) -> Option<Rect> {
    let width = (minimap.left() - left - padding - GAP).min(WIDTH);
    (width >= NARROWEST).then(|| {
        let left_top = pos2(left + padding, minimap.top());
        Rect::from_min_size(left_top, vec2(width, minimap.height()))
    })
}

/// How much wider than in the minimap, `width` points wide, a recording `duration` seconds
/// long is at the drum's front.
fn magnified(duration: f32, width: f32) -> f32 {
    (SPEED * duration / width).clamp(MAGNIFIED.0, MAGNIFIED.1)
}

/// The seconds of a recording `duration` seconds long in a point at the drum's front, beside a
/// minimap `width` points wide.
pub fn seconds_per_point(duration: f32, width: f32) -> f32 {
    duration / (width * magnified(duration, width))
}

/// The drum turning on by itself after it was let go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coast {
    /// In points of its front per second, positive to the right.
    speed: f32,
}

impl Coast {
    /// Let go at `speed` points per second; `None` if that is too slow to turn on.
    pub fn new(speed: f32) -> Option<Coast> {
        (speed.is_finite() && speed.abs() > RESTS).then_some(Coast { speed })
    }

    /// How many points it turns in the next `seconds`, and how it goes on, if it does.
    pub fn advance(self, seconds: f32) -> (f32, Option<Coast>) {
        let left = (-seconds / SLOWS).exp();
        let turned = self.speed * SLOWS * (1.0 - left);
        (turned, Coast::new(self.speed * left))
    }
}

/// Draws the drum in `rect`, with `textures` over each other around it, each the whole
/// recording, `duration` seconds long and `width` points wide in the minimap, and the
/// recording's `front` (from 0 to 1) at its front.
/// Before the recording's start and after its end, the drum is empty.
pub fn draw(
    painter: &Painter,
    rect: Rect,
    textures: impl Iterator<Item = TextureId>,
    front: f32,
    (duration, width): (f32, f32),
    visuals: &Visuals,
) {
    let rect = rect.round_to_pixels(painter.pixels_per_point());
    let radius = rect.width() / 2.0;
    let magnified = magnified(duration, width);
    // From edge to edge: where each strip begins, what part of the recording is there, and
    // how bright it is.
    let edges: Vec<(f32, f32, f32)> = (0..=STEPS)
        .map(|i| {
            let angle = PI * (i as f32 / STEPS as f32 - 0.5);
            // From the middle, from -1 to 1; short of the edge, where there is no end to it.
            let across = angle.sin();
            let along = radius * across / (1.0 - 0.95 * across * across).powf(CURVE);
            (
                rect.center().x + radius * across,
                front + along / (width * magnified),
                1.0 - (1.0 - EDGE_LIGHT) * across * across,
            )
        })
        .collect();
    let paper = visuals.extreme_bg_color;
    let mut surface = Mesh::default();
    for &(x, _, light) in &edges {
        let color = Color32::from_rgb(
            (f32::from(paper.r()) * light) as u8,
            (f32::from(paper.g()) * light) as u8,
            (f32::from(paper.b()) * light) as u8,
        );
        surface.colored_vertex(pos2(x, rect.top()), color);
        surface.colored_vertex(pos2(x, rect.bottom()), color);
    }
    for i in 0..STEPS as u32 {
        surface.add_triangle(2 * i, 2 * i + 1, 2 * i + 2);
        surface.add_triangle(2 * i + 1, 2 * i + 2, 2 * i + 3);
    }
    painter.add(Shape::mesh(surface));

    for texture in textures {
        let mut mesh = Mesh::with_texture(texture);
        for pair in edges.windows(2) {
            let [(x0, at0, light), (x1, at1, _)] = [pair[0], pair[1]];
            if at1 <= 0.0 || at0 >= 1.0 {
                continue;
            }
            let light = Color32::from_gray((255.0 * light) as u8);
            mesh.add_rect_with_uv(
                Rect::from_x_y_ranges(x0..=x1, rect.y_range()),
                Rect::from_x_y_ranges(at0.max(0.0)..=at1.min(1.0), 0.0..=1.0),
                light,
            );
        }
        painter.add(Shape::mesh(mesh));
    }
}

/// Draws what a click on the drum in `rect` does over it: pause while `playing`, else play.
pub fn draw_symbol(painter: &Painter, rect: Rect, playing: bool) {
    let center = rect.center();
    painter.circle_filled(center, SYMBOL + 3.0, Color32::from_black_alpha(170));
    if playing {
        for side in [-1.0, 1.0] {
            let bar = Rect::from_center_size(
                center + vec2(side * 0.45 * SYMBOL, 0.0),
                vec2(0.45 * SYMBOL, 1.5 * SYMBOL),
            );
            painter.rect_filled(bar, 0.5, Color32::WHITE);
        }
    } else {
        // Around its center of mass, so it looks centered.
        let points = [(-0.45, -0.8), (0.9, 0.0), (-0.45, 0.8)];
        let points = points.map(|(x, y)| center + SYMBOL * vec2(x, y));
        painter.add(Shape::convex_polygon(
            points.to_vec(),
            Color32::WHITE,
            Stroke::NONE,
        ));
    }
}
