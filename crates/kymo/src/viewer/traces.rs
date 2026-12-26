//! The trace region: channel names, traces with everything drawn over and under them, the
//! time axis, scrollbars and the minimap.

use super::*;
use crate::ui::menus::check_item;

/// Widest the channel names column gets by itself, as a fraction of the trace region and
/// in ems (the body font's size; "NEDE_FlightParams_0" fits, "POR X - (Point of regard)"
/// doesn't): longer names are shortened in the middle.
const NAMES_MAX_FRACTION: f32 = 0.3;
const NAMES_MAX_EMS: f32 = 10.0;
/// Narrowest and widest the names column can be dragged, in ems (or as narrow as the names
/// fit, where that is less) and as a fraction of the trace region (or as wide as the names
/// fit, where that is less).
const NAMES_DRAG_MIN_EMS: f32 = 3.0;
const NAMES_DRAG_MAX_FRACTION: f32 = 0.5;
/// The longest the traces wait for the fit on opening, in seconds.
const OPENING_WAIT: f64 = 1.0;
/// Length of the axis' tick marks, in points.
const TICK: f32 = 4.0;
/// Room between axis labels beyond the widest label, in points.
const LABEL_GAP: f32 = 24.0;
/// Opacity of annotation bands.
const BAND_ALPHA: f32 = 0.2;
/// Room left of an annotation label, and between labels, in points.
const ANNOTATION_LABEL_PAD: f32 = 3.0;
const ANNOTATION_LABEL_GAP: f32 = 8.0;
/// The plate behind an annotation label: its room beside the text, in points (less than
/// [`ANNOTATION_LABEL_PAD`], so the onset's line shows), and its opacity.
const LABEL_PLATE_MARGIN: f32 = 2.0;
const LABEL_PLATE_ALPHA: f32 = 0.85;
/// A scale bar: its distance from the traces' right edge, its end caps' width, and the gap
/// to its label, in points.
const SCALE_BAR_INSET: f32 = 10.0;
const SCALE_BAR_CAP: f32 = 6.0;
const SCALE_BAR_GAP: f32 = 4.0;
/// Points from the trace area's left edge to a row value's label, past its tick.
const ROW_VALUE_GAP: f32 = 2.0;
/// Half the width and the height, in points, of the marker at the edge a trace has left
/// its row by.
const EDGE_MARKER: (f32, f32) = (6.0, 7.0);
/// The share of the tile cache that tiles beyond the screen may take.
const PREFETCH_SHARE: usize = 2;
/// How opaque the measurement's band is.
const MEASURE_ALPHA: f32 = 0.12;
/// Between the measurement's label and its line, in points.
const MEASURE_LABEL_GAP: f32 = 4.0;
/// Below the annotation labels, the measurement's label's top, in points.
const MEASURE_LABEL_TOP: f32 = 4.0;
/// Between the parts of a line of the measurement's label, beyond a space, in points.
const MEASURE_LABEL_SPACE: f32 = 6.0;
/// The room beside the text of the measurement's label, in points.
const MEASURE_LABEL_MARGIN: f32 = 4.0;
/// The radius of the dots where the measurement's ends cross its trace, in points.
const MEASURE_DOT: f32 = 2.5;
/// Width of the selected annotation's outline, in points.
const OUTLINE_WIDTH: f32 = 2.0;

/// Where the parts of the trace region are in one frame, in points, and what sizes them.
struct Region {
    /// All of it.
    full: Rect,
    traces: Rect,
    names: Rect,
    axis: Rect,
    /// The scrollbars for time (unless the minimap is there) and rows.
    time_bar: Option<Rect>,
    row_bar: Rect,
    minimap: Option<Rect>,
    drum: Option<Rect>,
    /// The width and height of `traces` in physical pixels, and pixels per point.
    size_px: [u32; 2],
    ppp: f32,
    /// The names column's width, and how narrow and wide it can be dragged.
    names_width: f32,
    names_drag: RangeInclusive<f32>,
    /// The fonts of the axis and other small labels, and of the names.
    small: FontId,
    body: FontId,
}

impl Region {
    /// The height of the trace area, which slots are fractions of.
    fn height(&self) -> f64 {
        f64::from(self.traces.height())
    }
}

/// A row with absolute values as it is drawn: its place, baseline (as the scene has it) and
/// amplitude.
struct AbsoluteRow {
    channel: ChannelId,
    slot: Slot,
    baseline: f64,
    amplitude: f64,
}

