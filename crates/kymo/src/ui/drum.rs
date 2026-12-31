//! The kymograph drum left of the minimap: an upright cylinder seen from the front with the
//! minimap around it. Its front is the middle of the window on screen, so it turns as the
//! window moves. The annotations are drawn at their own times rather than from the minimap,
//! whose columns are much wider here and would turn events into thick bars.

use std::f32::consts::PI;

use eframe::egui::emath::GuiRounding as _;
use eframe::egui::{Color32, Mesh, Painter, Rect, Shape, TextureId, Visuals, pos2, vec2};
use kymo_core::AnnotationStore;

use crate::annotations::{self, Legend, Span};
use crate::ui::minimap::{BAND_ALPHA, texture_row, texture_rows};
use crate::ui::palette::annotation_color;
use crate::view::ViewState;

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
/// flat strip, at 1 without end. More than on a real cylinder, so it shows on one this narrow.
const SQUEEZE: f32 = 0.95;
/// How bright the surface is at the edges, where it turns away; 1 at the front.
const EDGE_LIGHT: f32 = 0.4;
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

/// How far along the surface from its front, in radii, the place `across` from the middle
/// (from -1 to 1) is.
fn along(across: f32) -> f32 {
    across / (1.0 - SQUEEZE * across * across)
}

/// The place across the drum that is `along` the surface; the inverse of [`along`].
fn across(along: f32) -> f32 {
    let across = 2.0 * along / (1.0 + (1.0 + 4.0 * SQUEEZE * along * along).sqrt());
    across.clamp(-1.0, 1.0)
}

/// How bright the surface is `across` from the middle, as a color to multiply with.
fn light(across: f32) -> Color32 {
    Color32::from_gray((255.0 * (1.0 - (1.0 - EDGE_LIGHT) * across * across)) as u8)
}

/// What is around the drum.
pub struct Shown<'a> {
    /// The minimap's texture of the signals over the whole recording.
    pub signals: Option<TextureId>,
    pub store: &'a AnnotationStore,
    pub legend: &'a Legend,
    /// The view, for its rows and the recording's length.
    pub view: &'a ViewState,
    /// The time at its front, in seconds.
    pub front: f64,
    /// The minimap's width, in points.
    pub width: f32,
}

/// Draws the drum in `rect`, the minimap's height, with `shown` around it.
/// Before the recording's start and after its end, the drum is empty.
pub fn draw(painter: &Painter, rect: Rect, shown: &Shown<'_>, visuals: &Visuals) {
    let ppp = painter.pixels_per_point();
    let mut rect = rect.round_to_pixels(ppp);
    // Below the line along the minimap's top edge, level with what the minimap shows.
    rect.min.y += 1.0 / ppp;
    let radius = rect.width() / 2.0;
    let duration = shown.view.duration();
    // Seconds along the surface in a radius.
    let per_radius = f64::from(radius * seconds_per_point(duration as f32, shown.width));
    // From edge to edge: where each strip begins, what part of the recording is there, and
    // how bright it is.
    let edges: Vec<(f32, f32, Color32)> = (0..=STEPS)
        .map(|i| {
            let across = (PI * (i as f32 / STEPS as f32 - 0.5)).sin();
            let time = shown.front + f64::from(along(across)) * per_radius;
            (
                rect.center().x + radius * across,
                (time / duration) as f32,
                light(across),
            )
        })
        .collect();
    let mut surface = Mesh::default();
    for &(x, _, light) in &edges {
        let color = visuals.extreme_bg_color * light;
        surface.colored_vertex(pos2(x, rect.top()), color);
        surface.colored_vertex(pos2(x, rect.bottom()), color);
    }
    for i in 0..STEPS as u32 {
        surface.add_triangle(2 * i, 2 * i + 1, 2 * i + 2);
        surface.add_triangle(2 * i + 1, 2 * i + 2, 2 * i + 3);
    }
    painter.add(Shape::mesh(surface));

    if let Some(texture) = shown.signals {
        let mut mesh = Mesh::with_texture(texture);
        for pair in edges.windows(2) {
            let [(x0, at0, light), (x1, at1, _)] = [pair[0], pair[1]];
            if at1 <= 0.0 || at0 >= 1.0 {
                continue;
            }
            mesh.add_rect_with_uv(
                Rect::from_x_y_ranges(x0..=x1, rect.y_range()),
                Rect::from_x_y_ranges(at0.max(0.0)..=at1.min(1.0), 0.0..=1.0),
                light,
            );
        }
        painter.add(Shape::mesh(mesh));
    }
    draw_annotations(painter, rect, per_radius, shown, visuals);
}

/// Draws the annotations on the drum in `rect`, with `per_radius` seconds along its surface in
/// a radius: events a pixel wide, longer ones as long as they are.
fn draw_annotations(
    painter: &Painter,
    rect: Rect,
    per_radius: f64,
    shown: &Shown<'_>,
    visuals: &Visuals,
) {
    let ppp = painter.pixels_per_point();
    let [width_px, height_px] = [rect.width(), rect.height()].map(|v| (v * ppp).round() as u32);
    let half = f64::from(width_px) / 2.0;
    let reach = f64::from(along(1.0)) * per_radius;
    // As on the minimap, where the rows may outnumber the pixels.
    let count = shown.view.row_count();
    let rows = texture_rows(count, height_px);
    let marks = annotations::surface_marks(
        shown.store,
        shown.legend,
        shown.front - reach..shown.front + reach,
        width_px,
        |t| half + half * f64::from(across(((t - shown.front) / per_radius) as f32)),
        |c| Some(texture_row(shown.view.row_of(c)?, count, rows)),
    );
    let mut mesh = Mesh::default();
    let bands = marks.bands.iter().map(|m| (m, BAND_ALPHA));
    for (mark, alpha) in bands.chain(marks.lines.iter().map(|m| (m, 1.0))) {
        let color = annotation_color(mark.color, visuals).gamma_multiply(alpha);
        let y_range = match mark.span {
            Span::All => rect.top()..=rect.bottom(),
            Span::Row(row) => {
                let y = |row: usize| rect.top() + rect.height() * row as f32 / rows as f32;
                y(row)..=y(row + 1)
            }
        };
        for column in mark.columns.clone() {
            let x = |column: u32| rect.left() + column as f32 / ppp;
            let across = (f64::from(column) + 0.5) / half - 1.0;
            mesh.add_colored_rect(
                Rect::from_x_y_ranges(x(column)..=x(column + 1), y_range.clone()),
                color * light(across as f32),
            );
        }
    }
    painter.add(Shape::mesh(mesh));
}
