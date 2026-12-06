//! The header bar on macOS, where the window's title bar is unified with it
//! ([`crate::window_chrome`]): the sidebar button, at the sidebar's right edge (the sidebar
//! reaches up to the window's top edge), but never under the window buttons: after them
//! while it is hidden; with a recording, the other toolbar buttons ([`crate::ui::toolbar`])
//! at the right end; while the sidebar, which names the recording, is hidden, the
//! recording's name after the sidebar button. Dragging the empty space of the window's top
//! strip moves the window, as the title bar's would.

use eframe::egui::{self, Color32, Frame, Label, Rect, RichText, Sense, TextStyle, Ui, pos2, vec2};

use crate::action::Action;
use crate::keymap::Platform;
use crate::ui::menus::MenuState;
use crate::ui::theme;
use crate::ui::toolbar::{self, BUTTON, BUTTON_MARGIN, GROUP_GAP, SIDEBAR, TRAILING};

/// The room between the window buttons, the sidebar's edge or the window's right edge and
/// the toolbar buttons.
const GAP: f32 = 10.0;

/// The room between the sidebar button and the title, and between the title and the
/// buttons at the right.
const TITLE_GAP: f32 = 12.0;

/// The narrowest a title is shown, shortened; with less room, it is left out.
const TITLE_MIN_WIDTH: f32 = 40.0;

/// The room a title keeps (or its whole width if narrower): the first groups of buttons
/// are left out before it gets less.
const TITLE_KEPT_WIDTH: f32 = 120.0;

/// The bar's measures: as tall as the window's title bar, and where its window buttons end,
/// from the window's left edge, in egui's points; whether it shows the buttons that need a
/// recording; the recording's name, if one is open, and how far the sidebar is hidden, from
/// 0 (shown) to 1 (hidden), which the name fades in with.
#[derive(Clone, Copy)]
pub struct TitleBar<'a> {
    pub height: f32,
    pub left: f32,
    pub recording: bool,
    pub title: Option<&'a str>,
    pub sidebar_hidden: f32,
}

/// The window's top strip, `height` tall, as a title bar: dragging it moves the window.
/// Before any panel, so that the toolbar's buttons, added later, take the clicks on them.
/// Whether it was double-clicked, for the window to zoom (or what the system says).
pub fn drag_strip(ui: &mut Ui, height: f32) -> bool {
    let mut rect = ui.max_rect();
    rect.set_height(height);
    let strip = ui.interact(
        rect,
        ui.scope_id().with("title bar"),
        // Never focused, as a title bar isn't: Tab moves between the window's controls.
        Sense::CLICK | Sense::DRAG,
    );
    if strip.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    strip.double_clicked()
}

/// Draws the bar at the top of what is left of `ui`, after the sidebar, before the other
/// panels, in the main area's color. The action of a clicked button.
pub fn show(
    ui: &mut Ui,
    bar: TitleBar<'_>,
    state: &dyn MenuState,
    platform: Platform,
) -> Option<Action> {
    let mut clicked = None;
    egui::Panel::top("title bar")
        .exact_size(bar.height)
        .resizable(false)
        // Unified with the window below it, as macOS's toolbars are since macOS 26.
        .show_separator_line(false)
        .frame(Frame::NONE.fill(theme::content_fill(ui.visuals())))
        .show(ui, |ui| {
            let rect = ui.max_rect();
            let size = vec2(BUTTON.x, BUTTON.y.min(bar.height - 2.0 * BUTTON_MARGIN));
            // On the window buttons' middle, which is the bar's.
            let y = rect.top() + bar.height / 2.0 - size.y / 2.0;
            // At the sidebar's right edge, in its top strip, but never under the window
            // buttons: after them without a sidebar (the bar starting at the window's left
            // edge), and once a sliding sidebar's edge comes too close to them.
            let window_left = ui.ctx().content_rect().left();
            let x = (rect.left() - GAP - size.x).max(window_left + bar.left + GAP);
            // Outside the bar, so it may draw there.
            ui.set_clip_rect(ui.ctx().content_rect());
            let sidebar = Rect::from_min_size(pos2(x, y), size);
            if toolbar::button(ui, sidebar, &SIDEBAR, state, platform) {
                clicked = Some(SIDEBAR.action);
            }
            let title = bar.title.filter(|_| bar.sidebar_hidden > 0.0);
            let title_left = sidebar.right() + TITLE_GAP;
            let mut trailing = rect.right() - GAP;
            if bar.recording {
                // Right-aligned, the first groups left out where they don't fit beside the
                // title's room.
                let buttons_left = match title {
                    Some(name) => {
                        let font = TextStyle::Body.resolve(ui.style());
                        let width = ui
                            .painter()
                            .layout_no_wrap(name.to_owned(), font, Color32::PLACEHOLDER)
                            .size()
                            .x;
                        title_left + width.min(TITLE_KEPT_WIDTH) + TITLE_GAP
                    }
                    None => (sidebar.right() + GROUP_GAP).max(rect.left()),
                };
                let room = rect.right() - GAP - buttons_left;
                let first = (0..TRAILING.len())
                    .find(|&i| toolbar::groups_width(&TRAILING[i..], size.x) <= room)
                    .unwrap_or(TRAILING.len());
                let groups = &TRAILING[first..];
                trailing -= toolbar::groups_width(groups, size.x);
                if let Some(action) =
                    toolbar::groups(ui, groups, trailing, y, size, state, platform)
                {
                    clicked = Some(action);
                }
            }
            if let Some(name) = title {
                let right = trailing - TITLE_GAP;
                show_title(ui, name, title_left..=right, rect.top(), bar);
            }
        });
    clicked
}

/// The recording's name between `x`, left-aligned, as macOS 26 puts titles, on the bar's
/// middle; shortened in the middle where it doesn't fit, left out where too little does.
/// It fades in as the sidebar slides out.
fn show_title(ui: &mut Ui, name: &str, x: std::ops::RangeInclusive<f32>, top: f32, bar: TitleBar) {
    let width = x.end() - x.start();
    if width < TITLE_MIN_WIDTH {
        return;
    }
    let font = TextStyle::Body.resolve(ui.style());
    let text =
        crate::ui::elide_middle(ui.ctx(), name, &font, width).unwrap_or_else(|| name.to_owned());
    let row = Rect::from_min_max(pos2(*x.start(), top), pos2(*x.end(), top + bar.height));
    ui.scope_builder(egui::UiBuilder::new().max_rect(row), |ui| {
        ui.multiply_opacity(bar.sidebar_hidden);
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            // Not selectable, so a drag on it moves the window, as on the rest of the bar.
            ui.add(Label::new(RichText::new(text).strong()).selectable(false));
        });
    });
}