impl Viewer {
    /// Channel names, traces, the time axis, both scrollbars or the row scrollbar and the
    /// minimap. Returns what the minimap asked for, its height already limited.
    pub(super) fn trace_region(
        &mut self,
        ui: &mut Ui,
        gpu: &Gpu,
        keymap: &Keymap,
    ) -> minimap::Shown {
        let id = egui::Id::unique("kymo traces");
        let region = self.lay_out(ui);
        ui.advance_cursor_after_rect(region.full);
        let (traces, names) = (region.traces, region.names);
        let [width_px, height_px] = region.size_px;
        if width_px == 0 || height_px == 0 {
            self.hover = Hover::default();
            self.pointed.clear();
            self.minimap_pointer = None;
            self.scale_bars.clear();
            return minimap::Shown::default();
        }
        self.layout = Some(Layout {
            traces,
            names,
            time_bar: region.time_bar,
            row_bar: region.row_bar,
            minimap: region.minimap,
            drum: region.drum,
        });

        self.handle_input(ui, id, keymap, traces, names, region.axis, width_px);
        let now = ui.input(|i| i.time);
        // Keys, menus and buttons move the window and scale the traces over a moment, from
        // where they are drawn, as rows move to new places.
        let seconds = if self.animations {
            motion::SECONDS
        } else {
            0.0
        };
        self.advance_window(ui.ctx(), now, seconds);
        self.play_on(ui, now, width_px);
        let names_drag = region.names_drag.clone();
        self.names_edge(ui, id, region.names_width, names_drag, traces);
        // Before the minimap, whose rows follow the filters too.
        self.follow_filters(ui.ctx(), now);
        let asked = self.show_bars(ui, id, &region, keymap);
        self.point(ui, &region);
        self.follow_paper_scale(ui.ctx(), traces);
        self.request_tiles(width_px);

        let visuals = ui.visuals();
        let painter = ui.painter_at(traces.union(names).union(region.axis));
        let overlay = painter.with_clip_rect(traces);
        painter.rect_filled(traces, 0.0, visuals.extreme_bg_color);
        self.draw_menu_row(&painter, &region, visuals);
        self.draw_time_axis(ui, &painter, &region);
        // Rows on their way to new places are drawn there, those going too (from the
        // tiles they had), with what goes with them: annotations of their channels, scale
        // bars and measurement dots.
        if self.motion.follow(&self.view, now, seconds) {
            ui.ctx().request_repaint();
        }
        if self.motion.started() {
            self.bars_from = self
                .scale_bars
                .iter()
                .map(|(b, r)| (b.group.clone(), *r))
                .collect();
        }
        // Annotations behind the traces; their labels go on top, below.
        self.draw_annotations(&overlay, &region, visuals);

        let slots = self.motion.rows(&self.view);
        let mut drawn = self.view.tile_view(width_px);
        drawn.channels = slots.iter().map(|&(c, _)| c).collect();
        let picture = self.picture(ui.ctx(), &drawn, now);
        self.missing = picture.missing();
        self.faded = !picture.faded.draw.is_empty();
        let query = picture.drawn();
        let hidden = self.fit_waiting(ui.ctx(), &query, width_px, now);
        let scene = self.scene(&slots, &region, visuals, hidden);
        let absolute = self.absolute_rows(&scene, &slots);
        let label_height = ui.fonts_mut(|f| f.row_height(&region.small));
        let values = self.values_of(&absolute, region.height(), f64::from(label_height));
        let edges = self.edges_of(&scene, &slots, &query);
        // Under the traces, as the grid is.
        self.draw_zero_lines(&overlay, &region, &values, visuals);
        let frame = picture.frame(&self.document.recording, &scene, &self.signal, |c| {
            self.recorded_mean(c)
        });
        gpu.paint(&painter, traces, frame, self.serial);
        if let Some(error) = gpu.error() {
            draw_error(&painter, &region, error, visuals);
        }

        self.draw_annotation_labels(&overlay, &region, visuals);
        self.scale_bars = if self.show_scale_bars && !hidden {
            self.draw_scale_bars(&overlay, traces, &region.small, visuals)
        } else {
            Vec::new()
        };
        let height = region.height();
        draw_row_values(&overlay, traces, height, &values, &region.small, visuals);
        for &(channel, slot, side) in &edges {
            let color = self.channel_color(channel, visuals);
            draw_edge_marker(&overlay, traces, height, slot, side, color, visuals);
        }
        self.edges = edges.into_iter().map(|(c, _, side)| (c, side)).collect();
        self.row_values = values.into_iter().map(|(c, _, v)| (c, v)).collect();
        self.measure_label_width = self
            .draw_measurement(ui, id, &overlay, traces, width_px)
            .unwrap_or(0.0);
        if let Some(start @ (channel, time)) = self.measure_start {
            self.draw_trace_dots(&overlay, traces, channel, &[time], width_px, visuals);
            let fonts = [&region.body, &region.small];
            self.draw_start_value(&overlay, traces, start, width_px, fonts, visuals);
        }
        self.draw_names(&painter, &region, &slots, visuals);
        if let Some(rect) = region.drum {
            let (window, duration) = (self.view.shown(), self.view.duration());
            let front = (window.start + window.end) / 2.0 / duration;
            let textures = self.minimap.textures();
            let size = (duration as f32, traces.width());
            drum::draw(ui.painter(), rect, textures, front as f32, size, visuals);
            if self.drum_hovered {
                drum::draw_symbol(ui.painter(), rect, self.playing());
            }
        }
        asked
    }

    /// Where everything in the trace region goes this frame, in all the room `ui` has.
    fn lay_out(&mut self, ui: &Ui) -> Region {
        let full = ui.available_rect_before_wrap();
        let small = TextStyle::Small.resolve(ui.style());
        let body = TextStyle::Body.resolve(ui.style());
        let bar = scrollbar::THICKNESS;
        let widest = self.names_width(ui, &body);
        let fitted = widest.min(NAMES_MAX_EMS * body.size) + 2.0 * NAME_PADDING;
        // No wider than all names need, as more room would show nothing more.
        let widest_drag = (widest + 2.0 * NAME_PADDING).min(full.width() * NAMES_DRAG_MAX_FRACTION);
        let narrowest_drag = (NAMES_DRAG_MIN_EMS * body.size + 2.0 * NAME_PADDING)
            .min(fitted)
            .min(widest_drag);
        let names_width = match self.names_dragged {
            Some(width) => width.clamp(narrowest_drag, widest_drag),
            None => fitted.min(full.width() * NAMES_MAX_FRACTION),
        };
        // The room for a name: from the column's width before the trace area's edge is
        // rounded to a pixel, which would otherwise shorten the widest names in some frames
        // and not in others as the edge moves (with the sidebar's).
        self.name_room = names_width - 2.0 * NAME_PADDING;
        let axis_height = TICK + ui.fonts_mut(|f| f.row_height(&small)) + 4.0;

        // Trace area on whole physical pixels, so its columns are the renderer's.
        let ppp = ui.pixels_per_point();
        let px = |v: f32| (v * ppp).round();
        let left = px(full.left() + names_width);
        let right = px(full.right() - bar - 2.0).max(left);
        let top = px(full.top());
        let minimap_height = self
            .show_minimap
            .then(|| minimap::height(self.minimap_height, full.height()));
        let below = minimap_height.unwrap_or(bar);
        let bottom = px(full.bottom() - below - axis_height).max(top);
        let traces = Rect::from_min_max(pos2(left, top) / ppp, pos2(right, bottom) / ppp);
        // On whole physical pixels, as the minimap's window is.
        let below = Rect::from_min_max(
            pos2(traces.left(), px(full.bottom() - below) / ppp),
            pos2(traces.right(), (full.bottom() * ppp).floor() / ppp),
        );
        let (time_bar, minimap) = match minimap_height {
            Some(_) => (None, Some(below)),
            None => (Some(below), None),
        };
        Region {
            full,
            traces,
            names: Rect::from_min_max(pos2(full.left(), traces.top()), traces.left_bottom()),
            axis: Rect::from_min_max(
                traces.left_bottom(),
                pos2(traces.right(), traces.bottom() + axis_height),
            ),
            time_bar,
            row_bar: Rect::from_min_max(
                pos2(full.right() - bar, traces.top()),
                pos2(full.right(), traces.bottom()),
            ),
            minimap,
            drum: minimap.and_then(|rect| drum::place(rect, full.left(), NAME_PADDING)),
            size_px: [(right - left) as u32, (bottom - top) as u32],
            ppp,
            names_width,
            names_drag: narrowest_drag..=widest_drag,
            small,
            body,
        }
    }

