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
//! In the main window, the arrow keys never move the focus: they are the recording's, or the
//! start screen's list's.
//!
//! In a window over the recording, a modal dialog or the start screen, the control with the
//! focus shows it with a ring around it, as macOS draws it ([`Windows::end_frame`]). Each control says what shape
//! its ring has as it is shown ([`control`], [`ring`]).
//!
//! Return and Enter press the active window's default button, wherever the focus is, and
//! Esc its Cancel button ([`push_button_keys`]), as in the system's dialogs. On macOS a
//! focused control takes Space only, never Return; on Windows and Linux a focused push
//! button takes Return itself. The arrow keys pick the next radio button of a group and open
//! a focused pop-up menu (Up and Down); on macOS they move the focus no further, as Tab
//! alone moves it there, but on Windows and Linux they also move it to the nearest control
//! in their direction.

use std::collections::{HashMap, HashSet};

use eframe::egui::{
    self, Context, Event, FocusDirection, Id, InnerResponse, Key, LayerId, Order, Rect, Response,
    Stroke, Ui, Vec2,
};

use super::{Overlay, start, theme};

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
    /// The window active as the last frame began: one made active during a frame (opened
    /// by a shortcut, or chosen again from a menu) gets the focus as the next one begins.
    began: Window,
    /// The control that had the focus as a popup or menu opened from it, while it is open
    /// and until the focus is back: egui drops the focus at Esc, which closes the menu, and
    /// at a click on its item.
    opener: Option<Id>,
}

