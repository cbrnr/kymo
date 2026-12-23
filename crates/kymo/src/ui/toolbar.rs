//! Toolbar buttons: what each does, its icon, and how it looks and responds. The icons look
//! like the SF Symbols macOS's own toolbars use, drawn here (SF Symbols may only be used on
//! Apple's systems). [`crate::ui::title_bar`] lays the buttons out on macOS, [`panel`]
//! elsewhere, with the menu button at its left end while the menu bar is hidden.

use std::f32::consts::FRAC_1_SQRT_2;

use eframe::egui::containers::menu::MenuConfig;
use eframe::egui::{
    self, Color32, CornerRadius, Frame, Id, Painter, Popup, Pos2, Rangef, Rect, Response, Sense,
    SetOpenCommand, Shape, Stroke, StrokeKind, Ui, UiKind, UiStackInfo, Vec2, WidgetInfo,
    accesskit::Role, pos2, vec2,
};

use crate::action::Action;
use crate::keymap::{Keymap, Platform};
use crate::ui::menus::{MenuState, egui_menus};
use crate::ui::theme;

/// The toolbar's height on Windows and Linux: that of macOS's title bar with a compact
/// toolbar, where the buttons are there.
pub const HEIGHT: f32 = 38.0;

/// What screen readers call the toolbar.
pub const LABEL: &str = "Toolbar";

/// The room between the bar's ends (or the window buttons, or the sidebar's edge) and the
/// buttons.
pub const GAP: f32 = 10.0;

/// A button's size, in points; lower in a lower bar.
pub const BUTTON: Vec2 = vec2(32.0, 28.0);

/// The room between the bar's top or bottom and a button, at the least.
pub const BUTTON_MARGIN: f32 = 3.0;

/// The room between the buttons of a group.
pub const SPACING: f32 = 2.0;

/// The room between groups of buttons.
pub const GROUP_GAP: f32 = 12.0;

/// What a button shows, after the SF Symbol named.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    /// `sidebar.left`
    Sidebar,
    /// `minus.magnifyingglass`
    ZoomOut,
    /// `plus.magnifyingglass`
    ZoomIn,
    /// `waveform.badge.minus`
    ScaleDown,
    /// `waveform.badge.plus`
    ScaleUp,
    /// A two-headed vertical arrow between two lines, as `arrow.up.and.down` fitted to a
    /// height.
    AutoScale,
    /// `ruler`
    PaperScale,
    /// What a band-pass filter lets pass, by frequency: a flat top between two slopes.
    Filters,
    /// `pencil`
    Pencil,
    /// `rectangle.bottomthird.inset.filled`, with the view in the strip.
    Minimap,
    /// `info.circle`
    Info,
    /// `line.3.horizontal`
    Menu,
}

/// A toolbar button: its action, icon and name, and whether it shows its action's state,
/// framed while it is on (a sidebar button doesn't, as macOS's don't).
#[derive(Clone, Copy, Debug)]
pub struct Tool {
    pub action: Action,
    pub icon: Icon,
    pub name: &'static str,
    pub toggle: bool,
}

const fn tool(action: Action, icon: Icon, name: &'static str, toggle: bool) -> Tool {
    Tool {
        action,
        icon,
        name,
        toggle,
    }
}

/// The sidebar button, at the bar's left.
pub const SIDEBAR: Tool = tool(Action::ToggleSidebar, Icon::Sidebar, "Sidebar", false);

/// The menu button, at the bar's left end while the menu bar is hidden (Windows, Linux),
/// where the menu bar's menus begin; theirs open to its right, inside the window.
pub const MENU: Tool = tool(Action::ShowMenu, Icon::Menu, "Menu", false);

/// The menu button's menu, holding the menu bar's menus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuButton {
    /// The menus of `Platform`, drawn by egui below the button (Linux).
    Egui(Platform),
    /// The system's (Windows): pressing the button asks for it with [`Action::ShowMenu`],
    /// below the button's rect, which [`panel`] returns.
    Native,
}

