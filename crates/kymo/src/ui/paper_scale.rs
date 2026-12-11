//! The Paper Scale window, opened from Settings: the paper speed, and the screen's width
//! in millimeters with a ruler and a card's outline drawn at the size it gives, to hold
//! real ones against.

use eframe::egui::{self, Align2, CornerRadius, CursorIcon, FontId, Pos2, Rect, Sense, Stroke, Ui};
use eframe::egui::{pos2, vec2};

use crate::display::{Calibrations, Monitor, Source, density};
use crate::settings::PAPER_SPEED;
use crate::ui::push_button::PushButton;
use crate::ui::stepper::stepper;
use crate::ui::{Overlay, OverlayWindow, window_title};

/// The ruler's length in millimeters.
pub const RULER_MM: f64 = 100.0;

/// An ID-1 card's size (a credit card's) in millimeters, and its corners' radius.
pub const CARD_MM: [f64; 2] = [85.6, 53.98];
const CARD_RADIUS_MM: f64 = 3.18;

/// How far the ruler goes on beyond its 0 and 10, in millimeters, for their numbers.
const RULER_MARGIN_MM: f64 = 3.0;

/// What the Screen Width row's button is labeled.
pub const RESET: &str = "Reset";

/// The Paper Scale window's title, and the Settings row that opens it.
pub const PAPER_SCALE: &str = "Paper Scale";

/// What the Sensitivity row's button is labeled.
pub const CHANNEL_TYPES_BUTTON: &str = "Channel Types\u{2026}";

/// Where an ID-1 card's magnetic stripe lies, from its top edge, in millimeters (ISO/IEC
/// 7811).
const STRIPE_MM: [f64; 2] = [5.54, 15.82];

/// The monitor the window is on, its calibrations and the system's scale, for the Screen
/// row and the ruler.
pub struct Screen<'a> {
    pub monitor: &'a Monitor,
    pub calibrations: &'a mut Calibrations,
    pub native_pixels_per_point: f32,
}

impl Screen<'_> {
    fn density(&self) -> crate::display::Density {
        density(
            self.monitor,
            self.calibrations,
            self.native_pixels_per_point,
        )
    }

    /// The monitor's width in millimeters, as calibrated, reported or nominal.
    pub fn width_mm(&self) -> f64 {
        f64::from(self.monitor.pixels[0]) / self.density().pixels_per_mm
    }

    /// The widths a calibration may give: those of a plausible density.
    fn widths(&self) -> std::ops::RangeInclusive<f64> {
        let px = f64::from(self.monitor.pixels[0]);
        (px / 25.0).round()..=(px / 1.5).round()
    }

    fn calibrate(&mut self, width_mm: f64) {
        let range = self.widths();
        let width = width_mm.clamp(*range.start(), *range.end());
        self.calibrations.set(&self.monitor.key, width);
    }
}

/// A tick of the ruler: at a centimeter (with its number), at a half, or at a millimeter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tick {
    Centimeter(u32),
    Half,
    Millimeter,
}

impl Tick {
    /// Its length in millimeters.
    pub fn length_mm(self) -> f64 {
        match self {
            Tick::Centimeter(_) => 5.0,
            Tick::Half => 3.5,
            Tick::Millimeter => 2.0,
        }
    }
}

/// The ruler's ticks, by their millimeters from its zero.
pub fn ruler_ticks() -> Vec<(f64, Tick)> {
    (0..=RULER_MM as u32)
        .map(|mm| {
            let tick = match mm % 10 {
                0 => Tick::Centimeter(mm / 10),
                5 => Tick::Half,
                _ => Tick::Millimeter,
            };
            (f64::from(mm), tick)
        })
        .collect()
}

/// The width in millimeters of a monitor `pixels_width` pixels wide, on which a length
/// `length_mm` long is `points` egui points long at egui's `pixels_per_point`.
pub fn width_from_length(
    pixels_width: u32,
    length_mm: f64,
    points: f64,
    pixels_per_point: f32,
) -> f64 {
    let points_per_mm = points / length_mm;
    f64::from(pixels_width) / (points_per_mm * f64::from(pixels_per_point))
}

/// The screen's width in whole millimeters, as a ruler reads it, as a field named by
/// `label`; a change calibrates the screen.
fn width_field(ui: &mut Ui, screen: &mut Screen, label: egui::Id) {
    let mut width = screen.width_mm().round();
    let field =
        stepper(ui, &mut width, screen.widths(), 1.0, "mm", "Screen Width").labelled_by(label);
    if field.changed() {
        screen.calibrate(width);
    }
}

