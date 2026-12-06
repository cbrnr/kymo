//! The header bar on macOS, where the window's title bar is unified with it
//! ([`crate::window_chrome`]): the sidebar button, at the sidebar's right edge (the sidebar
//! reaches up to the window's top edge), but never under the window buttons: after them
//! while it is hidden; with a recording, the other toolbar buttons ([`crate::ui::toolbar`])
//! at the right end. No title: the sidebar names the recording. Dragging the empty space
//! of the window's top strip moves the window, as the title bar's would.

use eframe::egui::{self, Frame, Rect, Sense, Ui, pos2, vec2};

use crate::action::Action;
use crate::keymap::Platform;
use crate::ui::menus::MenuState;
use crate::ui::theme;
use crate::ui::toolbar::{self, BUTTON, BUTTON_MARGIN, GROUP_GAP, SIDEBAR, TRAILING};

/// The room between the window buttons, the sidebar's edge or the window's right edge and
/// the toolbar buttons.
const GAP: f32 = 10.0;

/// The bar's measures: as tall as the window's title bar, and where its window buttons end,
/// from the window's left edge, in egui's points; and whether it shows the buttons that need
/// a recording.
#[derive(Clone, Copy)]
pub struct TitleBar {
    pub height: f32,
    pub left: f32,
    pub recording: bool,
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
    bar: TitleBar,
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
            if bar.recording {
                // Right-aligned, the first groups left out where they don't fit.
                let room = rect.right() - GAP - (sidebar.right() + GROUP_GAP).max(rect.left());
                let first = (0..TRAILING.len())
                    .find(|&i| toolbar::groups_width(&TRAILING[i..], size.x) <= room)
                    .unwrap_or(TRAILING.len());
                let groups = &TRAILING[first..];
                let left = rect.right() - GAP - toolbar::groups_width(groups, size.x);
                if let Some(action) = toolbar::groups(ui, groups, left, y, size, state, platform) {
                    clicked = Some(action);
                }
            }
        });
    clicked
}
