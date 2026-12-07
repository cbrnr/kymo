//! The window that has the keyboard, and keyboard focus that stays in it, as in the
//! system's apps.
//!
//! One window is active at a time ([`Windows`]): the main window or one of the windows over
//! the recording ([`Overlay`]). A window becomes active when it opens or is clicked; when it
//! closes, the one active before it is again. The active window gets the keys: Esc and Close
//! close it, and while it is one over the recording, the viewer leaves keys without ⌘ (Ctrl)
//! to it. Each window keeps its own focus: Tab and Shift+Tab go round the active window's
//! controls, and in a window over the recording the arrow keys move between them, never into
//! another window; a window that becomes active again gets back the control it had.
//!
//! egui takes Tab to the next control drawn in the frame, wherever it is, and an arrow key
//! to the nearest control in its direction on screen, and limits neither to a window (only
//! to a modal dialog, which also keeps clicks from what is behind it), so [`Windows`] moves
//! the focus instead. The controls of a window's title bar (its close button, and egui's
//! title bar itself, which takes clicks) are left out, as the system leaves out its own.
//! In the main window, the arrow keys are left to egui, which knows the controls that keep
//! them (the start screen's list).

use std::collections::HashMap;

use eframe::egui::{self, Context, Event, FocusDirection, Id, Key, LayerId, Order, Rect, Vec2};

use super::{Overlay, theme};

/// A window: the main window (`None`) or one over the recording.
pub type Window = Option<Overlay>;

/// Which window is active, and the control each inactive one had.
#[derive(Debug)]
pub struct Windows {
    /// The windows, in the order they were last active, the active one last; the main
    /// window is always among them.
    recent: Vec<Window>,
    /// The windows over the recording that were open last frame.
    open: Vec<Overlay>,
    /// The control each window had when it last stopped being active.
    focus: HashMap<Window, Id>,
    /// The control to give back to the window a press made active, once the click is over:
    /// egui takes the focus from a control at a click beside it.
    restore: Option<(Window, Id)>,
}

impl Default for Windows {
    fn default() -> Windows {
        Windows {
            recent: vec![None],
            open: Vec::new(),
            focus: HashMap::new(),
            restore: None,
        }
    }
}

impl Windows {
    /// The active window.
    pub fn active(&self) -> Window {
        self.recent.last().copied().flatten()
    }

    /// Makes `window` the active one (a window chosen again from a menu).
    pub fn activate(&mut self, window: Window) {
        self.recent.retain(|w| *w != window);
        self.recent.push(window);
    }

