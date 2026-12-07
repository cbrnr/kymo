//! Keyboard focus that stays in its window, as in the system's windows: Tab and Shift+Tab
//! go round the controls of the window that has the focus, and the arrow keys move between
//! them, never out of it into the sidebar or another window.
//!
//! egui takes Tab to the next control drawn in the frame, wherever it is, and an arrow key
//! to the nearest control in its direction on screen, and limits neither to a window
//! (only to a modal dialog, which also keeps clicks from what is behind it). So while the
//! focus is in one of the windows over the recording ([`Overlay`]), [`keep_in_window`] moves
//! it instead. The controls of a window's title bar (its close button, and egui's title
//! bar itself, which takes clicks) are left out, as the system leaves out its own.

use eframe::egui::{self, Context, Event, FocusDirection, Id, Key, LayerId, Order, Rect, Vec2};

use super::{Overlay, theme};

/// Moves the focus for this frame's Tab, Shift+Tab and arrow keys while it is in one of the
/// windows over the recording, round that window's controls, and keeps egui from moving it.
/// Call it at the start of the frame, before any control is shown.
pub fn keep_in_window(ctx: &Context) {
    let Some(mut focused) = ctx.memory(|m| m.focused()) else {
        return;
    };
    let Some(layer) = ctx.viewport(|v| v.prev_pass.widgets.get(focused).map(|w| w.layer_id)) else {
        return;
    };
    if !Overlay::ALL
        .iter()
        .any(|o| LayerId::new(Order::Middle, o.id()) == layer)
    {
        return;
    }
    // A text field keeps the arrow keys, to move its cursor; egui doesn't move the focus with
    // them.
    let arrows = !ctx.text_edit_focused();
    let moves: Vec<FocusDirection> = ctx.input(|i| {
        i.events
            .iter()
            .filter_map(|event| match event {
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => direction(*key, *modifiers, arrows),
                _ => None,
            })
            .collect()
    });
    if moves.is_empty() {
        return;
    }
    let controls = controls(ctx, layer);
    let start = focused;
    for to in moves {
        if let Some(next) = step(&controls, focused, to) {
            focused = next;
        }
    }
    ctx.memory_mut(|m| {
        m.move_focus(FocusDirection::None);
        if focused != start {
            m.request_focus(focused);
        }
    });
}

/// Where `key` with `modifiers` moves the focus, as egui takes it: arrows only if `arrows`.
fn direction(key: Key, modifiers: egui::Modifiers, arrows: bool) -> Option<FocusDirection> {
    match key {
        Key::Tab if !modifiers.any() => Some(FocusDirection::Next),
        Key::Tab if modifiers.shift_only() => Some(FocusDirection::Previous),
        Key::ArrowUp if arrows && !modifiers.any() => Some(FocusDirection::Up),
        Key::ArrowDown if arrows && !modifiers.any() => Some(FocusDirection::Down),
        Key::ArrowLeft if arrows && !modifiers.any() => Some(FocusDirection::Left),
        Key::ArrowRight if arrows && !modifiers.any() => Some(FocusDirection::Right),
        _ => None,
    }
}

/// The controls on the window `layer` that take the focus, in the order they were shown
/// last frame (egui's Tab order), without those of its title bar.
fn controls(ctx: &Context, layer: LayerId) -> Vec<(Id, Rect)> {
    let window = ctx.memory(|m| m.area_rect(layer.id));
    let stroke = ctx.global_style().visuals.window_stroke.width;
    let title_bottom = window.map(|w| w.top() + stroke + theme::title_height(ctx));
    ctx.viewport(|v| {
        v.prev_pass
            .widgets
            .get_layer(layer)
            .filter(|w| w.enabled && w.sense.is_focusable())
            .filter(|w| title_bottom.is_none_or(|bottom| w.rect.center().y > bottom))
            .map(|w| (w.id, w.rect))
            .collect()
    })
}

/// The control the focus moves to from `from` in direction `to`, among `controls`: Tab
/// goes round them, an arrow to the nearest one in its direction, if any.
fn step(controls: &[(Id, Rect)], from: Id, to: FocusDirection) -> Option<Id> {
    let n = controls.len();
    let at = controls.iter().position(|(id, _)| *id == from);
    match to {
        // From a control left out (the title bar's), to the first or the last.
        FocusDirection::Next if n > 0 => Some(controls[at.map_or(0, |i| (i + 1) % n)].0),
        FocusDirection::Previous if n > 0 => {
            Some(controls[at.map_or(n - 1, |i| (i + n - 1) % n)].0)
        }
        FocusDirection::Up => nearest(controls, at?, Vec2::UP),
        FocusDirection::Down => nearest(controls, at?, Vec2::DOWN),
        FocusDirection::Left => nearest(controls, at?, Vec2::LEFT),
        FocusDirection::Right => nearest(controls, at?, Vec2::RIGHT),
        FocusDirection::Next | FocusDirection::Previous | FocusDirection::None => None,
    }
}

/// The control nearest to `controls[from]` in `direction`, scored as egui scores them: within
/// 45° of the direction, by distance over the angle's cosine squared.
fn nearest(controls: &[(Id, Rect)], from: usize, direction: Vec2) -> Option<Id> {
    /// How far `a` is from `b` along an axis: none if they overlap by half the shorter.
    fn apart(a: egui::Rangef, b: egui::Rangef) -> f32 {
        if a.intersection(b).span() >= 0.5 * b.span().min(a.span()) {
            0.0
        } else {
            a.center() - b.center()
        }
    }
    let (_, current) = controls[from];
    controls
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != from)
        .filter_map(|(_, (id, rect))| {
            let to = egui::vec2(
                apart(rect.x_range(), current.x_range()),
                apart(rect.y_range(), current.y_range()),
            );
            let cos = to.normalized().dot(direction);
            (cos >= 0.5_f32.sqrt()).then(|| (*id, to.length() / (cos * cos)))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}
