//! The trace area's input: the keyboard, the mouse and the trackpad, what the pointer is
//! over, and dragging annotations.

use super::*;

/// How far from the boundary between names and traces it can be grabbed, in points.
const NAMES_EDGE_GRAB: f32 = 3.0;
/// Room in points, between the names column's narrowest and widest, below which its edge
/// doesn't drag.
const NAMES_EDGE_SLACK: f32 = 2.0;
/// How far a drag must reach sideways, in points, to create, move or resize an annotation.
const MIN_DRAG: f32 = 3.0;

/// What a drag in annotation mode holds of its annotation.
#[derive(Clone, Copy, Debug)]
enum Hold {
    /// All of it, to move it by as much as the pointer moved.
    Body,
    /// The edge that was at `edge`, to move it by as much as the pointer moved while the
    /// one at `anchor` stays; past it, they swap. Creating holds a new annotation's end.
    Edge { anchor: f64, edge: f64 },
}

/// An annotation being created, moved or resized by a drag.
#[derive(Clone, Debug)]
pub(super) struct Drag {
    pub(super) id: AnnotationId,
    /// Its content before the drag; `None` when creating it.
    pub(super) before: Option<AnnotationData>,
    /// Its content but for the times the drag sets.
    base: AnnotationData,
    /// The time the drag started at.
    press: f64,
    hold: Hold,
}

impl Drag {
    /// The annotation after the pointer moved by `delta` seconds, within a recording
    /// `duration` seconds long: moved annotations keep their duration.
    fn at(&self, delta: f64, duration: f64) -> AnnotationData {
        let (onset, length) = match self.hold {
            Hold::Body => {
                let length = self.base.duration;
                let latest = (duration - length).max(0.0);
                ((self.base.onset + delta).clamp(0.0, latest), length)
            }
            Hold::Edge { anchor, edge } => {
                let edge = (edge + delta).clamp(0.0, duration);
                (anchor.min(edge), (edge - anchor).abs())
            }
        };
        AnnotationData {
            onset,
            duration: length,
            ..self.base.clone()
        }
    }
}