    /// Moves the window on while the recording plays, and stops at its end.
    fn play_on(&mut self, ui: &Ui, now: f64, width_px: u32) {
        if !self.playback.playing() {
            return;
        }
        // Changes on their way (a zoom, a jump) arrive first, as a pan would cut them short.
        let changing = self.view.changing();
        let held = changing
            || self.drum_coast.is_some()
            || ui.input(|i| i.pointer.any_down() || i.modifiers.shift);
        let start = self.view.start();
        let pixel = self.view.span() / f64::from(width_px.max(1));
        let speed = f64::from(self.playback_speed.factor());
        if let Some(next) = self.playback.advance(now, speed, held, start, pixel) {
            self.view.pan(next - start);
        }
        if self.view.at_end() && !changing {
            self.playback.pause();
        } else {
            ui.ctx().request_repaint();
        }
    }

    /// Moves the window and the scales on their way, and springs back what was pulled
    /// beyond the recording's edges.
    fn advance_window(&mut self, ctx: &egui::Context, now: f64, seconds: f64) {
        let mut springing = self.view.advance(now, seconds);
        for elastic in &mut self.elastic {
            springing |= elastic.advance(now);
        }
        self.view
            .set_overscroll(self.elastic.map(|elastic| elastic.offset()));
        if springing {
            ctx.request_repaint();
        }
    }

    /// The scrollbars or the minimap, and the view moved as they ask. Returns what the
    /// minimap asked for, its height already limited.
    fn show_bars(
        &mut self,
        ui: &mut Ui,
        id: egui::Id,
        region: &Region,
        keymap: &Keymap,
    ) -> minimap::Shown {
        if let Some(bar) = region.time_bar
            && let Some(start) = scrollbar::show(
                ui,
                id.with("time"),
                bar,
                false,
                self.view.duration(),
                self.view.time(),
            )
        {
            self.view.pan(start - self.view.start());
        }
        self.minimap_pointer = None;
        let mut asked = match region.minimap {
            Some(rect) => self.show_minimap(ui, id, region, rect),
            None => minimap::Shown::default(),
        };
        if let Some(rect) = region.drum {
            let action = self.turn_drum(ui, id, rect, region.traces.width(), keymap);
            asked.action = asked.action.or(action);
        }
        let rows = self.view.rows() as f64;
        if let Some(top) = scrollbar::show(
            ui,
            id.with("rows"),
            region.row_bar,
            true,
            self.view.row_count() as f64,
            self.view.top()..self.view.top() + rows,
        ) {
            self.view.set_top(top);
        }
        asked
    }