/// A button that drops the screen's calibration, enabled while it has one.
fn reset_button(ui: &mut Ui, screen: &mut Screen) {
    let calibrated = screen.density().source == Source::Calibrated;
    if ui.add_enabled(calibrated, PushButton::new(RESET)).clicked() {
        screen.calibrations.set(&screen.monitor.key, f64::NAN);
    }
}

/// Where the screen's width comes from, as a hint.
fn source_hint(screen: &Screen) -> &'static str {
    match screen.density().source {
        Source::Calibrated => "This screen's width is calibrated.",
        Source::Reported => "This screen's width is what the system reports.",
        Source::Nominal => "This screen's width is a guess (96 pixels per inch).",
    }
}

/// The Paper Scale window, while `open`, in a grid as Settings: the paper speed, a button
/// that opens the Channel Types window (`channel_types`), where each type's sensitivity is
/// set, and the screen's width as a field with a Reset button and where it comes from.
/// Below them a ruler and a card's outline at the size the width gives; dragging either
/// calibrates the screen. Without a known screen (`None`), the width row says so.
/// Returns whether the paper speed changed; the caller applies it at once.
pub fn paper_scale_window(
    ctx: &egui::Context,
    open: &mut bool,
    paper_speed: &mut f64,
    channel_types: &mut bool,
    mut screen: Option<Screen>,
) -> bool {
    let before = *paper_speed;
    Overlay::PaperScale.center_on_open(ctx, *open);
    egui::Window::new(window_title(ctx, Overlay::PaperScale, PAPER_SCALE))
        .resizable(false)
        .show_overlay(ctx, Overlay::PaperScale, open, |ui| {
            egui::Grid::new("paper scale")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    let label = ui.label("Paper Speed");
                    stepper(ui, paper_speed, PAPER_SPEED, 1.0, "mm/s", "Paper Speed")
                        .labelled_by(label.id);
                    ui.end_row();
                    hint(
                        ui,
                        "Where Paper Scale starts and Default Window returns to.",
                    );
                    let label = ui.label("Sensitivity");
                    // In a row of its own, as the width's buttons: alone in the grid's cell
                    // the button would get more room above and below.
                    ui.horizontal(|ui| {
                        if ui
                            .add(PushButton::new(CHANNEL_TYPES_BUTTON))
                            .labelled_by(label.id)
                            .clicked()
                        {
                            *channel_types = true;
                        }
                    });
                    ui.end_row();
                    hint(ui, "Each channel type has its own. EEG starts at 7 µV/mm.");
                    let label = ui.label("Screen Width");
                    match &mut screen {
                        Some(screen) => {
                            ui.horizontal(|ui| {
                                width_field(ui, screen, label.id);
                                reset_button(ui, screen);
                            });
                            ui.end_row();
                            hint(ui, source_hint(screen));
                        }
                        None => {
                            ui.label("The screen's size isn't known.");
                            ui.end_row();
                        }
                    }
                });
            let Some(mut screen) = screen else {
                return;
            };
            ui.add_space(12.0);
            ui.add(super::hint(
                "Hold a real ruler or card against the screen and drag the one here to match.",
            ));
            ui.add_space(8.0);
            ruler(ui, &mut screen);
        });
    *paper_speed = paper_speed.clamp(*PAPER_SPEED.start(), *PAPER_SPEED.end());
    *paper_speed != before
}

/// A hint below a row of the window's grid, in the value's column.
fn hint(ui: &mut Ui, text: &str) {
    ui.label("");
    ui.add(super::hint(text));
    ui.end_row();
}

