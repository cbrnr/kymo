//! Push buttons, as macOS draws them: filled in gray without a border, the default button
//! (the one Return presses) in the accent color with white text; on Windows and Linux,
//! egui's buttons as the looks style them.

use eframe::egui::{self, Color32, Response, Stroke, Ui, Widget, WidgetText, vec2};

use super::focus::{self, Ring};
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

/// A push button: [`PushButton::default_button`] for the default one,
/// [`PushButton::cancel_button`] for the one Esc presses, [`PushButton::dialog`] for one in
/// a dialog's row of buttons. Add it disabled with [`Ui::add_enabled`].
pub struct PushButton {
    text: WidgetText,
    default: bool,
    cancel: bool,
    dialog: bool,
}

impl PushButton {
    pub fn new(text: impl Into<WidgetText>) -> Self {
        Self {
            text: text.into(),
            default: false,
            cancel: false,
            dialog: false,
        }
    }

    /// The default button, the one Return (or Enter) presses wherever the focus is in its
    /// window: in the accent color on macOS while enabled.
    pub fn default_button(mut self) -> Self {
        self.default = true;
        self
    }

    /// The Cancel button, the one Esc (and ⌘. on macOS) presses in its window.
    pub fn cancel_button(mut self) -> Self {
        self.cancel = true;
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
        let (default, cancel) = (self.default, self.cancel);
        let mut response = self.show(ui);
        focus::push_button_keys(ui, &mut response, default, cancel);
        response
    }
}

impl PushButton {
    fn show(self, ui: &mut Ui) -> Response {
        if !NATIVE {
            let radius = ui.visuals().widgets.inactive.corner_radius.average();
            return focus::control(ui, Ring::Rounded(radius), |ui| {
                ui.add(egui::Button::new(self.text))
            });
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
                // pressed by egui, but on macOS keeps its fill, its ring showing the focus.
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
        focus::ring(ui, &response, Ring::Rounded(radius));
        response
    }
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