    /// The drum's input: a click plays or pauses, a drag turns it, the traces following (it
    /// turns on for a moment if let go while moving, as animations play), and
    /// a right-click offers the playback speeds. Returns what the app is to do.
    fn turn_drum(
        &mut self,
        ui: &Ui,
        id: egui::Id,
        rect: Rect,
        width: f32,
        keymap: &Keymap,
    ) -> Option<Action> {
        let mut asked = None;
        let playable = self.playable();
        let response = ui.interact(rect, id.with("drum"), Sense::click_and_drag());
        let label = if self.playing() { "Pause" } else { "Play" };
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, playable, label));
        self.drum_hovered = playable && response.hovered() && !response.dragged();
        // A press anywhere stops the drum; on it, that is all it does unless it drags on.
        if ui.input(|i| i.pointer.any_pressed()) {
            self.drum_caught = self.drum_coast.take().is_some();
        }
        if playable && response.clicked() && !self.drum_caught {
            asked = Some(Action::TogglePlayback);
        }
        // Later times come from the right.
        let per_point = -drum::seconds_per_point(self.view.duration() as f32, width);
        if response.dragged_by(egui::PointerButton::Primary) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            self.view
                .pan(f64::from(response.drag_delta().x * per_point));
        } else if response.drag_stopped_by(egui::PointerButton::Primary) && self.animations {
            let speed = ui.input(|i| i.pointer.velocity().x);
            self.drum_coast = Coast::new(speed).map(|coast| (coast, self.view.start()));
        }
        // Until the window moves in another way, or no further.
        if let Some((coast, start)) = self.drum_coast.take()
            && self.view.start() == start
        {
            let (turned, on) = coast.advance(ui.input(|i| i.stable_dt));
            self.view.pan(f64::from(turned * per_point));
            let now = self.view.start();
            self.drum_coast = on.filter(|_| now != start).map(|coast| (coast, now));
            ui.ctx().request_repaint();
        }
        response.context_menu(|ui| {
            ui.weak("Playback Speed");
            for speed in Speed::ALL {
                let on = speed == self.playback_speed;
                if check_item(ui, true, on, true, speed.label(), None).clicked() {
                    asked = Some(Action::PlaybackSpeed(speed));
                    ui.close();
                }
            }
        });
        if playable {
            let shortcut = shortcut_hint(Action::TogglePlayback, keymap);
            response.on_hover_text(format!("{label}{shortcut}"));
        }
        asked
    }

    fn show_minimap(
        &mut self,
        ui: &mut Ui,
        id: egui::Id,
        region: &Region,
        rect: Rect,
    ) -> minimap::Shown {
        let service = live(&self.service);
        let mut asked = self.minimap.show(
            ui,
            id.with("minimap"),
            rect,
            region.size_px[0],
            &minimap::Input {
                store: &self.document.annotations,
                legend: &self.legend,
                duration: self.view.duration(),
                window: self.view.time(),
                view: &self.view,
                service,
            },
        );
        if let Some(start) = asked.start {
            self.view.pan(start - self.view.start());
        }
        if let Some(top) = asked.top {
            self.view.set_top(top);
        }
        asked.height = asked
            .height
            .map(|h| minimap::height(h, region.full.height()));
        if let Some(height) = asked.height {
            self.minimap_height = height;
        }
        self.minimap_pointer = asked.pointer.take().map(|p| {
            (
                p.time,
                p.channel,
                status::annotations_text(p.under.iter().map(String::as_str)),
            )
        });
        asked
    }

    /// Finds what the pointer is over.
    fn point(&mut self, ui: &Ui, region: &Region) {
        let pointer = ui.input(|i| i.pointer.hover_pos());
        self.hover = self.hover_at(pointer, region.traces, region.names);
        self.pointed = match self.hover.time {
            Some(time) => {
                let width_px = region.size_px[0];
                let x = self.view.x_at(time, f64::from(width_px));
                let slack = (POINTER_SLACK * region.ppp).round() as u32;
                let under = annotations::under(
                    &self.view,
                    &self.document.annotations,
                    &self.legend,
                    width_px,
                    x,
                    slack,
                    self.hover.channel,
                )
                .into_iter()
                .map(|a| a.data.description.as_str());
                status::annotations_text(under)
            }
            None => String::new(),
        };
    }

    /// Gives the view the trace area's size in millimeters, and Paper Scale as it is set.
    fn follow_paper_scale(&mut self, ctx: &egui::Context, traces: Rect) {
        if let Some(density) = self.density {
            let per_mm = density.points_per_mm(ctx.pixels_per_point());
            self.view
                .set_area_mm([traces.width(), traces.height()].map(|x| f64::from(x) / per_mm));
        }
        // Animated but as the recording opens.
        if self.view.paper_scale() != self.paper_scale {
            let animate = self.first_frame.is_some();
            self.view.set_paper_scale(self.paper_scale, animate);
        }
    }

    /// Asks for the tiles and window means the view needs and that aren't there yet.
    fn request_tiles(&mut self, width_px: u32) {
        self.width_px = width_px;
        let rec = &self.document.recording;
        let service = live(&self.service);
        let budget = service.cache().budget() / PREFETCH_SHARE;
        if let Some((generation, keys)) = self.view.request(rec, width_px, budget) {
            service.submit(generation, keys);
        }
        let whole = service.progress().complete;
        if let Some(windows) = self.view.mean_request(rec, whole) {
            service.request_means(windows);
        }
        self.means_pending = !service.means_done(self.view.mean_windows());
    }

    /// The row whose menu is open, across its name and trace: rounded at its ends, on the
    /// right only where the recording ends, as it goes on beyond the window otherwise.
    fn draw_menu_row(&self, painter: &egui::Painter, region: &Region, visuals: &egui::Visuals) {
        let Some(channel) = self.menu_channel else {
            return;
        };
        let height = region.height();
        let slot = self.motion.slot(channel);
        let top = region.traces.top() + (slot.top * height) as f32;
        let y = Rangef::new(top, top + (slot.height * height) as f32);
        let row = Rect::from_x_y_ranges(region.names.left()..=region.traces.right(), y);
        let end = if self.view.time().end >= self.view.duration() {
            4
        } else {
            0
        };
        let corners = egui::CornerRadius {
            nw: 4,
            sw: 4,
            ne: end,
            se: end,
        };
        painter.rect_filled(row, corners, visuals.text_color().gamma_multiply(0.08));
    }

    /// The dotted grid lines' pattern.
    fn dots(&mut self, ctx: &egui::Context) -> egui::TextureId {
        self.dots.get_or_insert_with(|| dotted::texture(ctx)).id()
    }

    /// The time axis below the traces, and its grid lines behind them.
    fn draw_time_axis(&mut self, ui: &Ui, painter: &egui::Painter, region: &Region) {
        let visuals = ui.visuals();
        let (full, traces, axis, ppp) = (region.full, region.traces, region.axis, region.ppp);
        let width = f64::from(traces.width());
        let labels = ui.painter_at(Rect::from_x_y_ranges(full.x_range(), axis.y_range()));
        let grid_color = visuals.widgets.noninteractive.bg_stroke.color;
        let label_color = visuals.weak_text_color();
        let widest = ui.fonts_mut(|f| {
            f.layout_no_wrap("00:00:00.00".into(), region.small.clone(), label_color)
                .size()
                .x
        });
        // Dotted, so they don't read as annotation onsets or measurement edges.
        let mut time_lines = Dots::new(traces, ppp, self.dots(ui.ctx()));
        // None beyond the recording's edges, where rubber banding shows nothing.
        let ticked = 0.0..=self.view.duration();
        let spacing = f64::from(widest + LABEL_GAP);
        let ticks = match self.wall_clock() {
            Some(clock) => clock.ticks(self.view.shown(), width, spacing),
            None => axis::ticks(self.view.shown(), width, spacing),
        };
        for tick in ticks.into_iter().filter(|t| ticked.contains(&t.time)) {
            let x = traces.left() + self.view.x_at(tick.time, width) as f32;
            time_lines.vline(x, traces.y_range(), grid_color);
            let x = (x * ppp).round() / ppp + 0.5 / ppp;
            painter.vline(x, axis.top()..=axis.top() + TICK, (1.0, label_color));
            // Centered on the tick; at the ends, shifted inward to stay whole.
            let galley = painter.layout_no_wrap(tick.label, region.small.clone(), label_color);
            let width = galley.size().x;
            let left =
                (x - width / 2.0).clamp(full.left(), (full.right() - width).max(full.left()));
            labels.galley(pos2(left, axis.top() + TICK + 1.0), galley, label_color);
        }
        painter.add(time_lines.into_shape());
    }

    /// The annotations' bands and lines, and the selection's outline in its annotation's
    /// color.
    fn draw_annotations(
        &mut self,
        painter: &egui::Painter,
        region: &Region,
        visuals: &egui::Visuals,
    ) {
        let (traces, ppp) = (region.traces, region.ppp);
        let (width_px, height) = (region.size_px[0], region.height());
        self.marks = annotations::marks(
            &self.view,
            &self.document.annotations,
            &self.legend,
            width_px,
            |text| {
                let width = painter
                    .layout_no_wrap(text.to_owned(), region.small.clone(), Color32::PLACEHOLDER)
                    .size()
                    .x;
                f64::from((width + ANNOTATION_LABEL_PAD + ANNOTATION_LABEL_GAP) * ppp)
            },
        );
        let x_of = |column: u32| traces.left() + column as f32 / ppp;
        // A mark of a channel's annotation where its row is drawn, as opaque as the row.
        let rect_of = |mark: &annotations::Mark| {
            let (y, opacity) = match mark.span {
                annotations::Span::All => (0.0..height, 1.0),
                annotations::Span::Row(row) => {
                    let slot = self.motion.slot(self.view.row_channels()[row]);
                    let top = slot.top * height;
                    (top..top + slot.height * height, slot.opacity as f32)
                }
            };
            let top = traces.top();
            let y = Rangef::new(top + y.start as f32, top + y.end as f32);
            let x = Rangef::new(x_of(mark.columns.start), x_of(mark.columns.end));
            (Rect::from_x_y_ranges(x, y), opacity)
        };
        for band in &self.marks.bands {
            let (rect, opacity) = rect_of(band);
            let color = annotation_color(band.color, visuals).gamma_multiply(BAND_ALPHA * opacity);
            painter.rect_filled(rect, 0.0, color);
        }
        for line in &self.marks.lines {
            let (rect, opacity) = rect_of(line);
            let color = annotation_color(line.color, visuals).gamma_multiply(opacity);
            painter.rect_filled(rect, 0.0, color);
        }

        self.outline = self
            .selected
            .and_then(|id| self.document.annotations.get(id))
            .and_then(|a| {
                let columns = annotations::extent(&self.view, &a.data, width_px)?;
                let color = self.legend.of(&a.data)?.color;
                let x = Rangef::new(x_of(columns.start), x_of(columns.end));
                let mut rect = Rect::from_x_y_ranges(x, traces.y_range());
                if columns.len() == 1 {
                    // A line: the outline goes around it.
                    rect = rect.expand2(vec2(OUTLINE_WIDTH, 0.0));
                }
                painter.rect_stroke(
                    rect,
                    0.0,
                    Stroke::new(OUTLINE_WIDTH, annotation_color(color, visuals)),
                    StrokeKind::Inside,
                );
                Some(rect)
            });
    }

    /// The annotations' labels, each on a plate of the traces' background, so dense traces
    /// don't hide it; the plates are narrower than the gap between labels and leave the
    /// onset's line free.
    fn draw_annotation_labels(
        &self,
        painter: &egui::Painter,
        region: &Region,
        visuals: &egui::Visuals,
    ) {
        let plate = visuals.extreme_bg_color.gamma_multiply(LABEL_PLATE_ALPHA);
        for label in &self.marks.labels {
            let color = annotation_text_color(annotation_color(label.color, visuals), visuals);
            let galley = painter.layout_no_wrap(label.text.clone(), region.small.clone(), color);
            let pos = pos2(
                region.traces.left() + label.x as f32 / region.ppp + ANNOTATION_LABEL_PAD,
                region.traces.top() + 1.0,
            );
            let rect =
                Rect::from_min_size(pos, galley.size()).expand2(vec2(LABEL_PLATE_MARGIN, 0.0));
            painter.rect_filled(rect, 2.0, plate);
            painter.galley(pos, galley, color);
        }
    }

    /// Fits the scale if a fit waits and `query` has every tile it needs. Returns whether
    /// the traces are to stay hidden, as the fit on opening still waits.
    fn fit_waiting(&mut self, ctx: &egui::Context, query: &Query, width_px: u32, now: f64) -> bool {
        // With Paper Scale a recording opens at the types' sensitivities, fitted only where
        // there are none; fitted all the same for when Paper Scale is turned off.
        let paper_opening = self.opening_fit && self.view.paper_scale();
        let ready = query.missing.is_empty() && self.switching.is_none();
        if self.auto_scale && ready && self.view.arrived() {
            let recording = &self.document.recording;
            let mut fit = scale::fit(recording, &self.view, &self.signal, query, width_px);
            if self.opening_fit {
                // Stim channels open at 1 per row, where every code shows, if cut off: one
                // large code at the start would flatten all others.
                fit.retain(|group, _| {
                    !matches!(group, ScaleGroup::Channel(c) if self.view.kind_of(*c).is_stim())
                });
            }
            if paper_opening {
                self.view.fit_before_paper(&fit);
            }
            if std::mem::take(&mut self.fit_without_standard) || paper_opening {
                fit.retain(|group, _| self.view.without_standard(group));
            }
            self.view.set_amplitudes(fit, !self.opening_fit);
            self.auto_scale = false;
        }
        let first_frame = *self.first_frame.get_or_insert(now);
        self.opening_fit &= self.auto_scale;
        let waited = now - first_frame;
        let hidden = self.opening_fit && waited < OPENING_WAIT;
        if hidden {
            ctx.request_repaint_after_secs((OPENING_WAIT - waited) as f32);
        }
        hidden
    }

    /// What the renderer draws in `slots`; no rows while the traces are `hidden`.
    fn scene(
        &self,
        slots: &[(ChannelId, Slot)],
        region: &Region,
        visuals: &egui::Visuals,
        hidden: bool,
    ) -> Scene {
        let text = rgba(visuals.text_color());
        let mut scene = Scene::from_slots(&self.view, slots, region.size_px, text);
        scene.antialias = self.antialias;
        scene.trace_width = self.trace_width * region.ppp;
        for (row, (_, slot)) in scene.rows.iter_mut().zip(slots) {
            row.color = faded(rgba(self.channel_color(row.channel, visuals)), slot.opacity);
            row.baseline = self.baseline(row.channel);
        }
        if hidden {
            scene.rows.clear();
        }
        scene
    }

    /// The rows of `scene` with absolute values: neither stim, nor removing the offset, nor
    /// centered by a high-pass.
    fn absolute_rows(&self, scene: &Scene, slots: &[(ChannelId, Slot)]) -> Vec<AbsoluteRow> {
        scene
            .rows
            .iter()
            .zip(slots)
            .filter(|(row, _)| {
                let c = row.channel;
                !self.view.kind_of(c).is_stim()
                    && !self.view.removes_offset(c)
                    && !self.signal.high_passed(c)
            })
            .map(|(row, &(channel, slot))| AbsoluteRow {
                channel,
                slot,
                baseline: row.baseline,
                amplitude: self.view.channel_amplitude(channel),
            })
            .collect()
    }

    /// What each of `rows` spans, in a trace area `height` points high with labels
    /// `label_height` high.
    fn values_of(
        &mut self,
        rows: &[AbsoluteRow],
        height: f64,
        label_height: f64,
    ) -> Vec<(ChannelId, Slot, RowValues)> {
        let revision = self.view.kinds_revision();
        let mut cache = std::mem::take(&mut self.row_values_cache);
        let values = rows
            .iter()
            .map(|row| {
                let (c, slot) = (row.channel, row.slot);
                let room = label_height / (slot.height * height).max(f64::MIN_POSITIVE);
                let key = (
                    row.baseline.to_bits(),
                    row.amplitude.to_bits(),
                    room.to_bits(),
                    revision,
                );
                if let Some((cached, values)) = cache.get(&c)
                    && *cached == key
                {
                    return (c, slot, values.clone());
                }
                // The unit only for rows with room for labels: a zero line's place is the
                // same in any.
                let values = if room <= MAX_LABEL_ROOM {
                    let (unit, factor) = reading_unit(&self.document.recording, &self.view, c);
                    row_values(row.baseline, row.amplitude, factor, &unit, room)
                } else {
                    row_values(row.baseline, row.amplitude, 1.0, "", room)
                };
                cache.insert(c, (key, values.clone()));
                (c, slot, values)
            })
            .collect();
        // Rows gone from the screen leave the cache, so it stays as large as the screen.
        cache.retain(|c, _| rows.iter().any(|row| row.channel == *c));
        self.row_values_cache = cache;
        values
    }

    /// The rows of `scene` whose trace is wholly beyond an edge, for a marker there. Those
    /// centered on their window mean are left out, as it lies within what the window draws.
    fn edges_of(
        &self,
        scene: &Scene,
        slots: &[(ChannelId, Slot)],
        query: &Query,
    ) -> Vec<(ChannelId, Slot, Edge)> {
        let spans: HashMap<ChannelId, (f64, f64)> = scene
            .rows
            .iter()
            .filter(|row| {
                let c = row.channel;
                !self.view.removes_offset(c) || self.signal.high_passed(c)
            })
            .map(|row| {
                let amplitude = self.view.channel_amplitude(row.channel);
                (row.channel, (row.baseline, amplitude))
            })
            .collect();
        let recording = &self.document.recording;
        let sides = scale::window_edges(recording, &self.view, &self.signal, query, &spans);
        slots
            .iter()
            .filter_map(|&(channel, slot)| Some((channel, slot, *sides.get(&channel)?)))
            .collect()
    }

    /// A line where 0 falls in each row of `values`: dotted, so it never reads as a flat
    /// trace.
    fn draw_zero_lines(
        &mut self,
        painter: &egui::Painter,
        region: &Region,
        values: &[(ChannelId, Slot, RowValues)],
        visuals: &egui::Visuals,
    ) {
        let traces = region.traces;
        let zero_color = visuals.widgets.noninteractive.bg_stroke.color;
        let mut lines = Dots::new(traces, region.ppp, self.dots(painter.ctx()));
        for (_, slot, values) in values {
            if let Some(zero) = values.zero {
                let y = (slot.center() - zero * slot.height / 2.0) * region.height();
                let color = zero_color.gamma_multiply(slot.opacity as f32);
                lines.hline(traces.top() + y as f32, traces.x_range(), color);
            }
        }
        painter.add(lines.into_shape());
    }

    /// Channel names, centered on their rows, shortened in the middle where too long.
    fn draw_names(
        &self,
        painter: &egui::Painter,
        region: &Region,
        slots: &[(ChannelId, Slot)],
        visuals: &egui::Visuals,
    ) {
        let painter = painter.with_clip_rect(region.names);
        for &(channel, slot) in slots {
            let y = region.traces.top() + (slot.center() * region.height()) as f32;
            let pointed = self.hover.channel == Some(channel) || self.menu_channel == Some(channel);
            let color = if pointed && !self.view.is_bad(channel) {
                visuals.strong_text_color()
            } else {
                self.channel_color(channel, visuals)
            };
            let color = color.gamma_multiply(slot.opacity as f32);
            let name = &self.document.recording.channel(channel).name;
            let short = elide_middle(painter.ctx(), name, &region.body, self.name_room);
            painter.text(
                pos2(region.names.left() + NAME_PADDING, y),
                Align2::LEFT_CENTER,
                short.as_deref().unwrap_or(name),
                region.body.clone(),
                color,
            );
        }
    }

    /// Width of the widest channel name in `font`.
    fn names_width(&mut self, ui: &Ui, font: &FontId) -> f32 {
        if let Some((size, width)) = self.names_width
            && size == font.size
        {
            return width;
        }
        let width = ui.fonts_mut(|f| {
            self.document
                .recording
                .channels()
                .iter()
                .map(|c| {
                    f.layout_no_wrap(c.name.clone(), font.clone(), Color32::WHITE)
                        .size()
                        .x
                })
                .fold(0.0, f32::max)
        });
        self.names_width = Some((font.size, width));
        width
    }

    /// The measurement over the traces: a shaded band between a line at either end, on
    /// whole pixels, and its label in an area of its own (text that screen readers read)
    /// at the band's top, beside its later end or, without room there, its earlier one.
    /// Returns the label's width, if it is shown.
    fn draw_measurement(
        &self,
        ui: &Ui,
        id: egui::Id,
        painter: &egui::Painter,
        traces: Rect,
        width_px: u32,
    ) -> Option<f32> {
        let measurement = self.measurement?;
        let rec = &self.document.recording;
        let span = measurement.span(rec);
        let width = f64::from(traces.width());
        let ppp = ui.pixels_per_point();
        let x = |t: f64| {
            let x = traces.left() + self.view.x_at(t, width) as f32;
            (x * ppp).round() / ppp
        };
        let (left, right) = (x(span.start), x(span.end));
        if right < traces.left() || left > traces.right() {
            return None;
        }
        let visuals = ui.visuals();
        let color = visuals.strong_text_color();
        let band = Rect::from_x_y_ranges(left..=right, traces.y_range());
        painter.rect_filled(band, 0.0, color.gamma_multiply(MEASURE_ALPHA));
        for x in [left, right] {
            let line = Rect::from_x_y_ranges(x..=x + 1.0 / ppp, traces.y_range());
            painter.rect_filled(line, 0.0, color);
        }

        let ends = [span.start, span.end];
        self.draw_trace_dots(
            painter,
            traces,
            measurement.channel,
            &ends,
            width_px,
            visuals,
        );

        // Two lines: the interval and its frequency at a glance, then the channel and its
        // peak-to-peak amplitude in the band; the rest is in the status line.
        let body = TextStyle::Body.resolve(ui.style());
        let small = TextStyle::Small.resolve(ui.style());
        let mut interval = LayoutJob::default();
        let duration = measure::duration_text(&span);
        interval.append(&duration, 0.0, TextFormat::simple(body.clone(), color));
        if let Some(frequency) = measure::frequency_text(&span) {
            let format = TextFormat::simple(body, color);
            interval.append(&format!(" {frequency}"), MEASURE_LABEL_SPACE, format);
        }
        let rec = &self.document.recording;
        let (unit, factor) = reading_unit(rec, &self.view, measurement.channel);
        let peak_to_peak = self
            .band_extremes(measurement.channel, &span)
            .map(|(lo, hi)| (hi - lo) * factor.abs());
        let mut values = LayoutJob::default();
        let name = &rec.channel(measurement.channel).name;
        let text = visuals.text_color();
        values.append(name, 0.0, TextFormat::simple(small.clone(), text));
        let amplitude = format!(" {}", measure::amplitude_text(peak_to_peak, &unit));
        values.append(
            &amplitude,
            MEASURE_LABEL_SPACE,
            TextFormat::simple(small.clone(), color),
        );

        let top = traces.top() + ui.fonts_mut(|f| f.row_height(&small)) + MEASURE_LABEL_TOP;
        let room = self.measure_label_width + MEASURE_LABEL_GAP;
        let (pivot, at) = if right + room <= traces.right() {
            (Align2::LEFT_TOP, right + MEASURE_LABEL_GAP)
        } else if left - room >= traces.left() {
            (Align2::RIGHT_TOP, left - MEASURE_LABEL_GAP)
        } else {
            (Align2::RIGHT_TOP, right - MEASURE_LABEL_GAP)
        };
        let plate = visuals.extreme_bg_color.gamma_multiply(LABEL_PLATE_ALPHA);
        let shown = egui::Area::new(id.with("measurement"))
            .pivot(pivot)
            .fixed_pos(pos2(at, top))
            .constrain_to(traces)
            .interactable(false)
            .accessible_name(self.measurement_details(measurement, &span))
            .show(ui.ctx(), |ui| {
                egui::Frame::new()
                    .fill(plate)
                    .corner_radius(2.0)
                    .inner_margin(vec2(MEASURE_LABEL_MARGIN, 2.0))
                    .show(ui, |ui| {
                        // Never wrapped: the area lays out in last frame's size, which a
                        // longer text would otherwise wrap to.
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        ui.style_mut().interaction.selectable_labels = false;
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(interval);
                        ui.label(values);
                    });
            });
        Some(shown.response.rect.width())
    }

    /// Dots where `channel`'s trace is at `times`: a measurement's ends, or where one would
    /// start while ⇧ is held. Where the row is on screen and the times read values (not
    /// envelopes).
    fn draw_trace_dots(
        &self,
        painter: &egui::Painter,
        traces: Rect,
        channel: ChannelId,
        times: &[f64],
        width_px: u32,
        visuals: &egui::Visuals,
    ) {
        for &t in times {
            if let Some(at) = self.trace_point(traces, channel, t, width_px) {
                painter.circle(
                    at,
                    MEASURE_DOT,
                    visuals.strong_text_color(),
                    Stroke::new(1.0, visuals.extreme_bg_color),
                );
            }
        }
    }

    /// Where `channel`'s trace is at time `t` on screen: where its row is shown, `t` reads
    /// a value (not an envelope) and the point is within its row's clip.
    fn trace_point(&self, traces: Rect, channel: ChannelId, t: f64, width_px: u32) -> Option<Pos2> {
        let slot = self.motion.slot(channel);
        if !slot.shows() {
            return None;
        }
        let height = f64::from(traces.height());
        let row_height = slot.height * height;
        let center = slot.center() * height;
        let amplitude = self.view.channel_amplitude(channel);
        if !(amplitude > 0.0 && amplitude.is_finite()) {
            return None;
        }
        let per_unit = row_height / (2.0 * amplitude);
        let baseline = self.baseline(channel);
        // Stim traces are clipped to their rows.
        let rows = if self.view.kind_of(channel).is_stim() {
            let top = traces.top() + (center - row_height / 2.0) as f32;
            Rangef::new(top, top + row_height as f32)
        } else {
            traces.y_range()
        };
        let Some(readout::Reading::Value(v)) = self.read(channel, t, width_px) else {
            return None;
        };
        let y = traces.top() + (center - (v - baseline) * per_unit) as f32;
        let x = traces.left() + self.view.x_at(t, f64::from(traces.width())) as f32;
        (rows.contains(y) && traces.x_range().contains(x)).then(|| pos2(x, y))
    }

    /// Where a ⇧-drag would start, on a plate next to its dot (or, where the time reads an
    /// envelope or the trace is off its row, at the row's middle): its time, then the
    /// channel and its reading as the status line and the measurement read it.
    fn draw_start_value(
        &self,
        painter: &egui::Painter,
        traces: Rect,
        (channel, time): (ChannelId, f64),
        width_px: u32,
        [body, small]: [&FontId; 2],
        visuals: &egui::Visuals,
    ) {
        let rec = &self.document.recording;
        let (unit, factor) = reading_unit(rec, &self.view, channel);
        let Some(reading) = self
            .read(channel, time, width_px)
            .map(|r| r.relative_to(self.reading_baseline(channel)).scaled(factor))
        else {
            return;
        };
        let anchor = match self.trace_point(traces, channel, time, width_px) {
            Some(at) => at,
            None => {
                let slot = self.motion.slot(channel);
                if slot.opacity <= 0.0 {
                    return;
                }
                let height = f64::from(traces.height());
                let y = traces.top() + (slot.center() * height) as f32;
                let x = traces.left() + self.view.x_at(time, f64::from(traces.width())) as f32;
                pos2(x, y.clamp(traces.top(), traces.bottom()))
            }
        };
        // As the measurement's label: the time, then the channel and its reading.
        let color = visuals.strong_text_color();
        let mut job = LayoutJob::default();
        let clock = self.clock();
        let decimals = status::time_decimals(rec.sfreq());
        let at = axis::format_time(time, decimals, clock) + "\n";
        job.append(&at, 0.0, TextFormat::simple(body.clone(), color));
        let name = &rec.channel(channel).name;
        job.append(
            name,
            0.0,
            TextFormat::simple(small.clone(), visuals.text_color()),
        );
        let value = format!(" {}", status::reading_text(reading, &unit));
        let format = TextFormat::simple(small.clone(), color);
        job.append(&value, MEASURE_LABEL_SPACE, format);
        let galley = painter.layout_job(job);
        let margin = vec2(MEASURE_LABEL_MARGIN, 2.0);
        let size = galley.size() + 2.0 * margin;
        let plate = Rect::from_min_size(
            measure::value_label_pos(anchor, size, traces, MEASURE_LABEL_GAP),
            size,
        );
        let fill = visuals.extreme_bg_color.gamma_multiply(LABEL_PLATE_ALPHA);
        painter.rect_filled(plate, 2.0, fill);
        painter.galley(plate.min + margin, galley, color);
    }

    /// The scale bars, at the right edge of `traces`: a line one physical pixel wide in its
    /// type's color with end caps, on whole pixels so it is sharp and symmetric, on a halo
    /// of the background one pixel wide all around, so the traces under it don't blur it;
    /// its label to its left on a plate, as annotation labels have. Rows lower than the
    /// label leave them out, as they would cover their neighbors. Returns them, each with
    /// its bar's rectangle (the caps' width and the line's length, halo not included).
    fn draw_scale_bars(
        &self,
        painter: &egui::Painter,
        traces: Rect,
        font: &FontId,
        visuals: &egui::Visuals,
    ) -> Vec<(ScaleBar, Rect)> {
        let height = f64::from(traces.height());
        let row_height = self.view.row_height(height) as f32;
        if row_height < painter.ctx().fonts_mut(|f| f.row_height(font)) {
            return Vec::new();
        }
        let mut drawn = Vec::new();
        let ppp = painter.ctx().pixels_per_point();
        let background = visuals.extreme_bg_color;
        let plate = background.gamma_multiply(LABEL_PLATE_ALPHA);
        // In physical pixels: the line's column, and the caps' reach to either side of it.
        let column = ((traces.right() - SCALE_BAR_INSET) * ppp).round();
        let reach = (SCALE_BAR_CAP / 2.0 * ppp).round().max(1.0);
        let points = |x0: f32, y0: f32, x1: f32, y1: f32| {
            Rect::from_min_max(pos2(x0, y0) / ppp, pos2(x1, y1) / ppp)
        };
        for bar in scale_bars(&self.document.recording, &self.view) {
            let mut middle = traces.top() + bar.middle as f32 * row_height;
            let half = bar.fraction as f32 * row_height / 2.0;
            let mut first = ((middle - half) * ppp).round();
            let mut last = ((middle + half) * ppp).round().max(first + 2.0);
            // While rows move, from where the group's bar was (a new one fading in).
            let mut opacity = 1.0;
            if let Some(t) = self.motion.progress() {
                let t = t as f32;
                match self.bars_from.iter().find(|(group, _)| *group == bar.group) {
                    Some((_, from)) => {
                        first = egui::lerp(from.top() * ppp..=first, t).round();
                        last = egui::lerp(from.bottom() * ppp..=last, t)
                            .round()
                            .max(first + 2.0);
                        middle = (first + last) / 2.0 / ppp;
                    }
                    None => opacity = t,
                }
            }
            let pieces = [
                points(column, first, column + 1.0, last),
                points(column - reach, first, column + 1.0 + reach, first + 1.0),
                points(column - reach, last - 1.0, column + 1.0 + reach, last),
            ];
            let halo = 1.0 / ppp;
            for piece in pieces {
                painter.rect_filled(piece.expand(halo), 0.0, background.gamma_multiply(opacity));
            }
            let color = type_color(&bar.kind, &self.types, visuals).gamma_multiply(opacity);
            for piece in pieces {
                painter.rect_filled(piece, 0.0, color);
            }
            let rect = pieces[1].union(pieces[2]);
            let galley = painter.layout_no_wrap(bar.label(), font.clone(), color);
            let pos = pos2(
                rect.left() - halo - SCALE_BAR_GAP - galley.size().x,
                middle - galley.size().y / 2.0,
            );
            let label =
                Rect::from_min_size(pos, galley.size()).expand2(vec2(LABEL_PLATE_MARGIN, 0.0));
            painter.rect_filled(label, 2.0, plate.gamma_multiply(opacity));
            painter.galley(pos, galley, color);
            drawn.push((bar, rect));
        }
        drawn
    }
}

