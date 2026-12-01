//! The header bar on macOS, where the window's title bar is unified with it
//! ([`crate::window_chrome`]): the sidebar button at the sidebar's right edge (the sidebar
//! reaches up to the window's top edge), or after the window buttons while it is hidden, and
//! toolbar buttons at the right end. No title: the sidebar names the recording. Dragging the
//! empty space of the window's top strip moves the window, as the title bar's would.

use std::f32::consts::FRAC_1_SQRT_2;

use eframe::egui::{
    self, Color32, CornerRadius, Frame, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui,
    Vec2, WidgetInfo, accesskit::Role, pos2, vec2,
};

use crate::action::Action;
use crate::keymap::{Keymap, Platform};
use crate::ui::menus::MenuState;

/// A toolbar button's size, in points; lower in a lower bar.
const BUTTON: Vec2 = vec2(32.0, 28.0);

/// The room between the bar's top or bottom and a button, at the least.
const BUTTON_MARGIN: f32 = 3.0;

/// The room between buttons.
const SPACING: f32 = 4.0;

/// The room between the window buttons, or the window's edge, and the toolbar buttons.
const GAP: f32 = 10.0;

/// The bar's measures: as tall as the window's title bar, and where its window buttons end,
/// from the window's left edge, in egui's points.
#[derive(Clone, Copy)]
pub struct TitleBar {
    pub height: f32,
    pub left: f32,
}

#[derive(Clone, Copy)]
enum Icon {
    Sidebar,
    Minimap,
    Pencil,
    Info,
}

/// A toolbar button: what it does, its icon, its name, and whether it shows its action's
/// state (a sidebar button doesn't, as macOS's don't).
struct Tool(Action, Icon, &'static str, bool);

/// The buttons at the sidebar's right edge, or after the window buttons, left to right.
const LEADING: [Tool; 1] = [Tool(Action::ToggleSidebar, Icon::Sidebar, "Sidebar", false)];

/// The buttons at the right end, right to left.
const TRAILING: [Tool; 3] = [
    Tool(Action::RecordingInfo, Icon::Info, "Recording Info", false),
    Tool(Action::ToggleMinimap, Icon::Minimap, "Minimap", true),
    Tool(
        Action::ToggleEditing,
        Icon::Pencil,
        "Edit Annotations",
        true,
    ),
];

/// The window's top strip, `height` tall, as a title bar: dragging it moves the window.
/// Before any panel, so that the toolbar's buttons, added later, take the clicks on them.
/// Whether it was double-clicked, for the window to zoom (or what the system says).
pub fn drag_strip(ui: &mut Ui, height: f32) -> bool {
    let mut rect = ui.max_rect();
    rect.set_height(height);
    let strip = ui.interact(
        rect,
        ui.scope_id().with("title bar"),
        Sense::click_and_drag(),
    );
    if strip.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    strip.double_clicked()
}

/// Draws the toolbar at the top of what is left of `ui`: after the sidebar, before the
/// other panels. The action of a clicked button.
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
        .frame(Frame::NONE.fill(ui.visuals().panel_fill))
        .show(ui, |ui| {
            let rect = ui.max_rect();
            let size = vec2(BUTTON.x, BUTTON.y.min(bar.height - 2.0 * BUTTON_MARGIN));
            // On the window buttons' middle, which is the bar's.
            let y = rect.top() + bar.height / 2.0 - size.y / 2.0;
            // At the sidebar's right edge, in its top strip, or after the window buttons
            // without a sidebar (when the bar starts at the window's left edge).
            let window_left = ui.ctx().content_rect().left();
            let sidebar = rect.left() > window_left + 0.5;
            let leading = LEADING.len() as f32;
            let width = leading * size.x + (leading - 1.0) * SPACING;
            let mut x = if sidebar {
                // Outside the bar, so it may draw there.
                ui.set_clip_rect(ui.ctx().content_rect());
                rect.left() - GAP - width
            } else {
                window_left + bar.left + GAP
            };
            for tool in &LEADING {
                let button = Rect::from_min_size(pos2(x, y), size);
                if tool_button(ui, button, tool, state, platform) {
                    clicked = Some(tool.0);
                }
                x += size.x + SPACING;
            }
            let mut x = rect.right() - GAP;
            for tool in &TRAILING {
                x -= size.x;
                let button = Rect::from_min_size(pos2(x, y), size);
                if tool_button(ui, button, tool, state, platform) {
                    clicked = Some(tool.0);
                }
                x -= SPACING;
            }
        });
    clicked
}