/// The id of the menu button's menu, drawn by egui: [`Action::ShowMenu`] (F10) opens it
/// with [`Popup::toggle_id`].
pub fn menu_id() -> Id {
    Id::unique("kymo toolbar menu")
}

/// The other buttons, in groups, left to right; shown with a recording. At the bar's right
/// end on macOS, as in macOS's own apps; after the sidebar button elsewhere, as toolbars are
/// there.
pub const GROUPS: [&[Tool]; 4] = [
    &[
        tool(Action::ZoomOut, Icon::ZoomOut, "Zoom Out", false),
        tool(Action::ZoomIn, Icon::ZoomIn, "Zoom In", false),
    ],
    &[
        tool(Action::ScaleDown, Icon::ScaleDown, "Scale Down", false),
        tool(Action::ScaleUp, Icon::ScaleUp, "Scale Up", false),
        tool(Action::AutoScale, Icon::AutoScale, "Auto Scale", false),
        tool(
            Action::TogglePaperScale,
            Icon::PaperScale,
            "Paper Scale",
            true,
        ),
        tool(Action::ToggleFilters, Icon::Filters, "Apply Filters", true),
    ],
    &[
        tool(
            Action::ToggleEditing,
            Icon::Pencil,
            "Edit Annotations",
            true,
        ),
        tool(Action::ToggleMinimap, Icon::Minimap, "Minimap", true),
    ],
    &[tool(
        Action::RecordingInfo,
        Icon::Info,
        "Recording Info",
        false,
    )],
];

/// The width of `groups` of buttons `width` wide, side by side.
fn groups_width(groups: &[&[Tool]], width: f32) -> f32 {
    let buttons: usize = groups.iter().map(|group| group.len()).sum();
    let spacings = buttons.saturating_sub(groups.len());
    buttons as f32 * width
        + spacings as f32 * SPACING
        + groups.len().saturating_sub(1) as f32 * GROUP_GAP
}

/// Draws the groups of [`GROUPS`] that fit between `left` and `right`, ending at `right`,
/// their buttons `size` large, `y` their top: the first groups are left out where they
/// don't fit. The action of a clicked button, and where the buttons drawn begin (`right`
/// without any).
pub fn trailing(
    ui: &mut Ui,
    left: f32,
    right: f32,
    y: f32,
    size: Vec2,
    state: &dyn MenuState,
    platform: Platform,
) -> (Option<Action>, f32) {
    let room = right - left;
    let first = (0..GROUPS.len())
        .find(|&i| groups_width(&GROUPS[i..], size.x) <= room)
        .unwrap_or(GROUPS.len());
    let shown = &GROUPS[first..];
    let start = right - groups_width(shown, size.x);
    (groups(ui, shown, start, y, size, state, platform), start)
}

/// Draws the groups of [`GROUPS`] that fit between `left` and `right`, from `left`, their
/// buttons `size` large, `y` their top: the last groups are left out where they don't fit.
/// The action of a clicked button.
pub fn leading(
    ui: &mut Ui,
    left: f32,
    right: f32,
    y: f32,
    size: Vec2,
    state: &dyn MenuState,
    platform: Platform,
) -> Option<Action> {
    let room = right - left;
    let count = (0..=GROUPS.len())
        .rev()
        .find(|&n| groups_width(&GROUPS[..n], size.x) <= room)
        .unwrap_or(0);
    groups(ui, &GROUPS[..count], left, y, size, state, platform)
}

