//! Dotted grid lines: one physical pixel on, two off, on whole pixels, so dots stay crisp
//! and evenly spaced at any zoom and pixel density. Dots are counted from the area's
//! top-left pixel, so the dots of parallel lines line up.
//!
//! Each line is one quad of a texture three texels long, one opaque and two clear, repeated
//! along it and sampled at the nearest texel ([`texture`]): four vertices a line however
//! long, rather than a quad a dot.

use eframe::egui::{
    Color32, ColorImage, Context, Mesh, Rangef, Rect, Shape, TextureFilter, TextureHandle,
    TextureId, TextureOptions, TextureWrapMode, epaint::Vertex, pos2,
};

/// Physical pixels from one dot to the next.
pub const PERIOD: i32 = 3;

/// The dot pattern, one period of it: a white texel, then clear ones, to be tinted by the
/// line's color.
pub fn texture(ctx: &Context) -> TextureHandle {
    let mut pixels = vec![Color32::TRANSPARENT; PERIOD as usize];
    pixels[0] = Color32::WHITE;
    let image = ColorImage::new([PERIOD as usize, 1], pixels);
    let options = TextureOptions {
        magnification: TextureFilter::Nearest,
        minification: TextureFilter::Nearest,
        wrap_mode: TextureWrapMode::Repeat,
        mipmap_mode: None,
    };
    ctx.load_texture("kymo-dots", image, options)
}

/// The dotted lines of one area, as they are added.
pub struct Dots {
    mesh: Mesh,
    ppp: f32,
    /// The area's top-left pixel, where counting starts.
    origin: (i32, i32),
}

impl Dots {
    /// Dotted lines in `area`, at `ppp` physical pixels per point, with the pattern
    /// `texture` (see [`texture`]).
    pub fn new(area: Rect, ppp: f32, texture: TextureId) -> Dots {
        Dots {
            mesh: Mesh::with_texture(texture),
            ppp,
            origin: (
                (area.left() * ppp).round() as i32,
                (area.top() * ppp).round() as i32,
            ),
        }
    }

    /// A vertical line in the pixel column nearest `x` (points), over the pixels whose top
    /// edge lies in `y`.
    pub fn vline(&mut self, x: f32, y: Rangef, color: Color32) {
        let column = (x * self.ppp).round() as i32;
        let (first, end) = self.span(y);
        if first < end {
            let u = |row: i32| (row - self.origin.1) as f32 / PERIOD as f32;
            let corners = [
                (column, first, u(first)),
                (column + 1, first, u(first)),
                (column + 1, end, u(end)),
                (column, end, u(end)),
            ];
            self.quad(corners, color);
        }
    }

    /// A horizontal line in the pixel row nearest `y` (points), over the pixels whose left
    /// edge lies in `x`.
    pub fn hline(&mut self, y: f32, x: Rangef, color: Color32) {
        let row = (y * self.ppp).round() as i32;
        let (first, end) = self.span(x);
        if first < end {
            let u = |column: i32| (column - self.origin.0) as f32 / PERIOD as f32;
            let corners = [
                (first, row, u(first)),
                (end, row, u(end)),
                (end, row + 1, u(end)),
                (first, row + 1, u(first)),
            ];
            self.quad(corners, color);
        }
    }

    /// The first pixel and the one past the last of `span` (points).
    fn span(&self, span: Rangef) -> (i32, i32) {
        (
            (span.min * self.ppp).round() as i32,
            (span.max * self.ppp).round() as i32,
        )
    }

    /// A quad of the corners (column, row, u) in pixels, clockwise.
    fn quad(&mut self, corners: [(i32, i32, f32); 4], color: Color32) {
        let base = self.mesh.vertices.len() as u32;
        for (column, row, u) in corners {
            self.mesh.vertices.push(Vertex {
                pos: pos2(column as f32, row as f32) / self.ppp,
                uv: pos2(u, 0.5),
                color,
            });
        }
        self.mesh
            .indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    /// The pixels (column, row) that show a dot, as the GPU samples the quads: the texel
    /// nearest each pixel's center.
    pub fn pixels(&self) -> Vec<(i32, i32)> {
        let mut lit = Vec::new();
        for quad in self.mesh.vertices.chunks(4) {
            let px = |v: &Vertex| (v.pos * self.ppp).round();
            let (a, c) = (px(&quad[0]), px(&quad[2]));
            let (columns, rows) = (a.x as i32..c.x as i32, a.y as i32..c.y as i32);
            let vertical = columns.len() == 1;
            let (along, from, to) = if vertical {
                (rows.clone(), a.y, c.y)
            } else {
                (columns.clone(), a.x, c.x)
            };
            let (u0, u1) = (quad[0].uv.x, quad[2].uv.x);
            for p in along {
                let center = p as f32 + 0.5;
                let u = u0 + (u1 - u0) * (center - from) / (to - from);
                if ((u * PERIOD as f32).floor() as i32).rem_euclid(PERIOD) == 0 {
                    lit.push(if vertical {
                        (columns.start, p)
                    } else {
                        (p, rows.start)
                    });
                }
            }
        }
        lit
    }

    pub fn into_shape(self) -> Shape {
        Shape::mesh(self.mesh)
    }
}

/// The pixels of a line over `span` (points) that hold a dot: those whose top or left edge
/// lies in it, every [`PERIOD`]th counted from `origin`.
pub fn pixels(origin: i32, span: Rangef, ppp: f32) -> impl Iterator<Item = i32> {
    let first = (span.min * ppp).round() as i32;
    let end = (span.max * ppp).round() as i32;
    let first = first + (origin - first).rem_euclid(PERIOD);
    (first..end).step_by(PERIOD as usize)
}
