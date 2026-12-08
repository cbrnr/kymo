//! Go to Time…: a small window with a field for a time from the start of the recording, or
//! a time of day while Show Clock Time is on.

use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::{self, Key, TextEdit};

use super::axis::{Unreadable, WallClock, parse_time};
use super::{Overlay, OverlayWindow, window_title};
use crate::action::Action;
use crate::ui::focus::{self, Ring};
use crate::ui::push_button::PushButton;

/// What the window's field holds between frames.
#[derive(Clone, Debug, Default)]
pub struct GoToField {
    pub text: String,
    /// Why the last text tried isn't a time to go to, if it isn't.
    pub invalid: Option<Unreadable>,
    /// The recording's times of day, while they are shown.
    pub wall: Option<WallClock>,
    /// Whether the field takes the keyboard, with its text selected, at the next frame.
    pub focus: bool,
}

impl GoToField {
    /// A field holding `text` (the current time), selected so typing replaces it, for
    /// times of day on `wall` if there is one.
    pub fn new(text: String, wall: Option<WallClock>) -> GoToField {
        GoToField {
            text,
            invalid: None,
            wall,
            focus: true,
        }
    }

    /// Seconds from the start of the field's time: a time of day on the field's clock if
    /// it has one, after "+" or without a clock a time from the start.
    pub fn time(&self) -> Result<f64, Unreadable> {
        let text = self.text.trim();
        match (text.strip_prefix('+'), self.wall) {
            (Some(text), _) => parse_time(text).ok_or(Unreadable::NotATime),
            (None, Some(wall)) => wall.parse(text),
            (None, None) => parse_time(text).ok_or(Unreadable::NotATime),
        }
    }
}

/// How times can be written, for the field's hint.
const EXAMPLES: &str = "90, 1:30 or 1:02:03.5";

/// How times can be written, in a hint below the field.
const DESCRIPTION: &str =
    "Seconds (90 or 12.5), minutes:seconds (1:30), or hours:minutes:seconds (1:02:03.5).";

/// How times of day can be written, for the field's hint.
const CLOCK_EXAMPLES: &str = "23:15, 23:15:30.5 or +1:30:00";

/// How times of day can be written, in a hint below the field.
const CLOCK_DESCRIPTION: &str = "Hours:minutes (23:15) or hours:minutes:seconds (23:15:30.5), \
    after the date for a later day (Dec 2 01:30). After +, a time from the start (+1:30:00).";

/// Width of the window's content: the field's, and the description's below it.
const WIDTH: f32 = 300.0;

/// The Go to Time window, while `open`. Returns the time asked for, in seconds from the
/// start of the recording, once Enter or Go is pressed with a time in the field (which
/// closes the window); Esc in the field closes it too.
pub fn go_to_window(ctx: &egui::Context, open: &mut bool, field: &mut GoToField) -> Option<f64> {
    let mut asked = None;
    let mut close = false;
    let width = WIDTH
        + egui::Frame::window(&ctx.global_style())
            .total_margin()
            .sum()
            .x;
    Overlay::GoToTime.center_on_open(ctx, *open);
    let title = window_title(
        ctx,
        Overlay::GoToTime,
        Action::GoToTime.label().trim_end_matches('…'),
    );
    egui::Window::new(title)
        .resizable(false)
        // Exactly as wide as the content plus the frame; egui's default width is wider.
        .default_width(width)
        .min_width(width)
        .max_width(width)
        .show_overlay(ctx, Overlay::GoToTime, open, |ui| {
            ui.set_width(WIDTH);
            let (label, examples, description) = match field.wall {
                Some(_) => ("Clock Time:", CLOCK_EXAMPLES, CLOCK_DESCRIPTION),
                None => (
                    "Time from the Start of the Recording:",
                    EXAMPLES,
                    DESCRIPTION,
                ),
            };
            ui.label(label);
            let radius = ui.visuals().widgets.inactive.corner_radius.average();
            let output = focus::control(ui, Ring::Rounded(radius), |ui| {
                TextEdit::singleline(&mut field.text)
                    .hint_text(examples)
                    .desired_width(f32::INFINITY)
                    .show(ui)
            });
            let response = output.response;
            if field.focus {
                field.focus = false;
                let mut state = output.state;
                let all =
                    CCursorRange::two(CCursor::new(0), CCursor::new(field.text.chars().count()));
                state.cursor.set_char_range(Some(all));
                state.store(ui.ctx(), response.id);
                response.request_focus();
            }
            if response.changed() {
                field.invalid = None;
            }
            let (enter, escape) =
                ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
            close = response.lost_focus() && escape;
            ui.add(super::hint(description));
            if let Some(invalid) = field.invalid {
                let color = ui.visuals().error_fg_color;
                let text = match invalid {
                    Unreadable::NotATime => "Not a time.",
                    Unreadable::Outside => "Not in the recording.",
                };
                ui.label(super::hint_text(text).color(color));
            }
            ui.add_space(4.0);
            // At the right, in a row of its own height (a layout of its own would take the
            // window's whole height).
            let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
            let layout = egui::Layout::right_to_left(egui::Align::Center);
            let go = ui
                .allocate_ui_with_layout(row, layout, |ui| {
                    ui.add(PushButton::new("Go").default_button())
                })
                .inner
                .clicked();
            if go || response.lost_focus() && enter {
                match field.time() {
                    Ok(t) => asked = Some(t),
                    Err(invalid) => {
                        field.invalid = Some(invalid);
                        field.focus = true;
                    }
                }
            }
        });
    if asked.is_some() || close {
        *open = false;
    }
    asked
}