/// The toolbar on Windows and Linux, where the title bar is the system's: a bar across the
/// window's top, under the menu bar if it is shown, in the main area's color, a line under
/// it, as tall as macOS's. With a `menu`, the menu button at its left end; then the
/// sidebar button; with a `recording`, the other buttons after it. The action of a clicked
/// button or menu item, and the menu button's rect.
pub fn panel(
    ui: &mut Ui,
    recording: bool,
    menu: Option<MenuButton>,
    state: &dyn MenuState,
    platform: Platform,
) -> (Option<Action>, Option<Rect>) {
    egui::Panel::top("toolbar")
        .exact_size(HEIGHT)
        .resizable(false)
        // The sidebar below it has a color of its own.
        .show_separator_line(true)
        .frame(Frame::NONE.fill(theme::content_fill(ui.visuals())))
        .show(ui, |ui| {
            // One toolbar for screen readers, its buttons in it.
            ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                node.set_role(Role::Toolbar);
                node.set_label(LABEL);
            });
            let rect = ui.max_rect();
            let y = rect.top() + (HEIGHT - BUTTON.y) / 2.0;
            let menu_rect = menu.map(|_| Rect::from_min_size(pos2(rect.left() + GAP, y), BUTTON));
            let left = menu_rect.map_or(rect.left() + GAP, |r| r.right() + GROUP_GAP);
            let sidebar = Rect::from_min_size(pos2(left, y), BUTTON);
            let mut clicked = None;
            if let (Some(menu), Some(menu_rect)) = (menu, menu_rect) {
                clicked = menu_button(ui, menu_rect, menu, state, platform);
            }
            if button(ui, sidebar, &SIDEBAR, state, platform) {
                clicked = Some(SIDEBAR.action);
            }
            if recording {
                let left = sidebar.right() + GROUP_GAP;
                let action = leading(ui, left, rect.right() - GAP, y, BUTTON, state, platform);
                clicked = clicked.or(action);
            }
            (clicked, menu_rect)
        })
        .inner
}

/// The menu button in `rect`, and its menu if egui draws it: the action of a clicked item,
/// or [`Action::ShowMenu`] for the system's menu.
fn menu_button(
    ui: &mut Ui,
    rect: Rect,
    menu: MenuButton,
    state: &dyn MenuState,
    platform: Platform,
) -> Option<Action> {
    let (response, clicked) = button_response(ui, rect, &MENU, state, platform);
    let MenuButton::Egui(menus) = menu else {
        return clicked.then_some(MENU.action);
    };
    // As egui's menu buttons open theirs, but with an id F10 opens it by, and by clicks
    // only while the button is enabled.
    let config = MenuConfig::find(ui);
    Popup::menu(&response)
        .id(menu_id())
        .open_memory(clicked.then_some(SetOpenCommand::Toggle))
        .close_behavior(config.close_behavior)
        .style(config.style.clone())
        .info(UiStackInfo::new(UiKind::Menu).with_tag_value(MenuConfig::MENU_CONFIG_TAG, config))
        .show(|ui| egui_menus(ui, menus, state))
        .and_then(|inner| inner.inner)
}

/// Draws `groups` left to right from `left`, their buttons `size` large, `y` their top.
/// The action of a clicked button.
fn groups(
    ui: &mut Ui,
    groups: &[&[Tool]],
    left: f32,
    y: f32,
    size: Vec2,
    state: &dyn MenuState,
    platform: Platform,
) -> Option<Action> {
    let mut clicked = None;
    let mut x = left;
    for group in groups {
        for tool in *group {
            let rect = Rect::from_min_size(pos2(x, y), size);
            if button(ui, rect, tool, state, platform) {
                clicked = Some(tool.action);
            }
            x += size.x + SPACING;
        }
        x += GROUP_GAP - SPACING;
    }
    clicked
}

/// The button of `tool` in `rect`: framed while hovered or pressed, and while its action is
/// on if it shows that; grayed out while its menu item is. Whether it was clicked. Pressing
/// it never drags the window.
pub fn button(
    ui: &mut Ui,
    rect: Rect,
    tool: &Tool,
    state: &dyn MenuState,
    platform: Platform,
) -> bool {
    button_response(ui, rect, tool, state, platform).1
}