impl Default for Windows {
    fn default() -> Windows {
        Windows {
            recent: vec![None],
            open: Vec::new(),
            focus: HashMap::new(),
            restore: None,
            began: None,
            opener: None,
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
        let before = self.began;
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
        self.began = after;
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
        self.back_to_opener(ctx, clicking);
        self.arrows_in_controls(ctx);
        if !modal {
            self.keep_in_window(ctx);
        }
        // Tab alone moves the focus between controls in the main window (the start screen:
        // from Open… the arrows would go down into the list, which keeps them), and on
        // macOS in a window over the recording or a dialog too; the arrow keys stay the
        // focused control's.
        let window = modal || self.active().is_some();
        let tab_only = !window || NATIVE_KEYS;
        if tab_only && !ctx.text_edit_focused() && arrow_pressed(ctx) {
            ctx.memory_mut(|m| m.move_focus(FocusDirection::None));
        }
        self.keys_for_buttons(ctx);
    }

    /// Gives this frame's arrow keys to the focused control that takes them as on the
    /// system: a radio button picks the one before (Up, Left) or after it (Down, Right) in
    /// its group, focusing it, and a pop-up menu opens with Up or Down. They are taken from
    /// egui, which would move the focus with them.
    fn arrows_in_controls(&self, ctx: &Context) {
        let Some(focused) = ctx.memory(|m| m.focused()) else {
            return;
        };
        let Some(controls) = last_controls(ctx) else {
            return;
        };
        let group = controls
            .radios
            .iter()
            .find(|(_, id)| *id == focused)
            .map(|(group, _)| *group);
        let menu = controls.menus.contains(&focused);
        if group.is_none() && !menu {
            return;
        }
        let mut steps = 0_i32;
        ctx.input_mut(|i| {
            for (key, step) in [
                (Key::ArrowUp, -1),
                (Key::ArrowLeft, -1),
                (Key::ArrowDown, 1),
                (Key::ArrowRight, 1),
            ] {
                let vertical = matches!(key, Key::ArrowUp | Key::ArrowDown);
                if (group.is_some() || vertical) && i.consume_key(egui::Modifiers::NONE, key) {
                    steps += step;
                }
            }
        });
        if steps == 0 {
            return;
        }
        ctx.memory_mut(|m| m.move_focus(FocusDirection::None));
        let target = match group {
            Some(group) => {
                let radios: Vec<Id> = controls
                    .radios
                    .iter()
                    .filter(|(g, _)| *g == group)
                    .map(|(_, id)| *id)
                    .collect();
                let at = radios.iter().position(|id| *id == focused).unwrap_or(0) as i32;
                // Not round: at the first or the last, it stays.
                let to = (at + steps).clamp(0, radios.len() as i32 - 1) as usize;
                (radios[to] != focused).then_some(radios[to])
            }
            None => Some(focused),
        };
        let Some(target) = target else {
            return;
        };
        ctx.memory_mut(|m| m.request_focus(target));
        // Pressed as a screen reader presses it: the radio button is picked, the menu opens.
        ctx.input_mut(|i| {
            i.events.push(Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::Click,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: target.accesskit_id(),
                    data: None,
                },
            ));
        });
    }

    /// Gives the focus back to the control a popup or menu opened from, once it closed
    /// and nothing has it (Esc, or a click on an item), as the system does: Tab goes on
    /// from there. Only in the active window, and once a click is over.
    fn back_to_opener(&mut self, ctx: &Context, clicking: bool) {
        let Some(opener) = self.opener else {
            return;
        };
        if egui::Popup::is_any_open(ctx) && !ctx.input(|i| i.key_pressed(Key::Escape)) {
            return;
        }
        if ctx.memory(|m| m.focused()).is_some() || window_of(ctx, opener) != Some(self.active()) {
            self.opener = None;
            return;
        }
        if !clicking {
            ctx.memory_mut(|m| m.request_focus(opener));
            self.opener = None;
        }
    }

    /// Follows the focus at the end of the frame, for a popup or menu that opened, and
    /// draws the focus ring ([`paint_ring`]), in the main window with `main` (the start
    /// screen). Call it once every control is shown.
    pub fn end_frame(&mut self, ctx: &Context, main: bool) {
        let focused = ctx.memory(|m| m.focused());
        if egui::Popup::is_any_open(ctx) {
            if let Some(id) = focused
                && window_of(ctx, id).is_some()
            {
                self.opener = Some(id);
            }
        } else if focused.is_some() {
            self.opener = None;
        }
        paint_ring(ctx, main);
    }

    /// The layer of the window that has the keys: the modal dialog on top, or else the
    /// active window's.
    fn keys_layer(&self, ctx: &Context) -> LayerId {
        ctx.memory(|m| m.top_modal_layer())
            .unwrap_or_else(|| match self.active() {
                Some(overlay) => LayerId::new(Order::Middle, overlay.id()),
                None => LayerId::background(),
            })
    }

    /// Gives this frame's Return (or Enter) to the default button of the window that has
    /// the keys, and Esc (and ⌘. on macOS) to its Cancel button, taking them from the
    /// controls; on macOS, Return is never a focused control's other than a text field's
    /// or a list's. Not while a popup or menu is open, which has the keys.
    fn keys_for_buttons(&self, ctx: &Context) {
        if egui::Popup::is_any_open(ctx) {
            return;
        }
        let Some(buttons) = last_controls(ctx) else {
            return;
        };
        let layer = self.keys_layer(ctx);
        let focused = ctx.memory(|m| m.focused());
        let mut pressed = None;
        let enter = ctx.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.any());
        // The start screen's list opens its row.
        let list = focused == Some(start::list_id());
        if enter && !list {
            let focused_button = focused.is_some_and(|id| buttons.all.contains(&id));
            match buttons.default.get(&layer) {
                Some(&default) if NATIVE_KEYS || !focused_button => {
                    ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));
                    pressed = Some(default);
                }
                _ if NATIVE_KEYS && focused.is_some() && !ctx.text_edit_focused() => {
                    ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));
                }
                _ => {}
            }
        }
        if let Some(&cancel) = buttons.cancel.get(&layer) {
            let escape = ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, Key::Escape)
                    || NATIVE_KEYS && i.consume_key(egui::Modifiers::MAC_CMD, Key::Period)
            });
            if escape {
                pressed = Some(cancel);
            }
        }
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|d| d.insert_temp(pressed_id(), pressed.map(|id| (id, pass))));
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
        let arrows = !NATIVE_KEYS && window.is_some() && !ctx.text_edit_focused();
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

