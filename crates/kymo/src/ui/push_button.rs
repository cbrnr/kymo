//! Push buttons, as macOS draws them: filled in gray without a border, the default button
//! (the one Return presses) in the accent color with white text; on Windows and Linux,
//! egui's buttons as the looks style them.

use eframe::egui::{self, Color32, Response, Stroke, Ui, Widget, WidgetText, vec2};

use super::theme::{self, contrasting, mix};

/// Whether push buttons look as macOS's do.
pub const NATIVE: bool = cfg!(target_os = "macos");

/// The height of a dialog's buttons on macOS, as macOS's: taller than egui's other controls.
pub const DIALOG_HEIGHT: f32 = 24.0;

/// The least width of a dialog's buttons on macOS, as macOS gives short labels such as OK.
pub const DIALOG_WIDTH: f32 = 80.0;

/// Contrast of the default button's white text on its fill: a light accent (yellow, say)
/// is darkened until it has this much, but macOS's blue keeps its own shade.
pub const DEFAULT_TEXT_CONTRAST: f32 = 3.0;

/// A push button: [`PushButton::default_button`] for the default one, [`PushButton::dialog`] for one
/// in a dialog's row of buttons. Add it disabled with [`Ui::add_enabled`].
pub struct PushButton {
    text: WidgetText,
    default: bool,
    dialog: bool,
}

impl PushButton {
    pub fn new(text: impl Into<WidgetText>) -> Self {
        Self {
            text: text.into(),
            default: false,
            dialog: false,
        }
    }

    /// The default button, the one Return presses: in the accent color on macOS while
    /// enabled.
    pub fn default_button(mut self) -> Self {
        self.default = true;
        self
    }

    /// A button in a dialog's row of buttons or alone on a screen, as Open… on the start
    /// screen: on macOS as tall and at least as wide as macOS's ([`DIALOG_HEIGHT`],
    /// [`DIALOG_WIDTH`]). Others are as tall as egui's other controls, so they line up with
    /// them in a row.
    pub fn dialog(mut self) -> Self {
        self.dialog = true;
        self
    }
}

impl Widget for PushButton {
    fn ui(self, ui: &mut Ui) -> Response {
        if !NATIVE {
            return ui.add(egui::Button::new(self.text));
        }
        let accent = theme::accent(ui.ctx());
        let colors = colors(ui.visuals(), accent, self.default && ui.is_enabled());
        let (min_size, radius) = if self.dialog {
            (vec2(DIALOG_WIDTH, DIALOG_HEIGHT), 6.0)
        } else {
            (vec2(0.0, ui.spacing().interact_size.y), 5.0)
        };
        let response = ui
            .scope(|ui| {
                // The id the button takes: a button with the keyboard's focus is drawn as
                // pressed by egui, but on macOS keeps its fill and gets a ring.
                let id = ui.next_auto_id();
                let ctx = ui.ctx().clone();
                let pressed = ctx
                    .read_response(id)
                    .is_some_and(|r| r.is_pointer_button_down_on());
                let active = if ctx.memory(|m| m.has_focus(id)) && !pressed {
                    colors.fill
                } else {
                    colors.pressed
                };
                let w = &mut ui.visuals_mut().widgets;
                for (visuals, fill) in [
                    (&mut w.noninteractive, colors.fill),
                    (&mut w.inactive, colors.fill),
                    // No change while hovered, as on macOS; darker while pressed.
                    (&mut w.hovered, colors.fill),
                    (&mut w.active, active),
                ] {
                    visuals.weak_bg_fill = fill;
                    visuals.bg_fill = fill;
                    visuals.bg_stroke = Stroke::NONE;
                    visuals.corner_radius = egui::CornerRadius::from(radius);
                    visuals.expansion = 0.0;
                    if let Some(text) = colors.text {
                        visuals.fg_stroke.color = text;
                    }
                }
                let response = ui.add(egui::Button::new(self.text).min_size(min_size));
                debug_assert_eq!(response.id, id, "the button's id was foreseen");
                response
            })
            .inner;
        focus_ring(ui, &response, radius, accent);
        response
    }
}

/// The width of the ring around a control with the keyboard's focus, outside its edge, as
/// macOS's.
pub const FOCUS_RING_WIDTH: f32 = 3.5;

/// How long the focus ring takes to zoom in, in seconds.
pub const FOCUS_RING_TIME: f32 = 0.12;

/// How far outside its place the focus ring starts as it zooms in.
const FOCUS_RING_ZOOM: f32 = 12.0;

/// The ring macOS draws around a control with the keyboard's focus, `response`'s with corners
/// of `radius`: [`FOCUS_RING_WIDTH`] wide outside its edge, in `accent` at half opacity. As
/// macOS's, it zooms in, from a larger ring fading in, when the control gains focus, and is
/// gone at once when it loses it.
pub fn focus_ring(ui: &Ui, response: &Response, radius: f32, accent: Color32) {
    let id = response.id.with("kymo focus ring");
    let ctx = ui.ctx();
    if !response.has_focus() {
        ctx.data_mut(|d| d.remove_temp::<f64>(id));
        return;
    }
    let now = ctx.input(|i| i.time);
    let since = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(id, || now));
    let t = ((now - since) as f32 / FOCUS_RING_TIME).clamp(0.0, 1.0);
    if t < 1.0 {
        ctx.request_repaint();
    }
    // Eased out: fast at first, settling into place.
    let eased = 1.0 - (1.0 - t).powi(3);
    let grow = FOCUS_RING_WIDTH / 2.0 + FOCUS_RING_ZOOM * (1.0 - eased);
    let rect = response.rect.expand(grow);
    let color = accent.gamma_multiply(0.5 * eased);
    let corners = egui::CornerRadius::from(radius + grow);
    ui.painter().rect_stroke(
        rect,
        corners,
        Stroke::new(FOCUS_RING_WIDTH, color),
        egui::StrokeKind::Middle,
    );
}

/// A push button's colors on macOS.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    /// Its fill.
    pub fill: Color32,
    /// Its fill while pressed.
    pub pressed: Color32,
    /// Its text's color, where it isn't the looks' button text.
    pub text: Option<Color32>,
}

/// The colors of a push button in `visuals`, the default button's (`default`) in `accent`:
/// that darkened as far as white text needs for [`DEFAULT_TEXT_CONTRAST`], white text on it.
/// Others are gray as macOS's: a little darker than the window in light mode, lighter in
/// dark mode.
pub fn colors(visuals: &egui::Visuals, accent: Color32, default: bool) -> Colors {
    if default {
        let fill = contrasting(
            accent,
            Color32::WHITE,
            Color32::BLACK,
            DEFAULT_TEXT_CONTRAST,
        );
        Colors {
            fill,
            pressed: mix(fill, Color32::BLACK, 0.2),
            text: Some(Color32::WHITE),
        }
    } else if visuals.dark_mode {
        Colors {
            fill: Color32::from_gray(80),
            pressed: Color32::from_gray(100),
            text: None,
        }
    } else {
        Colors {
            fill: Color32::from_gray(228),
            pressed: Color32::from_gray(208),
            text: None,
        }
    }
}