/// [`button`], with its response.
fn button_response(
    ui: &mut Ui,
    rect: Rect,
    tool: &Tool,
    state: &dyn MenuState,
    platform: Platform,
) -> (Response, bool) {
    let enabled = state.enabled(tool.action);
    let on = tool.toggle && state.checked(tool.action).unwrap_or(false);
    // Drags too, disabled as well, so that pressing it and moving doesn't drag the strip
    // below it, and the window with it: egui hands a drag on a button that only clicks to
    // the drag widget underneath. Never focused, as toolbar buttons aren't.
    let response = ui.interact(
        rect,
        ui.scope_id().with(tool.name),
        Sense::CLICK | Sense::DRAG,
    );
    response.widget_info(|| {
        if tool.toggle {
            WidgetInfo::selected(Role::CheckBox, enabled, on, tool.name)
        } else {
            WidgetInfo::labeled(Role::Button, enabled, tool.name)
        }
    });
    let visuals = ui.visuals();
    let hovered = enabled && response.hovered();
    let fill = if enabled && response.is_pointer_button_down_on() {
        visuals.widgets.active.weak_bg_fill
    } else if on {
        on_fill(visuals.dark_mode, hovered)
    } else if hovered {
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
    draw_icon(painter, tool.icon, rect.center(), Stroke::new(1.3, color));
    let shortcut = Keymap::chord(tool.action)
        .map(|c| format!(" ({})", c.display(platform)))
        .unwrap_or_default();
    let clicked = enabled && response.clicked();
    (
        response.on_hover_text(format!("{}{shortcut}", tool.name)),
        clicked,
    )
}

/// The fill of a button whose action is on, `hovered` or not: a gray that stands out from
/// the bar's color ([`theme::content_fill`]) more than a hovered button's does, as the
/// widgets' own fills don't (white controls on a white bar in light mode).
fn on_fill(dark_mode: bool, hovered: bool) -> Color32 {
    match (dark_mode, hovered) {
        (false, false) => Color32::from_gray(224),
        (false, true) => Color32::from_gray(214),
        (true, false) => Color32::from_gray(60),
        (true, true) => Color32::from_gray(72),
    }
}

/// `icon`, about 18 points wide, around `c`.
pub fn draw_icon(painter: &Painter, icon: Icon, c: Pos2, stroke: Stroke) {
    let pixels_per_point = painter.pixels_per_point();
    let frame = crisp_frame(pixels_per_point, c, vec2(18.0, 14.0));
    let c = frame.center();
    match icon {
        Icon::Sidebar => {
            // A window with a sidebar holding three short lines at its top, as rows of a
            // list.
            painter.rect_stroke(frame, 3.0, stroke, StrokeKind::Middle);
            let x = frame.left() + 7.0;
            painter.vline(x, frame.y_range().shrink(0.5), stroke);
            let row = Rangef::new(frame.left() + 2.0, x - 2.0);
            for i in 0..3 {
                let y = pixel_center(pixels_per_point, frame.top() + 3.0 + 2.5 * i as f32);
                painter.hline(row, y, stroke);
            }
        }
        Icon::ZoomOut | Icon::ZoomIn => {
            // The lens and its handle span 15 points, centered on `c`.
            let radius = 6.0;
            let lens = c + vec2(-1.5, -1.5);
            painter.circle_stroke(lens, radius, stroke);
            let along = vec2(FRAC_1_SQRT_2, FRAC_1_SQRT_2);
            painter.line_segment(
                [lens + along * (radius + 0.5), c + vec2(7.5, 7.5)],
                Stroke::new(stroke.width * 1.6, stroke.color),
            );
            let lens = pos2(
                pixel_center(pixels_per_point, lens.x),
                pixel_center(pixels_per_point, lens.y),
            );
            painter.hline(Rangef::new(lens.x - 3.0, lens.x + 3.0), lens.y, stroke);
            if icon == Icon::ZoomIn {
                painter.vline(lens.x, Rangef::new(lens.y - 3.0, lens.y + 3.0), stroke);
            }
        }
        Icon::ScaleDown | Icon::ScaleUp => {
            // Bars of a level meter, clear of the badge at the bottom right.
            let bar = |x: f32, top: f32, bottom: f32| {
                let x = pixel_center(pixels_per_point, c.x + x);
                let rect =
                    Rect::from_min_max(pos2(x - 0.8, c.y + top), pos2(x + 0.8, c.y + bottom));
                painter.rect_filled(rect, 0.8, stroke.color);
            };
            bar(-8.0, -3.0, 3.0);
            bar(-4.5, -6.5, 6.5);
            bar(-1.0, -8.0, 5.0);
            bar(2.5, -5.5, -1.5);
            let badge = pos2(
                pixel_center(pixels_per_point, c.x + 4.5),
                pixel_center(pixels_per_point, c.y + 4.0),
            );
            painter.circle_stroke(badge, 4.5, stroke);
            painter.hline(Rangef::new(badge.x - 2.5, badge.x + 2.5), badge.y, stroke);
            if icon == Icon::ScaleUp {
                painter.vline(badge.x, Rangef::new(badge.y - 2.5, badge.y + 2.5), stroke);
            }
        }
        Icon::AutoScale => {
            let x = pixel_center(pixels_per_point, c.x);
            let (top, bottom) = (
                pixel_center(pixels_per_point, c.y - 7.5),
                pixel_center(pixels_per_point, c.y + 7.5),
            );
            let line = Rangef::new(x - 5.0, x + 5.0);
            painter.hline(line, top, stroke);
            painter.hline(line, bottom, stroke);
            let (tip_top, tip_bottom) = (top + 2.0, bottom - 2.0);
            painter.vline(x, Rangef::new(tip_top, tip_bottom), stroke);
            for (tip, back) in [(tip_top, 3.0), (tip_bottom, -3.0)] {
                painter.add(Shape::line(
                    vec![
                        pos2(x - 3.0, tip + back),
                        pos2(x, tip),
                        pos2(x + 3.0, tip + back),
                    ],
                    stroke,
                ));
            }
        }
        Icon::PaperScale => {
            // A ruler, its ticks hanging from its top edge: longer every second one.
            let ruler = crisp_frame(pixels_per_point, c, vec2(18.0, 10.0));
            painter.rect_stroke(ruler, 1.5, stroke, StrokeKind::Middle);
            for i in 1..6 {
                let x = pixel_center(pixels_per_point, ruler.left() + 3.0 * i as f32);
                let length = if i % 2 == 0 { 5.0 } else { 3.0 };
                painter.vline(x, Rangef::new(ruler.top(), ruler.top() + length), stroke);
            }
        }
        Icon::Filters => {
            // Each slope half a cosine, from the bottom to the top and back.
            const STEPS: usize = 12;
            let (top, bottom) = (
                pixel_center(pixels_per_point, c.y - 5.5),
                pixel_center(pixels_per_point, c.y + 5.5),
            );
            let slope = (0..=STEPS).map(|i| {
                let t = i as f32 / STEPS as f32;
                let up = (1.0 - (t * std::f32::consts::PI).cos()) / 2.0;
                (9.0 - 6.0 * t, bottom + (top - bottom) * up)
            });
            let left = slope.clone().map(|(x, y)| pos2(c.x - x, y));
            let right = slope.rev().map(|(x, y)| pos2(c.x + x, y));
            painter.add(Shape::line(left.chain(right).collect(), stroke));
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
        Icon::Minimap => {
            // A window with a strip at its bottom, the view a filled box in it.
            painter.rect_stroke(frame, 3.0, stroke, StrokeKind::Middle);
            let y = frame.bottom() - 5.0;
            painter.hline(frame.x_range(), y, stroke);
            let view = Rect::from_min_max(
                pos2(c.x - 1.0, y + 1.5),
                pos2(c.x + 4.0, frame.bottom() - 1.5),
            );
            painter.rect_filled(view, 0.5, stroke.color);
        }
        Icon::Menu => {
            // Three lines 16 points wide, 5 apart.
            let line = Rangef::new(c.x - 8.0, c.x + 8.0);
            for dy in [-5.0, 0.0, 5.0] {
                painter.hline(line, pixel_center(pixels_per_point, c.y + dy), stroke);
            }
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