    /// Follows this frame's windows over the recording, `open`, and the mouse: a window
    /// that opened or was pressed becomes active, a press anywhere else in the main window
    /// makes that active, and a window that closed hands back to the one active before it.
    /// The focus goes with it. Then moves the focus for this frame's Tab, Shift+Tab and
    /// arrow keys round the active window's controls. Call it at the start of the frame,
    /// before any control is shown.
    pub fn begin_frame(&mut self, ctx: &Context, open: &[Overlay]) {
        let before = self.active();
        self.recent.retain(|w| w.is_none_or(|o| open.contains(&o)));
        self.focus
            .retain(|w, _| w.is_none_or(|o| open.contains(&o)));
        for &overlay in open {
            if !self.open.contains(&overlay) {
                self.activate(Some(overlay));
            }
        }
        self.open = open.to_vec();
        let modal = ctx.memory(|m| m.top_modal_layer()).is_some();
        let pressed = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()));
        if !modal && let Some(Some(pos)) = pressed {
            match ctx.layer_id_at(pos) {
                Some(layer) => {
                    if let Some(window) = window_of_layer(layer) {
                        self.activate(window);
                    }
                }
                // The panels aren't areas.
                None => self.activate(None),
            }
        }
        let after = self.active();
        let pressing = matches!(pressed, Some(Some(_)));
        if after != before {
            // After a press, once its click is over (below).
            self.hand_focus(ctx, after, !pressing);
        }
        // egui takes the focus at a press or a click (the release) beside the control.
        let clicking = ctx
            .input(|i| i.pointer.any_down() || i.pointer.any_pressed() || i.pointer.any_released());
        if after != before && pressing {
            self.restore = self.focus.get(&after).map(|&id| (after, id));
        } else if !clicking && let Some((window, id)) = self.restore.take() {
            // Unless the press gave the focus to a control of its own (a text field).
            if window == after && ctx.memory(|m| m.focused()).is_none() {
                ctx.memory_mut(|m| m.request_focus(id));
            }
        }
        if !modal {
            self.keep_in_window(ctx);
        }
    }

    /// Takes the focus from the window that has it, for when it is active again, and, if
    /// `give`, gives `to` the control it had, unless it has the focus already (a field
    /// focused as its window opens).
    fn hand_focus(&mut self, ctx: &Context, to: Window, give: bool) {
        if let Some(focused) = ctx.memory(|m| m.focused()) {
            match window_of(ctx, focused) {
                Some(window) if window == to => return,
                Some(window) => {
                    self.focus.insert(window, focused);
                    ctx.memory_mut(|m| m.surrender_focus(focused));
                }
                // In a popup or menu.
                None => return,
            }
        }
        if give && let Some(&id) = self.focus.get(&to) {
            ctx.memory_mut(|m| m.request_focus(id));
        }
    }

    /// Moves the focus for this frame's Tab, Shift+Tab and (in a window over the recording)
    /// arrow keys round the active window's controls, and keeps egui from moving it.
    fn keep_in_window(&self, ctx: &Context) {
        let window = self.active();
        let focused = ctx.memory(|m| m.focused());
        // Focus in a popup or menu, or one left in another window, moves as egui moves it.
        if let Some(focused) = focused
            && window_of(ctx, focused) != Some(window)
        {
            return;
        }
        // A text field keeps the arrow keys, to move its cursor; egui doesn't move the focus
        // with them.
        let arrows = window.is_some() && !ctx.text_edit_focused();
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
        let controls = controls(ctx, window);
        let mut to = focused;
        for direction in moves {
            if let Some(next) = step(&controls, to, direction) {
                to = Some(next);
            }
        }
        ctx.memory_mut(|m| {
            m.move_focus(FocusDirection::None);
            if let Some(to) = to
                && Some(to) != focused
            {
                m.request_focus(to);
            }
        });
    }
}

/// The window a layer belongs to: its own for a window over the recording, the main
/// window for the panels and its other areas; `None` for popups, menus and tooltips.
fn window_of_layer(layer: LayerId) -> Option<Window> {
    match layer.order {
        Order::Middle => Some(Overlay::ALL.into_iter().find(|o| o.id() == layer.id)),
        Order::Background => Some(None),
        _ => None,
    }
}

/// The window of the control `id`, as shown last frame; `None` in a popup or menu, or not
/// shown.
fn window_of(ctx: &Context, id: Id) -> Option<Window> {
    let layer = ctx.viewport(|v| v.prev_pass.widgets.get(id).map(|w| w.layer_id))?;
    window_of_layer(layer)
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

/// The controls of `window` that take the focus, in the order they were shown last frame
/// (egui's Tab order), without those of a title bar.
fn controls(ctx: &Context, window: Window) -> Vec<(Id, Rect)> {
    let layers: Vec<LayerId> = match window {
        Some(overlay) => vec![LayerId::new(Order::Middle, overlay.id())],
        // The panels, then the main window's areas, back to front.
        None => std::iter::once(LayerId::background())
            .chain(ctx.memory(|m| {
                m.layer_ids()
                    .filter(|&l| window_of_layer(l) == Some(None) && l != LayerId::background())
                    .collect::<Vec<_>>()
            }))
            .collect(),
    };
    let title_bottom = window.and_then(|overlay| {
        let rect = ctx.memory(|m| m.area_rect(overlay.id()))?;
        let stroke = ctx.global_style().visuals.window_stroke.width;
        Some(rect.top() + stroke + theme::title_height(ctx))
    });
    ctx.viewport(|v| {
        layers
            .iter()
            .flat_map(|&layer| v.prev_pass.widgets.get_layer(layer))
            .filter(|w| w.enabled && w.sense.is_focusable())
            .filter(|w| title_bottom.is_none_or(|bottom| w.rect.center().y > bottom))
            .map(|w| (w.id, w.rect))
            .collect()
    })
}

/// The control the focus moves to from `from` in direction `to`, among `controls`: Tab
/// goes round them, an arrow to the nearest one in its direction, if any.
fn step(controls: &[(Id, Rect)], from: Option<Id>, to: FocusDirection) -> Option<Id> {
    let n = controls.len();
    let at = from.and_then(|from| controls.iter().position(|(id, _)| *id == from));
    match to {
        // From nothing, or a control left out (the title bar's), to the first or the last.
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