impl Viewer {
    /// Dragging, scrolling and pinching over the trace region, and clicks on names. The
    /// trace area is `width_px` physical pixels wide.
    #[expect(clippy::too_many_arguments)]
    pub(super) fn handle_input(
        &mut self,
        ui: &Ui,
        id: egui::Id,
        keymap: &Keymap,
        traces: Rect,
        names: Rect,
        axis_rect: Rect,
        width_px: u32,
    ) {
        let area = Area {
            width: f64::from(traces.width()),
            height: f64::from(traces.height()),
        };
        let response = ui.interact(traces, id.with("drag"), Sense::click_and_drag());
        // A press in the traces takes the keyboard from a text field (the description),
        // so keys act on the traces again: ⌫ deletes the annotation just made.
        if response.is_pointer_button_down_on() {
            ui.memory_mut(|m| m.stop_text_input());
        }
        // ⇧ alone measures (its dot, hint and crosshair too); with other keys it means
        // something else, ⌥⇧⌘ scaling the channel under the pointer.
        let shift = ui.input(|i| {
            let m = i.modifiers;
            m.shift && !(m.alt || m.ctrl || m.mac_cmd || m.command)
        });
        let channel_keys =
            ui.input(|i| i.modifiers.shift && i.modifiers.alt && keymap.command(i.modifiers));
        // A ⇧-press starts measuring at once, not when egui would call it a drag (after
        // some distance or time, in case it is a click), so the band follows the pointer
        // from the press on.
        let (pressed, down, pointer) = ui.input(|i| {
            let p = &i.pointer;
            (p.primary_pressed(), p.primary_down(), p.interact_pos())
        });
        if pressed
            && shift
            && response.hovered()
            && self.measuring.is_none()
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        {
            self.finish_drag();
            self.measurement = None;
            self.measuring = self
                .channel_near(f64::from(origin.y - traces.top()), area.height)
                .map(|channel| {
                    let press = self.time_at_x(f64::from(origin.x - traces.left()), area.width);
                    Measurement {
                        channel,
                        press,
                        reach: press,
                    }
                });
        }
        // Any other click removes the measurement (and in annotation mode selects as ever).
        if response.clicked() && self.measuring.is_none() {
            self.measurement = None;
        }
        if let Some(making) = &mut self.measuring {
            if let Some(p) = pointer.filter(|_| down) {
                let x = f64::from(p.x - traces.left());
                let duration = self.view.duration();
                making.reach = self.view.time_at(x, area.width).clamp(0.0, duration);
                // Shown once its ends are apart; until then the dot marks its start.
                let span = making.span(&self.document.recording);
                self.measurement = (span.end > span.start).then_some(*making);
            }
            if !down {
                self.measuring = None;
            }
        } else if self.editing {
            self.edit_input(ui, &response, traces, width_px);
        } else if response.dragged() {
            self.view
                .pan_points(f64::from(response.drag_delta().x), area.width);
        }
        let over_traces = response.hovered() || self.measuring.is_some();
        if self.measuring.is_some() || shift && response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
        // Where a ⇧-drag would start: the sample nearest the pointer on the channel it
        // would measure.
        self.measure_start = match self.measuring {
            Some(m) if self.measurement.is_none() => {
                let rec = &self.document.recording;
                Some((
                    m.channel,
                    measure::snap(rec.grid(rec.channel(m.channel).grid), m.press),
                ))
            }
            Some(_) => None,
            None => (shift && response.hovered())
                .then(|| response.hover_pos())
                .flatten()
                .and_then(|p| {
                    let channel = self.channel_near(f64::from(p.y - traces.top()), area.height)?;
                    let rec = &self.document.recording;
                    let grid = rec.grid(rec.channel(channel).grid);
                    let time = self.time_at_x(f64::from(p.x - traces.left()), area.width);
                    Some((channel, measure::snap(grid, time)))
                }),
        };
        let scaled = (channel_keys && response.hovered() && self.measuring.is_none())
            .then(|| response.hover_pos())
            .flatten()
            .and_then(|p| self.channel_near(f64::from(p.y - traces.top()), area.height));
        self.shift_hint = if let Some(channel) = scaled {
            let what = match self.view.scale_targets(channel).as_slice() {
                [one] => format!("{} alone", self.document.recording.channel(*one).name),
                many => format!("the {} selected channels", many.len()),
            };
            Some(format!(
                "{} to scale {what}",
                keymap.channel_scale_gesture()
            ))
        } else {
            (shift && over_traces && self.measuring.is_none()).then(|| {
                match keymap.platform() {
                    Platform::Mac => "\u{21e7}-drag to measure",
                    Platform::Windows | Platform::Linux => "Shift-drag to measure",
                }
                .to_owned()
            })
        };
        // A right-click on a channel's name or trace opens its menu.
        let names_response = ui.interact(names, id.with("names"), Sense::click());
        let channel_at = |p: Pos2| {
            self.view
                .channel_at(f64::from(p.y - traces.top()), area.height)
        };
        let right_clicked = [&response, &names_response]
            .into_iter()
            .find(|r| r.secondary_clicked())
            .and_then(|r| r.interact_pointer_pos())
            .and_then(channel_at);
        if right_clicked.is_some() {
            self.menu_channel = right_clicked;
        }
        let named = names_response.hover_pos().and_then(channel_at);
        self.channel_menu(ui, id, &response, right_clicked.is_some());
        // A shortened name in full while the pointer is on it, each name a widget of its
        // own, so its tooltip stays with it.
        if let Some(channel) = named {
            let name = &self.document.recording.channel(channel).name;
            let font = TextStyle::Body.resolve(ui.style());
            if elide_middle(ui.ctx(), name, &font, self.name_room).is_some() {
                let slot = self.motion.slot(channel);
                let y = traces.top() + (slot.center() * area.height) as f32;
                let height = ui.fonts_mut(|f| f.row_height(&font));
                let rect = Rect::from_min_size(
                    pos2(names.left() + NAME_PADDING, y - height / 2.0),
                    vec2(self.name_room, height),
                );
                ui.interact(rect, id.with(("name", channel)), Sense::hover())
                    .on_hover_text(name);
            }
        }

        let (events, modifiers, now, dt) = ui.input(|i| {
            let dt = f64::from(i.stable_dt).clamp(1.0 / 240.0, 1.0 / 30.0);
            (i.events.clone(), i.modifiers, i.time, dt)
        });
        let events: Vec<Event> = events.into_iter().map(|e| self.trackpad(e)).collect();
        let lifted = |e: &Event| {
            matches!(
                e,
                Event::MouseWheel {
                    source: MouseWheelSource::Trackpad,
                    phase: TouchPhase::End | TouchPhase::Cancel,
                    ..
                }
            )
        };

        let region = traces.union(names).union(axis_rect);
        let pointer = ui.input(|i| i.pointer.hover_pos());
        if !pointer.is_some_and(|p| region.contains(p)) || !ui.rect_contains_pointer(region) {
            // Lifting the fingers lets go of a pull, wherever the pointer went.
            if events.iter().any(lifted) {
                for elastic in &mut self.elastic {
                    elastic.release(now);
                }
            }
            return;
        }
        let pointer_x = pointer
            .filter(|p| traces.x_range().contains(p.x))
            .map(|p| f64::from(p.x - traces.left()));
        // The channel a ⌥⇧⌘-scroll scales: the row under the pointer, beside the traces too.
        let pointer_channel =
            pointer.and_then(|p| self.channel_near(f64::from(p.y - traces.top()), area.height));
        for event in events {
            let lifts = lifted(&event);
            let (gestures, source) = match event {
                Event::MouseWheel {
                    unit,
                    delta,
                    modifiers,
                    source,
                    ..
                } => (keymap.wheel(unit, delta, modifiers, traces.size()), source),
                Event::Zoom(factor) => (
                    vec![keymap.pinch(factor, modifiers)],
                    MouseWheelSource::Unknown,
                ),
                _ => continue,
            };
            for gesture in gestures {
                match gesture {
                    Gesture::Pan { .. } | Gesture::ScrollRows { .. }
                        if matches!(
                            source,
                            MouseWheelSource::Trackpad | MouseWheelSource::Momentum
                        ) =>
                    {
                        let momentum = source == MouseWheelSource::Momentum;
                        self.scroll_elastic(gesture, momentum, area, now, dt);
                    }
                    Gesture::ScaleChannel { factor } => {
                        if let Some(channel) = pointer_channel {
                            let targets = self.view.scale_targets(channel);
                            self.view.scale_channels(&targets, factor);
                            self.auto_scale = false;
                        }
                    }
                    Gesture::Scale { .. } => {
                        self.view.gesture(gesture, area, pointer_x);
                        self.auto_scale = false;
                    }
                    _ => self.view.gesture(gesture, area, pointer_x),
                }
            }
            // After the lift's last move, if it carries one, so that can't hold on to a pull.
            if lifts {
                for elastic in &mut self.elastic {
                    elastic.release(now);
                }
            }
        }
    }

