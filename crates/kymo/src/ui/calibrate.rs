//! The Calibrate Screen window, opened from Settings: the screen's width in millimeters,
//! with a ruler and a card's outline drawn at the size it gives, to hold real ones against,
//! kept with OK.

use eframe::egui::{self, Align2, CornerRadius, CursorIcon, FontId, Pos2, Rect, Sense, Stroke, Ui};
use eframe::egui::{pos2, vec2};

use crate::display::{Calibrations, Density, Monitor, Source, density};
use crate::ui::push_button::PushButton;
use crate::ui::stepper::stepper;
use crate::ui::{Overlay, OverlayWindow, theme, window_title};

/// The window's title, and the button in Settings that opens it.
pub const CALIBRATE_SCREEN: &str = "Calibrate Screen";

/// The ruler's length in millimeters.
const RULER_MM: f64 = 100.0;

/// An ID-1 card's size (a credit card's) in millimeters, and its corners' radius.
const CARD_MM: [f64; 2] = [85.6, 53.98];
const CARD_RADIUS_MM: f64 = 3.18;

/// Where an ID-1 card's magnetic stripe lies, from its top edge, in millimeters (ISO/IEC
/// 7811).
const STRIPE_MM: [f64; 2] = [5.54, 15.82];

/// How far the ruler goes on beyond its 0 and 10, in millimeters, for their numbers.
const RULER_MARGIN_MM: f64 = 3.0;

/// How far from its start a drag must grab the ruler or card, in millimeters: closer, a
/// small move would scale it a lot.
const MIN_GRAB_MM: f64 = 10.0;

/// The monitor the window is on, its calibrations and the system's scale, for the width
/// field and the ruler.
pub struct Screen<'a> {
    pub monitor: &'a Monitor,
    pub calibrations: &'a mut Calibrations,
    pub native_pixels_per_point: f32,
}

impl Screen<'_> {
    fn density(&self) -> Density {
        density(
            self.monitor,
            self.calibrations,
            self.native_pixels_per_point,
        )
    }

    /// The monitor's width in millimeters, as calibrated, reported or nominal.
    fn width_mm(&self) -> f64 {
        f64::from(self.monitor.pixels[0]) / self.density().pixels_per_mm
    }

    /// The widths a calibration may give: those of a plausible density.
    fn widths(&self) -> std::ops::RangeInclusive<f64> {
        let px = f64::from(self.monitor.pixels[0]);
        (px / 25.0).round()..=(px / 1.5).round()
    }
}

/// Where the window keeps the width shown while it is open, until OK keeps it.
fn draft_id() -> egui::Id {
    egui::Id::unique("kymo calibration draft")
}

/// What can be dragged to match a real one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gauge {
    Ruler,
    Card,
}

/// A tick of the ruler: at a centimeter (with its number), at a half, or at a millimeter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tick {
    Centimeter(u32),
    Half,
    Millimeter,
}

impl Tick {
    /// Its length in millimeters.
    fn length_mm(self) -> f64 {
        match self {
            Tick::Centimeter(_) => 5.0,
            Tick::Half => 3.5,
            Tick::Millimeter => 2.0,
        }
    }
}

/// The ruler's ticks, by their millimeters from its zero.
fn ruler_ticks() -> impl Iterator<Item = (f64, Tick)> {
    (0..=RULER_MM as u32).map(|mm| {
        let tick = match mm % 10 {
            0 => Tick::Centimeter(mm / 10),
            5 => Tick::Half,
            _ => Tick::Millimeter,
        };
        (f64::from(mm), tick)
    })
}

/// The width in millimeters of a monitor `pixels_width` pixels wide, on which a length
/// `length_mm` long is `points` egui points long at egui's `pixels_per_point`.
fn width_from_length(pixels_width: u32, length_mm: f64, points: f64, pixels_per_point: f32) -> f64 {
    let points_per_mm = points / length_mm;
    f64::from(pixels_width) / (points_per_mm * f64::from(pixels_per_point))
}

/// What the width shown is, as a hint: where it comes from (`source`), or, `edited`, what
/// OK does with it.
fn width_hint(source: Source, edited: bool) -> &'static str {
    if edited {
        return "OK calibrates the screen to this width.";
    }
    match source {
        Source::Calibrated => "This screen's width is calibrated.",
        Source::Reported => "This screen's width is what the system reports. OK confirms it.",
        Source::Nominal => "This screen's width is a guess (96 pixels per inch). OK confirms it.",
    }
}