/// Whether Return goes to the default button even from a focused button, and a focused
/// control takes Space only, as on macOS.
const NATIVE_KEYS: bool = cfg!(target_os = "macos");

/// The controls shown in a pass that take keys beyond Space: each window's (layer's)
/// default and Cancel buttons that are enabled, all push buttons, the radio buttons with
/// their group, in order, and the pop-up menus.
#[derive(Clone, Debug, Default)]
struct Controls {
    pass: u64,
    default: HashMap<LayerId, Id>,
    cancel: HashMap<LayerId, Id>,
    all: HashSet<Id>,
    radios: Vec<(Id, Id)>,
    menus: HashSet<Id>,
}

fn controls_id() -> Id {
    Id::unique("kymo keyed controls")
}

/// Adds to this pass's [`Controls`] with `add`.
fn add_control(ctx: &Context, add: impl FnOnce(&mut Controls)) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let controls = d.get_temp_mut_or_default::<Controls>(controls_id());
        if controls.pass != pass {
            *controls = Controls {
                pass,
                ..Controls::default()
            };
        }
        add(controls);
    });
}

/// The [`Controls`] shown last pass (or this one, as it goes).
fn last_controls(ctx: &Context) -> Option<Controls> {
    ctx.data(|d| d.get_temp::<Controls>(controls_id()))
        .filter(|c| c.pass + 1 >= ctx.cumulative_pass_nr())
}

/// Whether an arrow key was pressed this frame, without modifiers.
fn arrow_pressed(ctx: &Context) -> bool {
    ctx.input(|i| {
        !i.modifiers.any()
            && [
                Key::ArrowUp,
                Key::ArrowDown,
                Key::ArrowLeft,
                Key::ArrowRight,
            ]
            .into_iter()
            .any(|key| i.key_pressed(key))
    })
}

/// Shows a pop-up menu (a combo box) with `add`, its ring around it: Up and Down open it,
/// as Space does.
pub fn menu<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> InnerResponse<R>) -> InnerResponse<R> {
    let radius = ui.visuals().widgets.inactive.corner_radius.average();
    let shown = control(ui, Ring::Rounded(radius), add);
    let id = shown.response.id;
    add_control(ui.ctx(), |c| {
        c.menus.insert(id);
    });
    shown
}

/// The button the keys pressed this frame, and in which pass.
fn pressed_id() -> Id {
    Id::unique("kymo button pressed by key")
}

/// Lets the keys press the push button of `response`, just shown in `ui`: Return (or Enter)
/// the `default` one and Esc the `cancel` one, while their window has the keys. Marks it
/// clicked when they did.
pub fn push_button_keys(ui: &Ui, response: &mut Response, default: bool, cancel: bool) {
    let ctx = ui.ctx();
    let pass = ctx.cumulative_pass_nr();
    let layer = response.layer_id;
    let enabled = ui.is_enabled();
    add_control(ctx, |buttons| {
        buttons.all.insert(response.id);
        if enabled && default {
            buttons.default.insert(layer, response.id);
        }
        if enabled && cancel {
            buttons.cancel.insert(layer, response.id);
        }
    });
    let pressed = ctx.data(|d| d.get_temp::<Option<(Id, u64)>>(pressed_id()));
    if enabled && pressed.flatten() == Some((response.id, pass)) {
        // As egui marks a button that Space or Return pressed while it had the focus.
        response
            .flags
            .set(egui::response::Flags::FAKE_PRIMARY_CLICKED, true);
    }
}

/// The width of the ring around a control with the keyboard's focus, outside its edge, as
/// macOS's.
pub const RING_WIDTH: f32 = 3.0;