    /// What a trackpad's scroll `event` does, as on macOS: two fingers only pan time or
    /// scroll the rows, whatever modifiers are held (pinching zooms and scales), and each
    /// scroll keeps to the direction it first moves in, through what coasts on after it.
    /// Other events stay as they are.
    fn trackpad(&mut self, mut event: Event) -> Event {
        if let Event::MouseWheel {
            source: source @ (MouseWheelSource::Trackpad | MouseWheelSource::Momentum),
            phase,
            delta,
            modifiers,
            ..
        } = &mut event
        {
            if *source == MouseWheelSource::Trackpad && *phase == TouchPhase::Start {
                self.trackpad_axis = None;
            }
            if self.trackpad_axis.is_none() && *delta != egui::Vec2::ZERO {
                self.trackpad_axis = Some(usize::from(delta.y.abs() > delta.x.abs()));
            }
            match self.trackpad_axis {
                Some(0) => delta.y = 0.0,
                Some(_) => delta.x = 0.0,
                None => {}
            }
            *modifiers = Modifiers::NONE;
        }
        event
    }

    /// A pan or scroll of the rows by a trackpad, rubber banding at the recording's edges:
    /// with the fingers on it (`momentum` false) what the edges stop pulls the traces beyond
    /// them; coasting on after the fingers lifted, it bounces off them at its speed (over
    /// `dt` seconds, a frame's).
    fn scroll_elastic(&mut self, gesture: Gesture, momentum: bool, area: Area, now: f64, dt: f64) {
        let (axis, points, size) = match gesture {
            Gesture::Pan { points } => (0, points, area.width),
            Gesture::ScrollRows { points } => (1, points, area.height),
            _ => return,
        };
        // With the whole recording or all rows shown there is nothing to scroll, nor anything
        // to pull past the edges: macOS doesn't rubber band in a direction that doesn't scroll.
        let fits = match axis {
            0 => self.view.span() >= self.view.duration(),
            _ => self.view.row_count() <= self.view.rows(),
        };
        if fits || !(size > 0.0 && points.is_finite()) {
            return;
        }
        let view = &mut self.view;
        let elastic = &mut self.elastic[axis];
        let scroll = |view: &mut ViewState, points: f64| match axis {
            0 => view.pan_points(points, size),
            _ => view.scroll_points(points, size),
        };
        if momentum {
            if elastic.coasts() && scroll(view, points) != 0.0 {
                // Over the frame the move took, so the bounce shows at once.
                elastic.bounce(points / size / dt, now - dt);
            }
        } else {
            let rest = elastic.drag(points / size, now);
            if rest != 0.0 {
                let stopped = scroll(view, rest * size);
                elastic.stopped(stopped / size);
            }
        }
    }