/// A toolbar button in `rect`: framed while hovered or pressed, and while its action is on
/// if it shows that. Whether it was clicked.
fn tool_button(
    ui: &mut Ui,
    rect: Rect,
    Tool(action, icon, name, toggle): &Tool,
    state: &dyn MenuState,
    platform: Platform,
) -> bool {
    let enabled = state.enabled(*action);
    let on = *toggle && state.checked(*action).unwrap_or(false);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, ui.scope_id().with(name), sense);
    response.widget_info(|| {
        if *toggle {
            WidgetInfo::selected(Role::CheckBox, enabled, on, *name)
        } else {
            WidgetInfo::labeled(Role::Button, enabled, *name)
        }
    });
    let visuals = ui.visuals();
    let fill = if enabled && response.is_pointer_button_down_on() {
        visuals.widgets.active.weak_bg_fill
    } else if enabled && response.hovered() {
        visuals.widgets.hovered.weak_bg_fill
    } else if on {
        visuals.widgets.inactive.weak_bg_fill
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
    draw_icon(painter, *icon, rect.center(), Stroke::new(1.3, color));
    let shortcut = Keymap::chord(*action)
        .map(|c| format!(" ({})", c.display(platform)))
        .unwrap_or_default();
    response
        .on_hover_text(format!("{name}{shortcut}"))
        .clicked()
}

/// `icon`, 18 points wide, around `c`.
fn draw_icon(painter: &Painter, icon: Icon, c: Pos2, stroke: Stroke) {
    let frame = crisp_frame(painter.pixels_per_point(), c, vec2(18.0, 14.0));
    let c = frame.center();
    match icon {
        Icon::Sidebar => {
            painter.rect_stroke(frame, 3.0, stroke, StrokeKind::Middle);
            let x = frame.left() + 6.0;
            painter.vline(x, frame.y_range().shrink(0.5), stroke);
        }
        Icon::Minimap => {
            painter.rect_stroke(frame, 3.0, stroke, StrokeKind::Middle);
            let y = frame.bottom() - 5.0;
            painter.hline(frame.x_range(), y, stroke);
            let view = Rect::from_min_max(
                pos2(c.x - 1.0, y + 1.5),
                pos2(c.x + 4.0, frame.bottom() - 1.5),
            );
            painter.rect_filled(view, 0.5, stroke.color);
        }
        Icon::Pencil => {
            let along = vec2(FRAC_1_SQRT_2, -FRAC_1_SQRT_2);
            let across = vec2(FRAC_1_SQRT_2, FRAC_1_SQRT_2) * 2.4;
            // Its tip and its far corner as far from `c`, so it sits in the middle.
            let tip = c + vec2(-7.5, 7.5);
            let start = tip + along * 4.5;
            let end = tip + along * 18.8;
            painter.add(Shape::closed_line(
                vec![
                    tip,
                    start + across,
                    end + across,
                    end - across,
                    start - across,
                ],
                stroke,
            ));
            let band = end - along * 3.5;
            painter.line_segment([band + across, band - across], stroke);
        }
        Icon::Info => {
            painter.circle_stroke(c, 8.0, stroke);
            painter.circle_filled(c + vec2(0.0, -3.6), 1.1, stroke.color);
            painter.line_segment(
                [c + vec2(0.0, -0.8), c + vec2(0.0, 4.6)],
                Stroke::new(1.6, stroke.color),
            );
        }
    }
}

/// A rect about `size` around `c` whose edges lie on pixel centers, as egui puts thin
/// strokes, and which stays centered on `c` (to the nearest half pixel). egui would move each
/// edge to a pixel center on its own, the left one right and the top one up, say, so the
/// icon would sit half a pixel off its button's center.
fn crisp_frame(pixels_per_point: f32, c: Pos2, size: Vec2) -> Rect {
    let half_pixel = |v: f32| (v * pixels_per_point * 2.0).round() / (pixels_per_point * 2.0);
    let pixel_center = |v: f32| ((v * pixels_per_point - 0.5).round() + 0.5) / pixels_per_point;
    let center = pos2(half_pixel(c.x), half_pixel(c.y));
    let min = pos2(
        pixel_center(center.x - size.x / 2.0),
        pixel_center(center.y - size.y / 2.0),
    );
    Rect::from_min_max(min, center + (center - min))
}