/// Each row's values (see [`crate::row_values`]) at the left edge of `traces`, `height`
/// points high: a tick, then the label on a plate of the background, as scale bars have,
/// in the weak text color the time axis has.
fn draw_row_values(
    painter: &egui::Painter,
    traces: Rect,
    height: f64,
    rows: &[(ChannelId, Slot, RowValues)],
    font: &FontId,
    visuals: &egui::Visuals,
) {
    let ppp = painter.ctx().pixels_per_point();
    let plate = visuals.extreme_bg_color.gamma_multiply(LABEL_PLATE_ALPHA);
    for (_, slot, values) in rows {
        let opacity = slot.opacity as f32;
        let color = visuals.weak_text_color().gamma_multiply(opacity);
        for label in &values.labels {
            let y = (slot.center() - label.offset * slot.height / 2.0) * height;
            let y = traces.top() + y as f32;
            let tick = (y * ppp).round() / ppp + 0.5 / ppp;
            painter.hline(
                traces.left()..=traces.left() + TICK,
                tick,
                (1.0 / ppp, color),
            );
            let galley = painter.layout_no_wrap(label.text.clone(), font.clone(), color);
            let pos = pos2(
                traces.left() + TICK + ROW_VALUE_GAP,
                y - galley.size().y / 2.0,
            );
            let rect =
                Rect::from_min_size(pos, galley.size()).expand2(vec2(LABEL_PLATE_MARGIN, 0.0));
            painter.rect_filled(rect, 2.0, plate.gamma_multiply(opacity));
            painter.galley(pos, galley, color);
        }
    }
}