    /// Annotation mode's gestures on the traces: a drag on the selected annotation moves
    /// it, or near an edge resizes it; elsewhere it creates an annotation of all channels
    /// with the current description. A click selects the annotation under the pointer, the
    /// next one there on the selected one (see [`annotations::pick`]), or, away from them,
    /// deselects.
    fn edit_input(&mut self, ui: &Ui, response: &egui::Response, traces: Rect, width_px: u32) {
        let width = f64::from(traces.width());
        let duration = self.view.duration();
        let ppp = ui.pixels_per_point();
        let x_of = |p: Pos2| f64::from(p.x - traces.left());
        if response.drag_started()
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        {
            self.finish_drag();
            // The window lies within the recording.
            let press = self.view.time_at(x_of(origin), width);
            self.drag = match self.grip_at(x_of(origin), width, ppp) {
                Some((a, grip)) => Some(Drag {
                    id: self.selected.expect("a grip is on the selected annotation"),
                    hold: match grip {
                        annotations::Grip::Start => Hold::Edge {
                            anchor: a.end(),
                            edge: a.onset,
                        },
                        annotations::Grip::End => Hold::Edge {
                            anchor: a.onset,
                            edge: a.end(),
                        },
                        annotations::Grip::Body => Hold::Body,
                    },
                    before: Some(a.clone()),
                    base: a,
                    press,
                }),
                None if !self.description.is_empty() => Some(Drag {
                    id: self.document.annotations.new_id(),
                    before: None,
                    base: AnnotationData {
                        onset: press,
                        duration: 0.0,
                        description: self.description.clone(),
                        channels: Vec::new(),
                        origin: Origin::Viewer,
                        stream: None,
                    },
                    press,
                    hold: Hold::Edge {
                        anchor: press,
                        edge: press,
                    },
                }),
                None => None,
            };
        }
        if response.dragged()
            && let Some(drag) = &self.drag
            && let Some(p) = response.interact_pointer_pos()
        {
            let time = self.view.time_at(x_of(p), width).clamp(0.0, duration);
            let reach = self.view.x_at(time, width) - self.view.x_at(drag.press, width);
            // Too short a drag changes nothing, or takes back what it changed.
            let data = if reach.abs() >= f64::from(MIN_DRAG) {
                Some(drag.at(time - drag.press, duration))
            } else {
                drag.before.clone()
            };
            let store = &mut self.document.annotations;
            history::set(store, drag.id, data).expect("times within the recording are valid");
            self.legend.sync(store);
            if drag.before.is_none() && store.get(drag.id).is_some() {
                let stream = self.legend.stream_of(&drag.base);
                self.legend.set_shown(stream, &drag.base.description, true);
            }
        }
        if response.drag_stopped() {
            self.finish_drag();
        }
        if response.clicked()
            && let Some(p) = response.interact_pointer_pos()
        {
            let channel = self
                .view
                .channel_at(f64::from(p.y - traces.top()), f64::from(traces.height()));
            self.selected = annotations::pick(
                &self.view,
                &self.document.annotations,
                &self.legend,
                width_px,
                f64::from((p.x - traces.left()) * ppp),
                (POINTER_SLACK * ppp).round() as u32,
                channel,
                self.selected,
            );
        }
        // The pointer shows what a drag would do, or does.
        let cursor = match &self.drag {
            Some(Drag {
                hold: Hold::Body, ..
            }) => Some(CursorIcon::Grabbing),
            Some(Drag {
                before: Some(_), ..
            }) => Some(CursorIcon::ResizeHorizontal),
            Some(_) => Some(CursorIcon::Crosshair),
            None => response.hover_pos().map(|p| {
                match self.grip_at(x_of(p), width, ppp).map(|(_, g)| g) {
                    Some(annotations::Grip::Body) => CursorIcon::Grab,
                    Some(_) => CursorIcon::ResizeHorizontal,
                    None => CursorIcon::Crosshair,
                }
            }),
        };
        if let Some(cursor) = cursor {
            ui.ctx().set_cursor_icon(cursor);
        }
    }