/// How long the focus ring takes to zoom in, in seconds.
pub const RING_TIME: f32 = 0.15;

/// How far outside its place the focus ring starts as it zooms in.
const RING_ZOOM: f32 = 24.0;

/// Whether the focus ring zooms in as it appears, as macOS's; elsewhere it is there at once.
const RING_ZOOMS: bool = cfg!(target_os = "macos");

/// The shape of a control's focus ring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ring {
    /// Around the control, its corners of this radius.
    Rounded(f32),
    /// Around a checkbox's box.
    Checkbox,
    /// Around a radio button's circle.
    Radio,
}

/// Where a control's ring goes: around `rect`, corners of `radius`, within `clip`, as shown
/// in pass `pass`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    rect: Rect,
    radius: f32,
    clip: Rect,
    pass: u64,
}

/// What a control's `add` returns: its response, maybe with more.
pub trait Shown {
    fn response(&self) -> &Response;
}

impl Shown for Response {
    fn response(&self) -> &Response {
        self
    }
}

impl<T> Shown for InnerResponse<T> {
    fn response(&self) -> &Response {
        &self.response
    }
}

impl Shown for egui::text_edit::TextEditOutput {
    fn response(&self) -> &Response {
        &self.response
    }
}

/// Shows a control with `add`, its focus ring shaped as `ring`. While it has the focus, it
/// looks as it would without it, the ring showing the focus instead: egui would draw it as
/// pressed, a text field with an accent border.
///
/// Radio buttons shown in the same `ui` make a group, which the arrow keys go through.
pub fn control<R: Shown>(ui: &mut Ui, ring: Ring, add: impl FnOnce(&mut Ui) -> R) -> R {
    // This very `Ui`: its siblings share its scope id. Stable while the layout stays.
    let group = ui.unique_id();
    ui.scope(|ui| {
        // The control this place showed last frame.
        let key = ui.unique_id().with("kymo focus control");
        let ctx = ui.ctx().clone();
        if let Some(id) = ctx.data(|d| d.get_temp::<Id>(key))
            && ctx.memory(|m| m.has_focus(id))
            && let Some(last) = ctx.read_response(id)
            && !last.is_pointer_button_down_on()
        {
            let visuals = ui.visuals_mut();
            let calm = if last.hovered() {
                visuals.widgets.hovered
            } else {
                visuals.widgets.inactive
            };
            visuals.widgets.active = calm;
            visuals.selection.stroke = calm.bg_stroke;
        }
        let shown = add(ui);
        let response = shown.response();
        ctx.data_mut(|d| d.insert_temp(key, response.id));
        if ring == Ring::Radio && ui.is_enabled() {
            let id = response.id;
            add_control(&ctx, |c| c.radios.push((group, id)));
        }
        self::ring(ui, response, ring);
        shown
    })
    .inner
}

/// Gives the control of `response`, just shown in `ui`, a focus ring shaped as `ring`, for
/// a control that draws its own focus otherwise (see [`control`]).
pub fn ring(ui: &Ui, response: &Response, ring: Ring) {
    let (rect, radius) = match ring {
        Ring::Rounded(radius) => (response.rect, radius),
        Ring::Checkbox => (
            ui.spacing().icon_rectangles(response.rect).1,
            ui.visuals().widgets.inactive.corner_radius.average(),
        ),
        Ring::Radio => {
            let rect = ui.spacing().icon_rectangles(response.rect).1;
            (rect, rect.width() / 2.0)
        }
    };
    let place = Place {
        rect,
        radius,
        clip: ui.clip_rect(),
        pass: ui.ctx().cumulative_pass_nr(),
    };
    ui.ctx()
        .data_mut(|d| d.insert_temp(place_id(response.id), place));
}

fn place_id(control: Id) -> Id {
    control.with("kymo focus ring")
}

/// When the focus ring started to zoom in, and around which control.
fn since_id() -> Id {
    Id::unique("kymo focus ring since")
}