/// The Calibrate Screen window, while `open`: the screen's width as a field, what that
/// width is, and below them a ruler and a card's outline at the size it gives; typing a
/// width or dragging either changes it. OK (Return) calibrates the screen to the width
/// shown, also an unchanged one; Reset drops the calibration; Cancel (Esc) leaves it as it
/// was. Without a known screen (`None`), it says so.
pub fn calibrate_window(ctx: &egui::Context, open: &mut bool, screen: Option<Screen>) {
    if !*open {
        ctx.data_mut(|d| d.remove_temp::<f64>(draft_id()));
    }
    Overlay::CalibrateScreen.center_on_open(ctx, *open);
    let mut close = false;
    egui::Window::new(window_title(
        ctx,
        Overlay::CalibrateScreen,
        CALIBRATE_SCREEN,
    ))
    .resizable(false)
    .show_overlay(ctx, Overlay::CalibrateScreen, open, |ui| {
        let Some(screen) = screen else {
            ui.label("The screen's size is not known.");
            return;
        };
        let saved = screen.width_mm();
        let widths = screen.widths();
        let mut draft = ui.data(|d| d.get_temp::<f64>(draft_id())).unwrap_or(saved);
        ui.horizontal(|ui| {
            let label = ui.label("Screen Width");
            let mut width = draft.round();
            let field = stepper(ui, &mut width, widths.clone(), 1.0, "mm", "Screen Width")
                .labelled_by(label.id);
            if field.changed() {
                draft = width;
            }
        });
        let source = screen.density().source;
        ui.add(super::hint(width_hint(source, draft != saved)));
        ui.add_space(12.0);
        ui.add(super::hint(
            "Hold a real ruler or card against the screen and drag the one here to match.",
        ));
        ui.add_space(8.0);
        ruler(ui, screen.monitor.pixels[0], &mut draft, widths);
        ui.add_space(12.0);
        // From the right: OK, Cancel, then Reset, as macOS orders them.
        theme::button_row(ui, |ui| {
            let key = &screen.monitor.key;
            if ui
                .add(PushButton::new("OK").default_button().dialog())
                .clicked()
            {
                screen.calibrations.set(key, draft);
                close = true;
            }
            if ui
                .add(PushButton::new("Cancel").cancel_button().dialog())
                .clicked()
            {
                close = true;
            }
            let reset = ui
                .add_enabled(
                    source == Source::Calibrated,
                    PushButton::new("Reset").dialog(),
                )
                .on_hover_text("Forget the calibration: the system's size or a guess again.");
            if reset.clicked() {
                screen.calibrations.set(key, f64::NAN);
                close = true;
            }
        });
        ui.data_mut(|d| d.insert_temp(draft_id(), draft));
    });
    if close {
        *open = false;
        ctx.data_mut(|d| d.remove_temp::<f64>(draft_id()));
    }
}

/// A 10 cm ruler and a card's outline at the size a screen `pixels_wide` pixels wide gives
/// if it is `width_mm` wide, from the left of the space left in `ui`. Dragging either scales
/// it from its start so that the point grabbed follows the pointer, changing `width_mm`
/// within `widths`.
fn ruler(ui: &mut Ui, pixels_wide: u32, width_mm: &mut f64, widths: std::ops::RangeInclusive<f64>) {
    let ppp = ui.ctx().pixels_per_point();
    let per_mm = (f64::from(pixels_wide) / *width_mm / f64::from(ppp)) as f32;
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
    let start = |gauge| match gauge {
        Gauge::Ruler => left,
        Gauge::Card => edge,
    };

    // The gauge at `pos` with the millimeters from its start there, if it can be grabbed
    // there: any tick or the card's edge, but not near its start.
    let grabbable = |pos: Pos2| {
        let gauge = if ruler_rect.contains(pos) {
            Gauge::Ruler
        } else if card_rect.contains(pos) {
            Gauge::Card
        } else {
            return None;
        };
        let at_mm = f64::from((pos.x - start(gauge)) / per_mm);
        (at_mm >= MIN_GRAB_MM).then_some((gauge, at_mm))
    };
    let grab_id = response.id.with("grab");
    if response.drag_started()
        && let Some(origin) = ui.input(|i| i.pointer.press_origin())
    {
        ui.data_mut(|d| d.insert_temp(grab_id, grabbable(origin)));
    }
    let grab = if response.dragged() {
        ui.data(|d| d.get_temp::<Option<(Gauge, f64)>>(grab_id))
            .flatten()
    } else {
        None
    };
    if let Some((gauge, at_mm)) = grab
        && let Some(pos) = response.interact_pointer_pos()
    {
        let points = f64::from(pos.x - start(gauge)).max(1.0);
        *width_mm = width_from_length(pixels_wide, at_mm, points, ppp)
            .clamp(*widths.start(), *widths.end());
    }
    // The one being dragged, or that would be where the pointer is, in the accent color.
    let hot = grab.map(|(gauge, _)| gauge).or_else(|| {
        response
            .hover_pos()
            .and_then(grabbable)
            .map(|(gauge, _)| gauge)
    });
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
        if hot == Some(Gauge::Ruler) {
            accent
        } else {
            weak
        },
        egui::StrokeKind::Middle,
    );
    let font = FontId::proportional(mm(3.0).clamp(8.0, 14.0));
    for (at, tick) in ruler_ticks() {
        let x = ((left + mm(at)) * ppp).round() / ppp + 0.5 / ppp;
        let top = ruler_rect.top();
        painter.vline(x, top..=top + mm(tick.length_mm()), stroke);
        let Tick::Centimeter(cm) = tick else {
            continue;
        };
        let y = top + mm(tick.length_mm()) + 1.0;
        let number = painter.text(
            pos2(x, y),
            Align2::CENTER_TOP,
            cm.to_string(),
            font.clone(),
            visuals.text_color(),
        );
        // The unit after the 0, which stays under its tick as the other numbers do.
        if cm == 0 {
            painter.text(
                pos2(number.right() + 3.0, y),
                Align2::LEFT_TOP,
                "cm",
                font.clone(),
                visuals.weak_text_color(),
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
        if hot == Some(Gauge::Card) {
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