    /// The time `x` points from the trace area's left edge (`width` wide), within the
    /// recording.
    pub(super) fn time_at_x(&self, x: f64, width: f64) -> f64 {
        self.view.time_at(x, width).clamp(0.0, self.view.duration())
    }

    /// The menu of [`Self::menu_channel`] at the pointer, as the sidebar's "⋯" opens for a
    /// channel's row: that channel alone, selected or not, its name at the top. `open` the
    /// frame it was right-clicked.
    fn channel_menu(&mut self, ui: &Ui, id: egui::Id, traces: &egui::Response, open: bool) {
        let Some(channel) = self.menu_channel else {
            return;
        };
        let ids = [channel];
        let kinds = [self.view.kind_of(channel).clone()];
        let recording_kinds = self.view.kinds();
        let name = self.document.recording.channel(channel).name.clone();
        let mut choice = None;
        let shown = egui::Popup::context_menu(traces)
            .id(id.with("channel menu"))
            .open_memory(open.then_some(egui::SetOpenCommand::Bool(true)))
            .show(|ui| {
                ui.label(egui::RichText::new(&name).weak());
                ui.separator();
                let targets = targets_of(&self.view, &ids, &kinds);
                choice = Some(channel_menu_items(
                    ui,
                    &mut self.types,
                    (&targets, &recording_kinds),
                ));
            });
        if shown.is_none() {
            self.menu_channel = None;
        }
        let Some(choice) = choice else {
            return;
        };
        retype(ui, &mut self.view, &ids, choice.retype);
        if choice.rejoin {
            self.view.rejoin(&ids);
        }
        if let Some(bad) = choice.bad {
            self.mark_bad(&ids, bad);
        }
        self.menu_all_types |= choice.all_types;
    }

    /// The channel row at `y` points from the trace area's top (`height` high), or the
    /// last row shown below the rows.
    pub(super) fn channel_near(&self, y: f64, height: f64) -> Option<ChannelId> {
        self.view
            .channel_at(y.max(0.0), height)
            .or_else(|| self.view.visible_channels().last().copied())
    }

    pub(super) fn hover_at(&self, pointer: Option<Pos2>, traces: Rect, names: Rect) -> Hover {
        let Some(p) = pointer else {
            return Hover::default();
        };
        let height = f64::from(traces.height());
        let channel = || self.view.channel_at(f64::from(p.y - traces.top()), height);
        if traces.contains(p) {
            // None beyond the recording's edges, where rubber banding shows nothing.
            let time = self
                .view
                .time_at(f64::from(p.x - traces.left()), f64::from(traces.width()));
            Hover {
                channel: channel(),
                time: (0.0..=self.view.duration()).contains(&time).then_some(time),
            }
        } else if names.contains(p) {
            Hover {
                channel: channel(),
                time: None,
            }
        } else {
            Hover::default()
        }
    }

    /// The boundary between the names column (`width` wide) and `traces`: dragging it sets
    /// the column's width while the recording is open, a double click fits the names again.
    /// Interacted with after the names and traces, so it is on top of both near the edge.
    pub(super) fn names_edge(
        &mut self,
        ui: &Ui,
        id: egui::Id,
        width: f32,
        limits: RangeInclusive<f32>,
        traces: Rect,
    ) {
        // An edge that can't move offers no drag, as when all names fit in the narrowest
        // column.
        if limits.end() - limits.start() < NAMES_EDGE_SLACK {
            return;
        }
        let x = traces.left();
        let edge =
            Rect::from_x_y_ranges(x - NAMES_EDGE_GRAB..=x + NAMES_EDGE_GRAB, traces.y_range());
        let response = ui.interact(edge, id.with("names edge"), Sense::click_and_drag());
        if response.hovered() || response.dragged() {
            // Pointing only the way the edge can still go at either limit.
            let cursor = if width >= limits.end() - NAMES_EDGE_SLACK / 2.0 {
                CursorIcon::ResizeWest
            } else if width <= limits.start() + NAMES_EDGE_SLACK / 2.0 {
                CursorIcon::ResizeEast
            } else {
                CursorIcon::ResizeHorizontal
            };
            ui.ctx().set_cursor_icon(cursor);
            // Just inside the names, as the traces paint over their own left edge.
            let stroke = ui.visuals().widgets.hovered.fg_stroke;
            ui.painter().vline(x - 1.0, traces.y_range(), stroke);
        }
        if response.double_clicked() {
            self.names_dragged = None;
        } else if response.dragged() {
            self.names_dragged = Some(width + response.drag_delta().x);
        }
    }
}
