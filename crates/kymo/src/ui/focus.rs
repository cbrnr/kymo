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
//! start screen's list's. With a recording open, Tab doesn't move it either: the keys there are
//! the recording's, and only a click focuses a control (a text field).
//!
//! The control with the focus has a ring around it ([`Windows::end_frame`]). Each control
//! gives the shape of its ring as it is shown ([`control`], [`ring`]).
//!
//! Return and Enter press the active window's default button wherever the focus is, and Esc
//! its Cancel button ([`push_button_keys`]). On macOS a focused control takes Space but not
//! Return; on Windows and Linux a focused push button takes Return too. The arrow keys pick
//! the next radio button of a group, and Down opens a focused pop-up menu, its selected
//! item focused ([`menu_item`]). Only on
//! Windows and Linux do they also move the focus between a dialog's controls.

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
    /// The control the focus ring is around and when it started to zoom in.
    ring: Option<(Id, f64)>,
    /// Where the focus ring was drawn last frame (the middle of its stroke, once in place).
    drawn: Option<Rect>,
    /// Whether Return or Space picked an item of an open popup or menu this frame: egui
    /// closes one only at a click.
    picked: bool,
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
            ring: None,
            drawn: None,
            picked: false,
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
    /// arrow keys round the active window's controls, which in the main window are none
    /// with a `recording` open. Call it at the start of the frame, before any control is
    /// shown.
    pub fn begin_frame(&mut self, ctx: &Context, open: &[Overlay], recording: bool) {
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
        // An open popup or menu has the arrow keys: egui moves the focus through its items,
        // and Return or Space presses the one focused.
        let popup = egui::Popup::is_any_open(ctx);
        self.picked = popup
            && ctx
                .memory(|m| m.focused())
                .is_some_and(|id| window_of(ctx, id).is_none())
            && ctx.input(|i| {
                !i.modifiers.any() && (i.key_pressed(Key::Enter) || i.key_pressed(Key::Space))
            });
        if popup {
            // Until the selected item of a menu opened by key has taken the focus.
        } else {
            set_opened_by_key(ctx, false);
            self.arrows_in_controls(ctx);
        }
        // The arrow keys move the focus between the controls of a dialog (a window over the
        // recording or a modal one) on Windows and Linux. Elsewhere only Tab moves it: in
        // the main window the arrows are the recording's or the start screen's list's.
        let spatial = !NATIVE_KEYS && (modal || self.active().is_some());
        if !modal {
            self.keep_in_window(ctx, spatial && !popup, recording);
        }
        if !spatial && !popup && !ctx.text_edit_focused() && arrow_pressed(ctx) {
            ctx.memory_mut(|m| m.move_focus(FocusDirection::None));
        }
        self.keys_for_buttons(ctx);
    }

    /// Gives this frame's arrow keys to the focused control that takes them: a radio button
    /// picks the one before (Up, Left) or after it (Down, Right) in its group, and a pop-up
    /// menu opens with Down (egui opens it with Space), its selected item then taking the
    /// focus. egui would move the focus with the arrows instead.
    fn arrows_in_controls(&mut self, ctx: &Context) {
        let Some(focused) = ctx.memory(|m| m.focused()) else {
            return;
        };
        let Some(controls) = last_controls(ctx) else {
            return;
        };
        let group: Option<Vec<Id>> =
            controls
                .radios
                .iter()
                .find(|(_, id)| *id == focused)
                .map(|(group, _)| {
                    let radios = controls.radios.iter().filter(|(g, _)| g == group);
                    radios.map(|(_, id)| *id).collect()
                });
        if group.is_none() {
            if !controls.menus.contains(&focused) {
                return;
            }
            let space = ctx.input(|i| i.key_pressed(Key::Space) && !i.modifiers.any());
            set_opened_by_key(ctx, space);
            // The focus goes to its item; it comes back here as the menu closes.
            self.opener = Some(focused);
        }
        let mut steps = 0_i32;
        ctx.input_mut(|i| {
            for (key, step) in [
                (Key::ArrowUp, -1),
                (Key::ArrowLeft, -1),
                (Key::ArrowDown, 1),
                (Key::ArrowRight, 1),
            ] {
                let takes = group.is_some() || key == Key::ArrowDown;
                if takes && i.consume_key(egui::Modifiers::NONE, key) {
                    steps += step;
                }
            }
        });
        if steps == 0 {
            return;
        }
        ctx.memory_mut(|m| m.move_focus(FocusDirection::None));
        let target = match group {
            Some(radios) => {
                let at = radios.iter().position(|id| *id == focused).unwrap_or(0) as i32;
                // Not round: at the first or the last, it stays.
                let to = radios[(at + steps).clamp(0, radios.len() as i32 - 1) as usize];
                if to == focused {
                    return;
                }
                ctx.memory_mut(|m| m.request_focus(to));
                to
            }
            None => {
                set_opened_by_key(ctx, true);
                focused
            }
        };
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
    /// and nothing has it (after Esc or a click on an item), so Tab goes on from there.
    /// Only in the active window, and once a click is over.
    fn back_to_opener(&mut self, ctx: &Context, clicking: bool) {
        let Some(opener) = self.opener else {
            return;
        };
        if egui::Popup::is_any_open(ctx) && !ctx.input(|i| i.key_pressed(Key::Escape)) {
            return;
        }
        // Focus left on an item of the menu that closed counts as none.
        let in_window = ctx
            .memory(|m| m.focused())
            .is_some_and(|id| window_of(ctx, id).is_some());
        if in_window || window_of(ctx, opener) != Some(self.active()) {
            self.opener = None;
            return;
        }
        if !clicking {
            ctx.memory_mut(|m| m.request_focus(opener));
            self.opener = None;
        }
    }

    /// Follows the focus at the end of the frame, for a popup or menu that opened, and
    /// draws the focus ring ([`Windows::paint_ring`]). Call it once every control is shown.
    pub fn end_frame(&mut self, ctx: &Context) {
        if self.picked {
            egui::Popup::close_all(ctx);
        }
        let in_window = ctx
            .memory(|m| m.focused())
            .filter(|&id| window_of(ctx, id).is_some());
        if egui::Popup::is_any_open(ctx) {
            if in_window.is_some() {
                self.opener = in_window;
            }
        } else if in_window.is_some() {
            self.opener = None;
        }
        self.paint_ring(ctx);
    }

    /// Where the focus ring was drawn last frame (the middle of its stroke, once in place),
    /// if it was.
    pub fn ring_rect(&self) -> Option<Rect> {
        self.drawn
    }

    /// Draws the ring around the control with the focus, if it is in a window (not a popup or
    /// menu): [`RING_WIDTH`] wide outside its edge, in the accent color at half opacity. On macOS it zooms in from a
    /// larger ring as it fades in, when the control gains the focus.
    fn paint_ring(&mut self, ctx: &Context) {
        let found = place(ctx);
        self.drawn = found.map(|(_, _, p)| p.rect.expand(RING_WIDTH / 2.0));
        let Some((id, layer, place)) = found else {
            self.ring = None;
            return;
        };
        let now = ctx.input(|i| i.time);
        let since = match self.ring {
            Some((ringed, since)) if ringed == id => since,
            _ => now,
        };
        self.ring = Some((id, since));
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
    /// the keys, taking the focus from a text field, and Esc (and ⌘. on macOS) to its Cancel button, taking them from the
    /// controls. On macOS, Return goes to no focused control but a text field or a list.
    /// Not while a popup or menu is open, which has the keys.
    fn keys_for_buttons(&self, ctx: &Context) {
        if egui::Popup::is_any_open(ctx) {
            return;
        }
        let buttons = last_controls(ctx).unwrap_or_default();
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
                    // A field that takes what was typed as it loses the focus takes it before
                    // the button acts on it.
                    if ctx.text_edit_focused()
                        && let Some(field) = focused
                    {
                        ctx.memory_mut(|m| m.surrender_focus(field));
                    }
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

    /// Moves the focus for this frame's Tab, Shift+Tab and (with `arrows`) arrow keys round
    /// the active window's controls, and keeps egui from moving it. With a `recording` open,
    /// the main window has none to go round.
    fn keep_in_window(&self, ctx: &Context, arrows: bool, recording: bool) {
        let window = self.active();
        let focused = ctx.memory(|m| m.focused());
        // Focus in a popup or menu, or one left in another window, moves as egui moves it.
        if let Some(focused) = focused
            && window_of(ctx, focused) != Some(window)
        {
            return;
        }
        // A text field keeps the arrow keys for its cursor.
        let arrows = arrows && !ctx.text_edit_focused();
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
        let controls = if window.is_none() && recording {
            Vec::new()
        } else {
            controls(ctx, window)
        };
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

/// The controls shown in a pass: where each one's focus ring goes, each window's (layer's)
/// default and Cancel buttons that are enabled, all push buttons, the radio buttons with
/// their group, in order, and the pop-up menus.
#[derive(Clone, Debug, Default)]
struct Controls {
    pass: u64,
    places: HashMap<Id, Place>,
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

/// Shows a pop-up menu (a combo box) with `add`, its ring around it. Up and Down open it,
/// as Space does.
pub fn menu<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> InnerResponse<R>) -> InnerResponse<R> {
    let shown = control(ui, Ring::Edge, add);
    let id = shown.response.id;
    add_control(ui.ctx(), |c| {
        c.menus.insert(id);
    });
    shown
}

/// Whether the keys opened a pop-up menu whose selected item hasn't taken the focus yet.
fn opened_by_key_id() -> Id {
    Id::unique("kymo menu opened by key")
}

fn set_opened_by_key(ctx: &Context, opened: bool) {
    ctx.data_mut(|d| d.insert_temp(opened_by_key_id(), opened));
}

/// Shows an item of a pop-up menu ([`menu`]) with `response`, `selected` if it is the menu's
/// value: it takes the focus as the keys open the menu, so the arrow keys go on from it.
pub fn menu_item(response: &Response, selected: bool) {
    let ctx = &response.ctx;
    if selected && ctx.data(|d| d.get_temp::<bool>(opened_by_key_id())) == Some(true) {
        set_opened_by_key(ctx, false);
        response.request_focus();
    }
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
pub(crate) const RING_WIDTH: f32 = 3.0;

/// How long the focus ring takes to zoom in, in seconds.
const RING_TIME: f32 = 0.15;

/// How far outside its place the focus ring starts as it zooms in.
const RING_ZOOM: f32 = 24.0;

/// Whether the focus ring zooms in as it appears, as macOS's; elsewhere it is there at once.
const RING_ZOOMS: bool = cfg!(target_os = "macos");

/// The shape of a control's focus ring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ring {
    /// Around the control, its corners rounded as egui's controls are.
    Edge,
    /// Around the control, its corners of this radius.
    Rounded(f32),
    /// Around a checkbox's box.
    Checkbox,
    /// Around a radio button's circle.
    Radio,
}

/// Where a control's ring goes: around `rect`, corners of `radius`, within `clip`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    rect: Rect,
    radius: f32,
    clip: Rect,
}

/// Where a checkbox in `rect` draws its box, and the box's corner radius, as egui does: at
/// the left, or centered without text (`rect` then no wider than egui makes the smallest
/// checkbox), its corners capped so that it doesn't look like a radio button.
fn checkbox_box(ui: &Ui, rect: Rect) -> (Rect, f32) {
    let spacing = ui.spacing();
    let side = spacing.icon_width;
    let x = if rect.width() <= spacing.interact_size.y + 0.5 {
        rect.center().x
    } else {
        rect.left() + side / 2.0
    };
    let radius = edge_radius(ui.visuals()).min((0.3 * side).round());
    (
        Rect::from_center_size(egui::pos2(x, rect.center().y), egui::Vec2::splat(side)),
        radius,
    )
}

/// The corner radius of egui's controls.
fn edge_radius(visuals: &egui::Visuals) -> f32 {
    visuals.widgets.inactive.corner_radius.average()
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
        Ring::Edge => (response.rect, edge_radius(ui.visuals())),
        Ring::Rounded(radius) => (response.rect, radius),
        Ring::Checkbox => checkbox_box(ui, response.rect),
        Ring::Radio => {
            let rect = ui.spacing().icon_rectangles(response.rect).1;
            (rect, rect.width() / 2.0)
        }
    };
    let place = Place {
        rect,
        radius,
        clip: ui.clip_rect(),
    };
    let id = response.id;
    add_control(ui.ctx(), |c| {
        c.places.insert(id, place);
    });
}

/// Where the focused control's ring goes, if it has one: in a window or the modal dialog on
/// top, not in a popup or menu. A control that didn't say gets one around its edge, rounded
/// as egui's controls are.
fn place(ctx: &Context) -> Option<(Id, LayerId, Place)> {
    let id = ctx.memory(|m| m.focused())?;
    let response = ctx.read_response(id)?;
    let layer = response.layer_id;
    let modal = ctx.memory(|m| m.top_modal_layer());
    if window_of_layer(layer).is_none() && modal != Some(layer) {
        return None;
    }
    let place = last_controls(ctx)
        .and_then(|c| c.places.get(&id).copied())
        .unwrap_or_else(|| Place {
            rect: response.rect,
            radius: edge_radius(&ctx.global_style().visuals),
            clip: ctx
                .memory(|m| m.area_rect(layer.id))
                .unwrap_or(Rect::EVERYTHING),
        });
    Some((id, layer, place))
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