/// A 10 cm ruler and a card's outline at the size the screen's width gives, from the left
/// of the space left in `ui`. Dragging either scales it from its start so that the point
/// grabbed follows the pointer, calibrating the screen.
fn ruler(ui: &mut Ui, screen: &mut Screen) {
    let ppp = ui.ctx().pixels_per_point();
    let per_mm = (screen.density().points_per_mm(ppp)) as f32;
    let mm = |x: f64| x as f32 * per_mm;
    let ruler_height = mm(12.0);
    let gap = mm(6.0);
    // The ruler goes on as far beyond its 0 as beyond its 10, for their numbers.
    let margin = mm(RULER_MARGIN_MM);
    let size = vec2(
        mm(RULER_MM) + 2.0 * margin + 1.0,
        ruler_height + gap + mm(CARD_MM[1]) + 1.0,
    );
    // Dragged only, never focused: the width's field above is how the keyboard sets it.
    let (rect, response) = ui.allocate_exact_size(size, Sense::DRAG);
    // The ruler's and the card's left edges on the left border, on a pixel; the ruler's 0
    // a margin in.
    let edge = rect.left().round() + 0.5;
    let left = edge + margin;
    let ruler_rect = Rect::from_min_size(
        pos2(edge, rect.top()),
        vec2(mm(RULER_MM) + 2.0 * margin, ruler_height),
    );
    let card_rect = Rect::from_min_size(
        pos2(edge, ruler_rect.bottom() + gap),
        vec2(mm(CARD_MM[0]), mm(CARD_MM[1])),
    );

    // Dragging either scales it from its start (the ruler's 0, the card's left edge): the
    // point grabbed follows the pointer, so any tick or the card's edge can be matched.
    // Grabs within 10 mm of the start, where a small move would scale it a lot, are ignored.
    let which = |pos: Pos2| {
        if pos.y <= ruler_rect.bottom() + gap / 2.0 {
            (RULER_MM, left)
        } else {
            (CARD_MM[0], edge)
        }
    };
    let over = |pos: Pos2| ruler_rect.contains(pos) || card_rect.contains(pos);
    let grab_id = response.id.with("grab");
    if response.drag_started()
        && let Some(origin) = ui.input(|i| i.pointer.press_origin())
    {
        let (length, start) = which(origin);
        let at_mm = f64::from((origin.x - start) / per_mm);
        let grab = (over(origin) && at_mm >= 10.0).then_some((length, at_mm));
        ui.data_mut(|d| d.insert_temp(grab_id, grab));
    }
    let grab = if response.dragged() {
        ui.data(|d| d.get_temp::<Option<(f64, f64)>>(grab_id))
            .flatten()
    } else {
        None
    };
    // The one under the pointer, or being dragged, is outlined in the accent color.
    let mut hot = grab.map(|(length, _)| length);
    if let Some((length, at_mm)) = grab
        && let Some(pos) = response.interact_pointer_pos()
    {
        let start = if length == RULER_MM { left } else { edge };
        let points = f64::from(pos.x - start).max(1.0);
        screen.calibrate(width_from_length(
            screen.monitor.pixels[0],
            at_mm,
            points,
            ppp,
        ));
    }
    if hot.is_none()
        && response.hovered()
        && let Some(pos) = response.hover_pos()
        && over(pos)
    {
        hot = Some(which(pos).0);
    }
    if hot.is_some() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
    }

    let painter = ui.painter_at(rect.expand(1.0));
    let visuals = ui.visuals();
    let stroke = Stroke::new(1.0, visuals.text_color());
    let weak = Stroke::new(1.0, visuals.weak_text_color());
    let accent = Stroke::new(1.5, visuals.selection.stroke.color);
    painter.rect_stroke(
        ruler_rect,
        CornerRadius::same(2),
        if hot == Some(RULER_MM) { accent } else { weak },
        egui::StrokeKind::Middle,
    );
    let font = FontId::proportional((mm(3.0)).clamp(8.0, 14.0));
    for (at, tick) in ruler_ticks() {
        let x = ((left + mm(at)) * ppp).round() / ppp + 0.5 / ppp;
        let top = ruler_rect.top();
        painter.vline(x, top..=top + mm(tick.length_mm()), stroke);
        let Tick::Centimeter(cm) = tick else {
            continue;
        };
        let y = top + mm(tick.length_mm()) + 1.0;
        if cm == 0 {
            // The 0 under its tick, as the other numbers, with the unit after it.
            let zero = painter.text(
                pos2(x, y),
                Align2::CENTER_TOP,
                "0",
                font.clone(),
                visuals.text_color(),
            );
            painter.text(
                pos2(zero.right() + 3.0, y),
                Align2::LEFT_TOP,
                "cm",
                font.clone(),
                visuals.weak_text_color(),
            );
        } else {
            painter.text(
                pos2(x, y),
                Align2::CENTER_TOP,
                cm.to_string(),
                font.clone(),
                visuals.text_color(),
            );
        }
    }
    let radius = mm(CARD_RADIUS_MM).clamp(0.0, 255.0) as u8;
    // The magnetic stripe, faintly, as on a card's back.
    let stripe = Rect::from_x_y_ranges(
        card_rect.x_range(),
        card_rect.top() + mm(STRIPE_MM[0])..=card_rect.top() + mm(STRIPE_MM[1]),
    );
    painter.rect_filled(
        stripe.shrink2(vec2(0.5, 0.0)),
        0.0,
        visuals.weak_text_color().gamma_multiply(0.12),
    );
    painter.rect_stroke(
        card_rect,
        CornerRadius::same(radius),
        if hot == Some(CARD_MM[0]) {
            accent
        } else {
            stroke
        },
        egui::StrokeKind::Middle,
    );
    painter.text(
        card_rect.center(),
        Align2::CENTER_CENTER,
        "Credit Card",
        font,
        visuals.weak_text_color(),
    );
}