/// Where the focused control's ring goes, if it has one: in a window over the recording,
/// the modal dialog on top, or with `main`, the main window. A control that didn't say gets
/// one around its edge, rounded as egui's controls are.
fn place(ctx: &Context, main: bool) -> Option<(Id, LayerId, Place)> {
    let id = ctx.memory(|m| m.focused())?;
    let response = ctx.read_response(id)?;
    let layer = response.layer_id;
    let modal = ctx.memory(|m| m.top_modal_layer());
    let shown = match window_of_layer(layer) {
        Some(Some(_)) => true,
        Some(None) => main,
        None => false,
    };
    if !shown && modal != Some(layer) {
        return None;
    }
    let pass = ctx.cumulative_pass_nr();
    let place = ctx
        .data(|d| d.get_temp::<Place>(place_id(id)))
        // Shown this pass, or the last one when asked after it.
        .filter(|p| p.pass + 1 >= pass)
        .unwrap_or_else(|| Place {
            rect: response.rect,
            radius: ctx
                .global_style()
                .visuals
                .widgets
                .inactive
                .corner_radius
                .average(),
            clip: ctx
                .memory(|m| m.area_rect(layer.id))
                .unwrap_or(Rect::EVERYTHING),
            pass,
        });
    Some((id, layer, place))
}

/// The rectangle the focus ring was drawn on last frame (the middle of its stroke, once in
/// place), if one was (see [`Windows::end_frame`]).
pub fn ring_rect(ctx: &Context) -> Option<Rect> {
    ctx.data(|d| d.get_temp::<Option<Rect>>(drawn_id()))
        .flatten()
}

/// Where [`paint_ring`] drew the ring.
fn drawn_id() -> Id {
    Id::unique("kymo focus ring drawn")
}

/// Draws the ring around the control with the focus, if it is in a window over the
/// recording, a modal dialog, or with `main` (the start screen), the main window, as macOS
/// draws it: [`RING_WIDTH`] wide outside its edge, in
/// the accent color at half opacity. On macOS, it zooms in, from a larger ring fading in,
/// when the control gains focus. Call it at the end of the frame, once every control is
/// shown.
fn paint_ring(ctx: &Context, main: bool) {
    let found = place(ctx, main);
    ctx.data_mut(|d| {
        d.insert_temp(
            drawn_id(),
            found.map(|(_, _, p)| p.rect.expand(RING_WIDTH / 2.0)),
        );
    });
    let Some((id, layer, place)) = found else {
        ctx.data_mut(|d| d.remove::<(Id, f64)>(since_id()));
        return;
    };
    let now = ctx.input(|i| i.time);
    let since = ctx.data_mut(|d| {
        let since = d.get_temp_mut_or_insert_with(since_id(), || (id, now));
        if since.0 != id {
            *since = (id, now);
        }
        since.1
    });
    let t = if RING_ZOOMS {
        ((now - since) as f32 / RING_TIME).clamp(0.0, 1.0)
    } else {
        1.0
    };
    if t < 1.0 {
        ctx.request_repaint();
    }
    // Eased out: fast at first, settling into place.
    let eased = 1.0 - (1.0 - t).powi(3);
    let grow = RING_WIDTH / 2.0 + RING_ZOOM * (1.0 - eased);
    let color = theme::accent(ctx).gamma_multiply(0.5 * eased);
    // Zooming in, the ring may reach past the control's clip, but not past its window.
    let clip = if t < 1.0 {
        ctx.memory(|m| m.area_rect(layer.id))
            .unwrap_or(place.clip)
            .expand(RING_WIDTH)
    } else {
        place.clip
    };
    ctx.layer_painter(layer).with_clip_rect(clip).rect_stroke(
        place.rect.expand(grow),
        egui::CornerRadius::from(place.radius + grow),
        Stroke::new(RING_WIDTH, color),
        egui::StrokeKind::Middle,
    );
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