/// A triangle in the middle of a row's edge, pointing out of the row at `side`, where its
/// trace has gone (see [`edge`]): in `color`, on a halo of the traces' background.
fn draw_edge_marker(
    painter: &egui::Painter,
    traces: Rect,
    height: f64,
    slot: Slot,
    side: Edge,
    color: Color32,
    visuals: &egui::Visuals,
) {
    let opacity = slot.opacity as f32;
    let (half, tall) = EDGE_MARKER;
    let x = traces.center().x;
    let (tip, base) = match side {
        Edge::Above => {
            let top = traces.top() + (slot.top * height) as f32 + 1.0;
            (top, top + tall)
        }
        Edge::Below => {
            let bottom = traces.top() + ((slot.top + slot.height) * height) as f32 - 1.0;
            (bottom, bottom - tall)
        }
    };
    let triangle = |grow: f32| {
        let dir = if base > tip { 1.0 } else { -1.0 };
        vec![
            pos2(x, tip - dir * grow),
            pos2(x + half + grow, base + dir * grow / 2.0),
            pos2(x - half - grow, base + dir * grow / 2.0),
        ]
    };
    let halo = visuals.extreme_bg_color.gamma_multiply(opacity);
    painter.add(egui::Shape::convex_polygon(
        triangle(1.0),
        halo,
        Stroke::NONE,
    ));
    painter.add(egui::Shape::convex_polygon(
        triangle(0.0),
        color.gamma_multiply(opacity),
        Stroke::NONE,
    ));
}

/// Why nothing is drawn, in the middle of the trace area.
fn draw_error(painter: &egui::Painter, region: &Region, error: &str, visuals: &egui::Visuals) {
    let galley = painter.layout(
        error.to_owned(),
        region.body.clone(),
        visuals.error_fg_color,
        (region.traces.width() - 40.0).max(100.0),
    );
    let pos = region.traces.center() - galley.size() / 2.0;
    painter.galley(pos, galley, visuals.error_fg_color);
}
