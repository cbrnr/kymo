//! The header bar on macOS, where the window's title bar is unified with it
//! ([`crate::window_chrome`]): the sidebar button, at the sidebar's right edge (the sidebar
//! reaches up to the window's top edge), but never under the window buttons: after them
//! while it is hidden. No title: the sidebar names the recording. Dragging the empty space
//! of the window's top strip moves the window, as the title bar's would.

use eframe::egui::{
    self, Color32, CornerRadius, Frame, Painter, Pos2, Rangef, Rect, Sense, Stroke, StrokeKind, Ui,
    Vec2, WidgetInfo, accesskit::Role, pos2, vec2,
};

use crate::action::Action;
use crate::keymap::{Keymap, Platform};
use crate::ui::menus::MenuState;
use crate::ui::theme;

/// The sidebar button's size, in points; lower in a lower bar.
const BUTTON: Vec2 = vec2(32.0, 28.0);

/// The room between the bar's top or bottom and the button, at the least.
const BUTTON_MARGIN: f32 = 3.0;

/// The room between the window buttons, or the sidebar's edge, and the sidebar button.
const GAP: f32 = 10.0;

/// The bar's measures: as tall as the window's title bar, and where its window buttons end,
/// from the window's left edge, in egui's points.
#[derive(Clone, Copy)]
pub struct TitleBar {
    pub height: f32,
    pub left: f32,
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
/// panels, in the main area's color. Whether the sidebar button was clicked.
pub fn show(ui: &mut Ui, bar: TitleBar, state: &dyn MenuState, platform: Platform) -> bool {
    let mut clicked = false;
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
            let button = Rect::from_min_size(pos2(x, y), size);
            clicked = sidebar_button(ui, button, state, platform);
        });
    clicked
}

/// The sidebar button in `rect`: framed while hovered or pressed (not while the sidebar is
/// shown, as macOS's isn't). Whether it was clicked. Pressing it never drags the window.
fn sidebar_button(ui: &mut Ui, rect: Rect, state: &dyn MenuState, platform: Platform) -> bool {
    let action = Action::ToggleSidebar;
    let name = "Sidebar";
    let enabled = state.enabled(action);
    // Drags too, disabled as well, so that pressing it and moving doesn't drag the strip
    // below it, and the window with it: egui hands a drag on a button that only clicks to
    // the drag widget underneath. Never focused, as toolbar buttons aren't.
    let response = ui.interact(rect, ui.scope_id().with(name), Sense::CLICK | Sense::DRAG);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, name));
    let visuals = ui.visuals();
    let fill = if enabled && response.is_pointer_button_down_on() {
        visuals.widgets.active.weak_bg_fill
    } else if enabled && response.hovered() {
        visuals.widgets.hovered.weak_bg_fill
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(6), fill);
    let color = if enabled {
        visuals.text_color()
    } else {
        visuals.weak_text_color().gamma_multiply(0.6)
    };
    sidebar_icon(painter, rect.center(), Stroke::new(1.3, color));
    let shortcut = Keymap::chord(action)
        .map(|c| format!(" ({})", c.display(platform)))
        .unwrap_or_default();
    let clicked = response.clicked();
    response.on_hover_text(format!("{name}{shortcut}"));
    enabled && clicked
}

/// The sidebar icon, as macOS's: a window, 18 points wide, around `c`, with a sidebar
/// holding three short lines at its top, as rows of a list.
fn sidebar_icon(painter: &Painter, c: Pos2, stroke: Stroke) {
    let pixels_per_point = painter.pixels_per_point();
    let frame = crisp_frame(pixels_per_point, c, vec2(18.0, 14.0));
    painter.rect_stroke(frame, 3.0, stroke, StrokeKind::Middle);
    let x = frame.left() + 7.0;
    painter.vline(x, frame.y_range().shrink(0.5), stroke);
    let row = Rangef::new(frame.left() + 2.0, x - 2.0);
    for i in 0..3 {
        let y = pixel_center(pixels_per_point, frame.top() + 3.0 + 2.5 * i as f32);
        painter.hline(row, y, stroke);
    }
}

/// A rect about `size` around `c` whose edges lie on pixel centers, as egui puts thin
/// strokes, and which stays centered on `c` (to the nearest half pixel). egui would move each
/// edge to a pixel center on its own, the left one right and the top one up, say, so the
/// icon would sit half a pixel off its button's center.
fn crisp_frame(pixels_per_point: f32, c: Pos2, size: Vec2) -> Rect {
    let half_pixel = |v: f32| (v * pixels_per_point * 2.0).round() / (pixels_per_point * 2.0);
    let center = pos2(half_pixel(c.x), half_pixel(c.y));
    let min = pos2(
        pixel_center(pixels_per_point, center.x - size.x / 2.0),
        pixel_center(pixels_per_point, center.y - size.y / 2.0),
    );
    Rect::from_min_max(min, center + (center - min))
}

/// The pixel center nearest to `v`, in points, where egui puts a thin stroke.
fn pixel_center(pixels_per_point: f32, v: f32) -> f32 {
    ((v * pixels_per_point - 0.5).round() + 0.5) / pixels_per_point
}
