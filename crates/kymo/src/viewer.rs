//! An open recording on screen: the sidebar, the trace area with channel names, time axis
//! and scrollbars, and the status line.

use std::cell::Cell;
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use eframe::egui::{
    self, Align, Align2, AtomExt as _, Color32, CursorIcon, Event, FontId, Modifiers,
    MouseWheelSource, Pos2, Rangef, Rect, Sense, Stroke, StrokeKind, TextFormat, TextStyle,
    TouchPhase, Ui, pos2, text::LayoutJob, vec2,
};
use kymo_core::filter::Band;
use kymo_core::pyramid;
use kymo_core::service::{BuildProgress, TileService};
use kymo_core::stim::EventOptions;
use kymo_core::tile::{Query, View};
use kymo_core::{AnnotationData, AnnotationId, ChannelId, ChannelKind, GridId, Origin};
use kymo_core::{annotation_file, channel_file};

use crate::action::{Action, Gesture};
use crate::annotations::{self, Legend, Marks};
use crate::annotations::{AnnotationColor, AnnotationColors};
use crate::display::{Density, Source};
use crate::document::{Document, Summary, format_duration};
use crate::elastic::Elastic;
use crate::filters::{self, TypeFilters};
use crate::history::{self, Change, History, Mark};
use crate::keymap::{Keymap, Platform};
use crate::measure::{self, Measurement, Span};
use crate::motion::{self, RowMotion, Slot};
use crate::playback::{Playback, Speed};
use crate::render::{Scene, faded};
use crate::row_values::{Edge, MAX_LABEL_ROOM, RowValues, row_values};
use crate::scale;
use crate::scale_bar::{ScaleBar, reading_unit, scale_bars};
use crate::settings::{Settings, TraceWidth};
use crate::signal::{Picture, Signal};
use crate::stim_annotations::{StimAnnotations, Update};
use crate::types::TypeSettings;
use crate::ui::axis::{self, Clock, WallClock};
use crate::ui::calibrate::CALIBRATE_SCREEN;
use crate::ui::dotted::{self, Dots};
use crate::ui::drum::{self, Drum};
use crate::ui::gpu::Gpu;
use crate::ui::header::{
    AnnotationPanel, DescriptionField, HeaderSource, TypeWindows, description_field_id,
    header_panel, retype, targets_of, within_width,
};
use crate::ui::minimap::{self, Minimap};
use crate::ui::palette::{annotation_color, bad_color, type_color};
use crate::ui::readout::display_unit;
use crate::ui::types::channel_menu_items;
use crate::ui::{elide_middle, readout, scrollbar, status, theme};
use crate::view::{Area, ScaleGroup, ViewState};

mod input;
mod traces;

use input::Drag;

/// Narrowest the sidebar can be dragged.
const SIDEBAR_MIN_WIDTH: f32 = 200.0;
/// How close to the window's left edge dragging the sidebar's edge hides it: past its
/// narrowest it stops, and hides only this close (as Finder's does).
const SIDEBAR_HIDE_AT: f32 = SIDEBAR_MIN_WIDTH / 2.0;
/// Widest the sidebar can be dragged, as a fraction of the window.
const SIDEBAR_MAX_FRACTION: f32 = 0.5;
/// Padding around channel names, in points.
const NAME_PADDING: f32 = 6.0;
/// How near an annotation's mark the pointer must be, in points, for the status line to
/// name it; 1-pixel lines are hard to hit exactly.
const POINTER_SLACK: f32 = 2.0;
/// How near an edge of the selected annotation, in points, a drag resizes it.
const EDGE_GRIP: f32 = 4.0;
/// The description new annotations start with: MNE treats descriptions starting with
/// "BAD" as bad segments.
pub const DEFAULT_DESCRIPTION: &str = "BAD";
/// The longest the signal before stays on screen, in seconds, while a new one (filtered,
/// filtered otherwise or as recorded) isn't there yet.
pub const SWITCH_WAIT: f64 = 0.25;
/// How long filters must be left alone, in seconds, before the overview of the filtered
/// signal is built.
pub const OVERVIEW_WAIT: f64 = 0.5;

/// A signal waiting to be drawn in place of the one before.
struct Switching {
    /// When it was set, or the first of several.
    from: f64,
    /// The means the signal before is centered on.
    means: HashMap<ChannelId, f64>,
}

/// What the pointer is over.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hover {
    /// The channel row under the pointer, over the traces or the names.
    pub channel: Option<ChannelId>,
    /// The time under the pointer, over the traces.
    pub time: Option<f64>,
}

/// Where the trace area and the channel names were at the last frame, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub traces: Rect,
    pub names: Rect,
    /// The scrollbars for time (below the axis, unless the minimap is there) and rows
    /// (right of the traces).
    pub time_bar: Option<Rect>,
    pub row_bar: Rect,
    /// The minimap, below the axis, where it is shown.
    pub minimap: Option<Rect>,
    /// The drum, below the channel names, where there is room.
    pub drum: Option<Rect>,
}

/// The status line's texts, on the left and the right.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatusLine {
    /// The selected annotation's color, in a swatch before `left`, which then starts with
    /// its description.
    pub swatch: Option<AnnotationColor>,
    pub left: String,
    /// The overview's build progress, or its error.
    pub right: String,
    /// The window's start and end, a click away from Go to Time, and the same with both at
    /// the recording's end: the widest it gets at these decimals, whose width it keeps.
    pub range: String,
    pub widest_range: String,
    /// The paper scale (see [`status::paper_text`]); empty without one.
    pub paper: String,
    /// The cutoffs of the types on screen (see [`status::filters_text`]); empty while the
    /// traces are as recorded.
    pub filters: String,
    /// The speed the recording plays at; empty while it doesn't.
    pub playback: String,
}

/// What a row's values come from: its baseline, amplitude and label room (as bits) and
/// the channel types' revision, as the unit follows the type.
type RowValuesKey = (u64, u64, u64, u64);

/// The toolbar at the window's top, unified with its title bar (macOS): [`Viewer::show`]
/// draws it after the sidebar, which then reaches up to the window's top edge, its top
/// `height` left free for the window buttons. `draw` gets how far the sidebar is hidden,
/// from 0 (shown) to 1 (hidden), as it slides.
pub struct TopBar<'a> {
    pub height: f32,
    pub draw: &'a mut dyn FnMut(&mut Ui, f32),
}

/// What [`Viewer::show`]'s controls asked of the app.
#[derive(Debug, Default)]
pub struct Shown {
    /// An action the app performs, as it changes a setting: the range's
    /// [`Action::GoToTime`], the format's
    /// [`Action::RecordingInfo`].
    pub action: Option<Action>,
    /// Whether a type's popup asked for the Channel Types window.
    pub channel_types: bool,
    /// The type whose popup asked for its cutoffs in the Filters window.
    pub filter: Option<ChannelKind>,
    /// Whether the status line's paper scale asked for the Calibrate Screen window.
    pub calibrate: bool,
    /// The type settings, if a type's popup changed them (they apply to the viewer at
    /// once; the app keeps them).
    pub types: Option<TypeSettings>,
    /// The minimap's height, if it was resized (it applies to the viewer at once; the app
    /// keeps it).
    pub minimap_height: Option<f32>,
    /// Whether the minimap shows signals, if its menu changed it (as the height).
    pub minimap_signals: Option<bool>,
}

pub struct Viewer {
    document: Document,
    summary: Summary,
    /// Always `Some` until dropped; see [`Drop`].
    service: Option<TileService>,
    view: ViewState,
    /// Names this recording for the renderer.
    serial: u64,
    hover: Hover,
    status: StatusLine,
    /// Width of the trace area in physical pixels at the last frame.
    width_px: u32,
    /// The density of the monitor the window is on, if known.
    density: Option<Density>,
    /// Widest channel name, measured once per font size.
    names_width: Option<(f32, f32)>,
    /// The names column's width as dragged, in points, while the recording is open; `None`
    /// fits the names (up to [`NAMES_MAX_EMS`]).
    names_dragged: Option<f32>,
    /// The width channel names get in the names column, set each frame.
    name_room: f32,
    layout: Option<Layout>,
    /// The rows on their way to new places after channels were shown, hidden or reordered.
    motion: RowMotion,
    /// Whether rows move to their new places instead of jumping there.
    animations: bool,
    /// The window moving on by itself.
    playback: Playback,
    playback_speed: Speed,
    /// The drum below the channel names, which turns as the traces move.
    drum: Drum,
    /// Tiles the last frame wanted that weren't cached.
    missing: usize,
    /// What channels are filtered with, the types' revision [`ViewState::signal`] follows
    /// them at, and since when its overview has been waiting to be asked for.
    filters: Option<TypeFilters>,
    filters_at: Option<u64>,
    overview_from: Option<f64>,
    /// The signal drawn: the view's, or the one before while the view's isn't there yet.
    signal: Signal,
    switching: Option<Switching>,
    /// Whether the last frame drew recorded signals faded where filtered ones were missing.
    faded: bool,
    /// Whether the last frame drew a row on a mean not computed yet for its window.
    means_pending: bool,
    legend: Legend,
    /// The annotation marks of the last frame.
    marks: Marks,
    /// The annotations under the pointer, as the status line shows them.
    pointed: String,
    /// The stim channels' annotations, for recordings that have stim channels.
    stim: Option<StimAnnotations>,
    /// Whether traces are anti-aliased.
    antialias: bool,
    /// How wide traces are drawn, in points.
    trace_width: f32,
    /// Whether times are times of day, where the recording has a start time.
    clock_time: bool,
    /// Whether the view is to have Paper Scale (see
    /// [`set_paper_scale`](Self::set_paper_scale)).
    paper_scale: bool,
    /// Whether scale bars are drawn, and those of the last frame with where they were.
    show_scale_bars: bool,
    /// Whether the status line is shown below the traces.
    show_status_bar: bool,
    scale_bars: Vec<(ScaleBar, Rect)>,
    /// The values beside each row of the last frame with absolute values (neither stim
    /// nor removing the offset), top to bottom.
    row_values: Vec<(ChannelId, RowValues)>,
    /// Each row's values as last worked out, with what they came from (see
    /// [`RowValuesKey`]): they change only with the scale, a baseline or the row's height.
    row_values_cache: HashMap<ChannelId, (RowValuesKey, RowValues)>,
    /// The rows of the last frame whose trace lay wholly beyond an edge, and which.
    edges: Vec<(ChannelId, Edge)>,
    /// The dotted grid lines' pattern, made at the first frame.
    dots: Option<egui::TextureHandle>,
    /// Where each scale group's bar was when the rows last set off.
    bars_from: Vec<(ScaleGroup, Rect)>,
    /// Whether the minimap is shown, its height in points as set, whether it shows signals,
    /// and its state.
    show_minimap: bool,
    minimap_height: f32,
    minimap_signals: bool,
    minimap: Minimap,
    /// The time under the pointer over the minimap, the channel of its row (with signals),
    /// and the annotations there as the status line shows them.
    minimap_pointer: Option<(f64, Option<ChannelId>, String)>,
    /// Whether [`Action::AutoScale`] waits for a complete frame.
    auto_scale: bool,
    /// Whether that is the fit on opening, which applies at once, the traces not drawn
    /// until then (for [`OPENING_WAIT`] at most), so that they appear fitted.
    opening_fit: bool,
    /// Whether the fit waiting fits only the scale groups without a standard sensitivity
    /// (see [`ViewState::without_standard`]), after Default Scale with Paper Scale.
    fit_without_standard: bool,
    /// When the first frame was drawn.
    first_frame: Option<f64>,
    /// What was set per channel type (colors here; the view has the rest).
    types: TypeSettings,
    /// Whether annotation mode is on: dragging creates annotations, clicking selects.
    editing: bool,
    /// The selected annotation, only in annotation mode; never a stim annotation or a
    /// hidden one.
    selected: Option<AnnotationId>,
    /// Where the selection's outline was drawn at the last frame, in points.
    outline: Option<Rect>,
    /// The annotation a drag is creating, moving or resizing.
    drag: Option<Drag>,
    /// The description of annotations created from now on.
    description: String,
    /// The selected annotation's description as the field edits it.
    draft: Option<String>,
    /// Whether the description field had the keyboard at the last frame.
    typing: bool,
    history: History,
    /// Whether Merge Annotations has anything to merge, at the store's revision and the
    /// legend's shown revision it was found at.
    can_merge: Cell<Option<(u64, u64, bool)>>,
    /// Where the annotations were saved last.
    saved_to: Option<std::path::PathBuf>,
    /// Where the channels were saved or loaded from last.
    channels_path: Option<std::path::PathBuf>,
    /// The measurement on screen, and the one a ⇧-drag is making (shown once its ends
    /// are apart).
    measurement: Option<Measurement>,
    measuring: Option<Measurement>,
    /// The measurement's label's width at the last frame, to place it beside the band.
    measure_label_width: f32,
    /// What the status line suggests while ⇧ is held over the traces.
    shift_hint: Option<String>,
    /// While ⇧ is held over the traces, the channel and time a ⇧-drag would start at.
    measure_start: Option<(ChannelId, f64)>,
    /// The channel whose menu a right-click on its name or trace opened, while it is open.
    menu_channel: Option<ChannelId>,
    /// Whether that menu's Change Type To asked for the Channel Types window.
    menu_all_types: bool,
    /// Whether the sidebar's edge is being dragged so close to the window's edge that the
    /// sidebar is hidden: released there, it stays hidden.
    sidebar_hiding: bool,
    /// Rubber banding at the recording's edges in time and at the first and last rows.
    elastic: [Elastic; 2],
    /// The direction the current trackpad scroll keeps to: 0 for time, 1 for the rows; none
    /// until it moves (see [`Viewer::trackpad`]).
    trackpad_axis: Option<usize>,
}

impl Viewer {
    /// A recording on screen with its tile service, showing `default_span` seconds and
    /// `default_rows` rows at first, with stim annotations by `stim`.
    pub fn new(
        document: Document,
        service: TileService,
        default_span: f64,
        default_rows: usize,
        stim: EventOptions,
    ) -> Viewer {
        static SERIAL: AtomicU64 = AtomicU64::new(1);
        let has_stim = document
            .recording
            .channels()
            .iter()
            .any(|c| c.kind == ChannelKind::STIM && c.events);
        Viewer {
            stim: has_stim.then(|| StimAnnotations::new(stim)),
            summary: document.summary(),
            legend: Legend::new(
                &document.annotations,
                annotations::groups_streams(&document.recording, &document.annotations),
            ),
            view: ViewState::with_defaults(&document.recording, default_span, default_rows),
            document,
            service: Some(service),
            serial: SERIAL.fetch_add(1, Ordering::Relaxed),
            hover: Hover::default(),
            status: StatusLine::default(),
            width_px: 0,
            density: None,
            names_width: None,
            names_dragged: None,
            name_room: 0.0,
            layout: None,
            motion: RowMotion::new(),
            animations: true,
            playback: Playback::default(),
            playback_speed: Speed::default(),
            drum: Drum::default(),
            missing: 0,
            filters: None,
            filters_at: None,
            overview_from: None,
            signal: Signal::default(),
            switching: None,
            faded: false,
            means_pending: false,
            marks: Marks::default(),
            pointed: String::new(),
            antialias: true,
            trace_width: TraceWidth::default().points(),
            clock_time: false,
            paper_scale: false,
            show_scale_bars: true,
            show_status_bar: true,
            scale_bars: Vec::new(),
            row_values: Vec::new(),
            row_values_cache: HashMap::new(),
            edges: Vec::new(),
            dots: None,
            bars_from: Vec::new(),
            show_minimap: false,
            minimap_height: minimap::DEFAULT_HEIGHT,
            minimap_signals: true,
            minimap: Minimap::default(),
            minimap_pointer: None,
            // A recording opens fitted.
            auto_scale: true,
            opening_fit: true,
            fit_without_standard: false,
            first_frame: None,
            types: TypeSettings::default(),
            editing: false,
            selected: None,
            outline: None,
            drag: None,
            description: DEFAULT_DESCRIPTION.to_owned(),
            draft: None,
            typing: false,
            saved_to: None,
            channels_path: None,
            measurement: None,
            measuring: None,
            measure_label_width: 0.0,
            shift_hint: None,
            measure_start: None,
            menu_channel: None,
            menu_all_types: false,
            sidebar_hiding: false,
            elastic: [Elastic::new(); 2],
            trackpad_axis: None,
            history: History::default(),
            can_merge: Cell::new(None),
        }
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    /// What the sidebar and the Recording Info window show of the recording.
    pub fn summary(&self) -> &Summary {
        &self.summary
    }

    pub fn view(&self) -> &ViewState {
        &self.view
    }

    /// Moves the window to start at `seconds` from the start of the recording, as far as
    /// the recording goes.
    pub fn go_to(&mut self, seconds: f64) {
        self.view.go_to(seconds);
    }

    pub fn hover(&self) -> Hover {
        self.hover
    }

    /// The annotations' descriptions, colors and whether they are shown.
    pub fn legend(&self) -> &Legend {
        &self.legend
    }

    /// The annotation marks of the last frame, in physical pixels of the trace area.
    pub fn marks(&self) -> &Marks {
        &self.marks
    }

    pub fn status(&self) -> &StatusLine {
        &self.status
    }

    /// Whether annotation mode is on.
    pub fn editing(&self) -> bool {
        self.editing
    }

    /// The selected annotation.
    pub fn selected(&self) -> Option<AnnotationId> {
        self.selected
    }

    /// Where the selected annotation's outline was drawn at the last frame, in points.
    pub fn outline(&self) -> Option<Rect> {
        self.outline
    }

    /// The description new annotations get.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// Whether the annotations differ from the opened or last saved ones.
    pub fn edited(&self) -> bool {
        self.history.edited()
    }

    /// Writes the file's and the viewer's annotations as an events table, or with
    /// `shown_only` those of the descriptions shown, stim annotations included (see
    /// [`kymo_core::annotation_file`]).
    pub fn write_annotations(
        &self,
        out: impl std::io::Write,
        shown_only: bool,
    ) -> std::io::Result<()> {
        let annotations = self
            .document
            .annotations
            .iter()
            .map(|a| &a.data)
            .filter(|a| {
                if shown_only {
                    self.legend.shows(a)
                } else {
                    a.origin != Origin::Stim
                }
            });
        let context = annotation_file::Context::of(&self.document.recording);
        annotation_file::write_table(out, &context, annotations)
    }

    /// Marks the annotations as saved, to `path`: the title loses "(edited)", and the next
    /// save suggests it.
    pub fn mark_saved(&mut self, path: std::path::PathBuf) {
        self.history.mark_saved();
        self.saved_to = Some(path);
    }

    /// Where to suggest saving the annotations: where they were saved last, or
    /// `<recording>-annot.tsv` next to the recording.
    pub fn save_path(&self) -> std::path::PathBuf {
        self.saved_to.clone().unwrap_or_else(|| {
            let path = &self.document.path;
            let stem = path
                .file_stem()
                .map_or("annotations".into(), |s| s.to_string_lossy());
            path.with_file_name(format!("{stem}-annot.tsv"))
        })
    }

    /// Writes every channel's type (as shown) and bad mark as a BIDS `channels.tsv` (see
    /// [`kymo_core::channel_file`]).
    pub fn write_channels(&self, out: impl std::io::Write) -> std::io::Result<()> {
        let recording = &self.document.recording;
        let kinds: Vec<ChannelKind> = (0..recording.channels().len())
            .map(|i| self.view.kind_of(ChannelId(i as u32)).clone())
            .collect();
        let entries = channel_file::entries(recording, &kinds, |c| self.view.is_bad(c));
        channel_file::write(out, entries)
    }

    /// Where to suggest saving the channels: where they were saved or loaded from last, or
    /// next to the recording, named as BIDS names it (`sub-01_task-rest_eeg.edf` gives
    /// `sub-01_task-rest_channels.tsv`, any other `<recording>_channels.tsv`).
    pub fn channels_path(&self) -> std::path::PathBuf {
        if let Some(path) = &self.channels_path {
            return path.clone();
        }
        let path = &self.document.path;
        let stem = path
            .file_stem()
            .map_or("recording".into(), |s| s.to_string_lossy());
        let base = match stem.rsplit_once('_') {
            Some((entities, suffix))
                if stem.starts_with("sub-")
                    && BIDS_SUFFIXES.contains(&suffix.to_ascii_lowercase().as_str()) =>
            {
                entities
            }
            _ => &stem,
        };
        path.with_file_name(format!("{base}_channels.tsv"))
    }

    /// Remembers `path` as where the channels were saved or loaded from.
    pub fn set_channels_path(&mut self, path: std::path::PathBuf) {
        self.channels_path = Some(path);
    }

    /// Takes the types and bad marks of a loaded `channels.tsv` (see
    /// [`ViewState::apply_kinds`]); how many changes to stim were left out.
    pub fn load_channels(&mut self, loaded: &channel_file::Loaded) -> usize {
        let (_, refused) = self.view.apply_kinds(&loaded.kinds);
        for &(channel, bad) in &loaded.bad {
            self.view.set_bad(channel, bad);
        }
        refused
    }

    /// Marks `channels` bad (or good) as one step that can be undone; those marked so
    /// already are left out.
    pub fn mark_bad(&mut self, channels: &[ChannelId], bad: bool) {
        let marks: Vec<Mark> = channels
            .iter()
            .filter(|&&c| self.view.is_bad(c) != bad)
            .map(|&channel| Mark { channel, bad })
            .collect();
        for mark in &marks {
            self.view.set_bad(mark.channel, bad);
        }
        self.history.push_marks(marks);
    }

    /// Adds `annotations` (read from a file) as one step, as they are: no merging.
    pub fn add_annotations(&mut self, annotations: Vec<AnnotationData>) {
        let store = &mut self.document.annotations;
        let changes = annotations
            .into_iter()
            .map(|a| (store.new_id(), Some(a)))
            .collect();
        // Read files hold valid annotations only.
        let _ = self.history.edit(store, changes);
        self.legend.sync(&self.document.annotations);
    }

    /// The annotation edits and bad marks that can be undone and redone.
    pub fn history(&self) -> &History {
        &self.history
    }

    /// Whether [`Action::MergeAnnotations`] has anything to merge; found again only after
    /// the annotations changed or a description was shown or hidden.
    pub fn can_merge(&self) -> bool {
        let key = (
            self.document.annotations.revision(),
            self.legend.shown_revision(),
        );
        if let Some((store, legend, can)) = self.can_merge.get()
            && (store, legend) == key
        {
            return can;
        }
        let can = !self.merged_shown().is_empty();
        self.can_merge.set(Some((key.0, key.1, can)));
        can
    }

    /// What merging the shown annotations would do (see [`annotations::merge_shown`]).
    fn merged_shown(&self) -> Vec<annotations::Merged> {
        annotations::merge_shown(&self.document.annotations, self.legend.by_stream(), |a| {
            self.legend.shows(a)
        })
    }

    /// Merges the shown annotations of a kind that overlap or touch, as one step. A
    /// selected annotation merged into another leaves that one selected.
    fn merge_shown(&mut self) {
        let merged = self.merged_shown();
        if merged.is_empty() {
            return;
        }
        if let Some(selected) = self.selected
            && let Some(m) = merged.iter().find(|m| m.removed.contains(&selected))
        {
            self.selected = Some(m.kept);
        }
        let changes = merged
            .into_iter()
            .flat_map(|m| {
                let removed = m.removed.into_iter().map(|id| (id, None));
                std::iter::once((m.kept, Some(m.data))).chain(removed)
            })
            .collect();
        // Merged annotations are valid: they span annotations that are.
        let _ = self.history.edit(&mut self.document.annotations, changes);
        self.legend.sync(&self.document.annotations);
    }

    /// Whether the last frame had every tile it wanted of the signal set, none drawn from a
    /// coarser one.
    pub fn complete(&self) -> bool {
        self.layout.is_some() && self.missing == 0 && self.switching.is_none()
    }

    /// Whether the last frame was final: every tile it wanted, each row centered on its
    /// baseline (see [`Viewer::baseline`]), and the window and the amplitudes where the
    /// last changes sent them.
    pub fn settled(&self) -> bool {
        self.complete() && !self.means_pending && !self.view.changing()
    }

    /// The layout of the last frame, once there was one with room for traces.
    pub fn layout(&self) -> Option<Layout> {
        self.layout
    }

    /// The tile service's cache, for its budget and size.
    pub fn cache(&self) -> &kymo_core::tile::TileCache {
        self.service().cache()
    }

    /// Whether the recording has stim channels, whose codes the rule annotates.
    pub fn has_stim(&self) -> bool {
        self.stim.is_some()
    }

    /// Annotates the stim codes by `options` from the next frame on.
    pub fn set_stim_options(&mut self, options: EventOptions) {
        if let Some(stim) = &mut self.stim {
            stim.set_options(options);
        }
    }

    /// Whether traces are anti-aliased from the next frame on (they are by default; whole
    /// pixels are for tests that check exact pixels).
    pub fn set_antialias(&mut self, on: bool) {
        self.antialias = on;
    }

    /// Tells the density of the monitor the window is on, for Paper Scale; ignored unless
    /// positive and finite.
    pub fn set_density(&mut self, density: Density) {
        if density.pixels_per_mm.is_finite() && density.pixels_per_mm > 0.0 {
            self.density = Some(density);
        }
    }

    /// Whether the recording has a start time, for Show Clock Time.
    pub fn has_start_time(&self) -> bool {
        self.document.recording.start_time().is_some()
    }

    /// The clock of times of day, while they are shown.
    pub fn wall_clock(&self) -> Option<WallClock> {
        let start = self
            .document
            .recording
            .start_time()
            .filter(|_| self.clock_time)?;
        Some(WallClock::new(start, self.view.duration()))
    }

    /// How points in time are written: times of day, or from the start on the clock of
    /// the recording's length (lengths have their own, see [`Clock::for_end`]).
    pub fn clock(&self) -> Clock {
        self.wall_clock()
            .map_or_else(|| Clock::for_end(self.view.duration()), Clock::Wall)
    }

    /// The minimap's state.
    pub fn minimap(&self) -> &Minimap {
        &self.minimap
    }

    /// Where `channel`'s row was drawn in the last frame, on its way to a new place or not.
    pub fn row_slot(&self, channel: ChannelId) -> Slot {
        self.motion.slot(channel)
    }

    /// The scale bars of the last frame, each with the rectangle of its bar (not its
    /// label), in points.
    pub fn scale_bars(&self) -> &[(ScaleBar, Rect)] {
        &self.scale_bars
    }

    /// The values beside each row of the last frame with absolute values (see
    /// [`crate::row_values`]): neither stim rows nor rows that remove the offset, top to bottom.
    pub fn row_values(&self) -> &[(ChannelId, RowValues)] {
        &self.row_values
    }

    /// The rows of the last frame whose trace lay wholly above or below them over the
    /// window, top to bottom.
    pub fn edges(&self) -> &[(ChannelId, Edge)] {
        &self.edges
    }

    /// Follows `settings` from the next frame on. The default window and the paper speed
    /// are for [`Action::DefaultWindow`] and turning on Paper Scale; the window stays.
    pub fn apply_settings(&mut self, settings: &Settings) {
        self.view.set_default_span(settings.default_window_s);
        self.view.set_paper_speed(settings.paper_speed);
        self.trace_width = settings.trace_width.points();
        self.animations = settings.animations;
        self.show_scale_bars = settings.scale_bars;
        self.show_status_bar = settings.status_bar;
        self.clock_time = settings.clock_time;
        self.paper_scale = settings.paper_scale;
        self.playback_speed = settings.playback_speed;
        self.show_minimap = settings.minimap;
        self.minimap_height = settings.minimap_height;
        self.minimap_signals = settings.minimap_signals;
        self.set_type_settings(settings.types.clone());
    }

    /// Draws channel types in the colors picked for them, the others in their defaults.
    /// Which types remove the offset and which are scaled each channel on its own, from now
    /// on.
    pub fn set_type_settings(&mut self, types: TypeSettings) {
        self.view.set_type_settings(types.clone());
        self.types = types;
    }

    /// Filters channels by their types' cutoffs in `filters` from the next frame on, or shows
    /// them as recorded without. What was drawn stays until the
    /// new signal can be drawn whole, but for [`SWITCH_WAIT`] at most.
    pub fn set_filters(&mut self, filters: Option<TypeFilters>) {
        if self.filters != filters {
            self.filters = filters;
            self.filters_at = None;
        }
    }

    /// Whether `filters` would filter any channel.
    pub fn filtered_by(&self, filters: &TypeFilters) -> bool {
        let rec = &self.document.recording;
        let mut channels = self.view.order().iter();
        channels.any(|&c| {
            let band = filters.band(self.view.kind_of(c));
            filters::applied(rec, c, band).is_some()
        })
    }

    /// The types whose offset a high-pass filter removes in all their channels, whatever
    /// their Remove Offset says.
    pub fn high_passed_types(&self) -> Vec<ChannelKind> {
        let signal = self.view.signal();
        if !signal.is_filtered() {
            return Vec::new();
        }
        let mut kinds = self.view.kinds();
        for &c in self.view.order() {
            if !signal.high_passed(c) {
                let kind = self.view.kind_of(c);
                kinds.retain(|k| k != kind);
            }
        }
        kinds
    }

    /// The signal the last frame drew.
    pub fn signal(&self) -> &Signal {
        &self.signal
    }

    /// Whether the last frame drew recorded signals faded where filtered ones were missing.
    pub fn faded(&self) -> bool {
        self.faded
    }

    /// The files the overviews of the recording and of its filtered signal live in, if they
    /// live in any.
    pub fn sidecar_paths(&self) -> Vec<std::path::PathBuf> {
        let service = self.service();
        let filtered = service.overview().and_then(|o| o.sidecar_path);
        service.sidecar_path().into_iter().chain(filtered).collect()
    }

    /// The bytes the overviews of the recording and of its filtered signal, if it has one,
    /// take when kept in memory.
    pub fn overview_bytes(&self) -> u64 {
        let service = self.service();
        let recording = service.recording();
        let filtered = service
            .overview()
            .and_then(|o| service.filtering(o.version))
            .map_or(0, |f| pyramid::filtered_pyramid_bytes(recording, &f));
        pyramid::pyramid_bytes(recording) + filtered
    }

    /// The build of the overview of the filtered signal on screen; `None` while nothing is
    /// filtered or its build hasn't been asked for.
    pub fn filtering_progress(&self) -> Option<BuildProgress> {
        let signal = self.view.signal();
        let overview = self.service().overview().filter(|_| signal.is_filtered())?;
        (overview.version == signal.version()).then_some(overview.progress)
    }

    fn service(&self) -> &TileService {
        live(&self.service)
    }

    /// The physical value drawn at the middle of `channel`'s row: its mean over the window
    /// where it removes the offset (see [`ViewState::removes_offset`]), otherwise
    /// over the whole recording (over the window until the build has ended); the last one
    /// computed, 0 until there is one. Always 0 for stim channels and those a high-pass
    /// centers.
    pub fn baseline(&self, channel: ChannelId) -> f64 {
        if self.view.kind_of(channel).is_stim() || self.signal.high_passed(channel) {
            return 0.0;
        }
        self.recorded_mean(channel)
    }

    /// The last mean computed of `channel` as recorded, 0 until there is one; while the
    /// signal before is still drawn, the mean that belongs to it.
    fn recorded_mean(&self, channel: ChannelId) -> f64 {
        let held = self.switching.as_ref().and_then(|s| s.means.get(&channel));
        held.copied()
            .or_else(|| self.service().mean(channel).map(|m| m.value))
            .unwrap_or(0.0)
    }

    /// What `channel` shows at `time` in a trace area `width_px` pixels wide.
    fn read(&self, channel: ChannelId, time: f64, width_px: u32) -> Option<readout::Reading> {
        readout::read(
            &self.document.recording,
            self.service().cache(),
            &self.signal,
            &self.view.tile_view(width_px),
            channel,
            time,
        )
    }

    /// Brings the signal to show up to the filters and the channels' types, and asks for its
    /// overview once they have been left alone for [`OVERVIEW_WAIT`].
    fn follow_filters(&mut self, ctx: &egui::Context, now: f64) {
        let service = live(&self.service);
        let revision = self.view.kinds_revision();
        let mut signal = self.view.signal().clone();
        if self.filters_at != Some(revision) {
            self.filters_at = Some(revision);
            let filters = self.filters.as_ref();
            signal = Signal::of(service, filters, |c| self.view.kind_of(c));
            if signal != *self.view.signal() {
                service.build_overview(None);
                self.overview_from = Some(now + OVERVIEW_WAIT);
                if signal == self.signal {
                    self.switching = None;
                } else if self.switching.is_none() {
                    let channels = self.view.visible_channels().iter();
                    let means = channels
                        .filter_map(|&c| Some((c, service.mean(c)?.value)))
                        .collect();
                    self.switching = Some(Switching { from: now, means });
                }
            }
        }
        if let Some(from) = self.overview_from {
            if now >= from {
                service.build_overview(Some(signal.version()));
                self.overview_from = None;
            } else {
                ctx.request_repaint_after_secs((from - now) as f32);
            }
        }
        let ready = signal.is_filtered()
            && service
                .overview()
                .is_some_and(|o| o.version == signal.version() && o.progress.complete);
        self.view.set_signal(signal, ready);
    }

    /// What to draw of `drawn`: the signal set, once all of it is there or it has been
    /// waited for long enough, otherwise the one before.
    fn picture(&mut self, ctx: &egui::Context, drawn: &View, now: f64) -> Picture {
        let of = |signal: &Signal| {
            let cache = live(&self.service).cache();
            Picture::of(&self.document.recording, drawn, signal, cache)
        };
        if let Some(switching) = &self.switching {
            let picture = of(self.view.signal());
            let waited = now - switching.from;
            if waited < SWITCH_WAIT && (picture.missing() > 0 || self.means_pending) {
                ctx.request_repaint_after_secs((SWITCH_WAIT - waited) as f32);
                return of(&self.signal);
            }
            self.signal = self.view.signal().clone();
            self.switching = None;
            return picture;
        }
        of(&self.signal)
    }

    /// What readings of `channel` are measured from: its window mean where its type removes
    /// the offset, as MNE reads DC-removed traces; otherwise 0, so values read as they are (a
    /// temperature, a pressure).
    pub fn reading_baseline(&self, channel: ChannelId) -> f64 {
        if self.view.removes_offset(channel) {
            self.baseline(channel)
        } else {
            0.0
        }
    }

    /// Applies a view action.
    /// [`Action::AutoScale`] applies at the first frame that has all its tiles, as coarser
    /// stand-ins would draw too wide an envelope, once the window has arrived where it goes
    /// (fitting the window it leaves would scale for that); any other scale action cancels
    /// it.
    pub fn apply(&mut self, action: Action) -> bool {
        match action {
            Action::AutoScale => {
                self.auto_scale = true;
                self.opening_fit = false;
                self.fit_without_standard = false;
                return true;
            }
            // With Paper Scale, back to the standards, and fitted where there are none.
            Action::DefaultScale => {
                self.auto_scale = self.view.paper_scale();
                self.opening_fit = false;
                self.fit_without_standard = self.auto_scale;
            }
            Action::TogglePlayback => {
                if self.playback.playing() {
                    self.playback.pause();
                } else {
                    if self.view.at_end() {
                        self.view.pan(-self.view.duration());
                    }
                    self.playback.play();
                }
                return true;
            }
            Action::ToggleEditing => {
                self.finish_drag();
                self.editing = !self.editing;
                self.selected = None;
                return true;
            }
            Action::Undo => {
                let view = &mut self.view;
                let changed = self.history.undo(&mut self.document.annotations, |c, bad| {
                    view.set_bad(c, bad)
                });
                self.after_history(changed);
                return true;
            }
            Action::Redo => {
                let view = &mut self.view;
                let changed = self.history.redo(&mut self.document.annotations, |c, bad| {
                    view.set_bad(c, bad)
                });
                self.after_history(changed);
                return true;
            }
            Action::MergeAnnotations => {
                self.merge_shown();
                return true;
            }
            Action::DeleteAnnotation => {
                if let Some(id) = self.selected.take() {
                    // Fails only for an annotation that is gone, leaving nothing to do.
                    let _ = self
                        .history
                        .edit(&mut self.document.annotations, vec![(id, None)]);
                    self.legend.sync(&self.document.annotations);
                }
                return true;
            }
            // Esc first takes back a drag, then removes the measurement, then deselects the
            // annotation, then the channels.
            Action::Deselect => {
                if !self.cancel_drag()
                    && !self.clear_measurement()
                    && self.selected.take().is_none()
                {
                    self.view.clear_selection();
                }
                return true;
            }
            Action::ScaleUp
            | Action::ScaleDown
            | Action::ScaleSelectedUp
            | Action::ScaleSelectedDown => self.auto_scale = false,
            _ => {}
        }
        self.view.apply(action)
    }

    /// After an undo or redo that changed `changed` (`None` if there was nothing to do):
    /// the legend follows, and in annotation mode the first of them still there is
    /// selected.
    fn after_history(&mut self, changed: Option<Vec<AnnotationId>>) {
        let Some(changed) = changed else {
            return;
        };
        self.legend.sync(&self.document.annotations);
        self.selected = None;
        if self.editing {
            self.selected = changed.into_iter().find(|&id| self.selectable(id));
        }
    }

    /// Whether the selected annotation `id` can stay selected: there, and shown. Stim
    /// annotations never get selected (see [`annotations::pick`]), and the history never
    /// holds them.
    fn selectable(&self, id: AnnotationId) -> bool {
        self.document
            .annotations
            .get(id)
            .is_some_and(|a| self.legend.shows(&a.data))
    }

    /// Whether the description field had the keyboard at the last frame: an Esc now left
    /// it, and is not for the traces.
    pub fn was_typing(&self) -> bool {
        self.typing
    }

    /// Whether the recording plays (see [`crate::playback`]).
    pub fn playing(&self) -> bool {
        self.playback.playing()
    }

    /// How far the drum has turned (see [`crate::ui::drum`]), in radians within one turn.
    pub fn drum_turned(&self) -> f32 {
        self.drum.turned()
    }

    /// Whether there is more to play than the window shows.
    pub fn playable(&self) -> bool {
        self.view.span() < self.view.duration()
    }

    /// Whether a drag is creating, moving or resizing an annotation.
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// The measurement on screen, while a ⇧-drag makes it too.
    pub fn measurement(&self) -> Option<Measurement> {
        self.measurement
    }

    /// Whether a measurement is on screen or being made, for Esc to remove.
    pub fn measured(&self) -> bool {
        self.measurement.is_some() || self.measuring.is_some()
    }

    /// Removes the measurement, ending a ⇧-drag making one; returns whether there was one.
    fn clear_measurement(&mut self) -> bool {
        let measured = self.measured();
        self.measurement = None;
        self.measuring = None;
        measured
    }

    /// Ends a drag, recording it (see [`record`](Self::record)).
    fn finish_drag(&mut self) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        self.record(drag.id, drag.before);
    }

    /// Records the edit of annotation `id`, already in the store, from `before`: merges it
    /// with those of its kind it overlaps or touches (see [`annotations::merge`]), records
    /// all as one step, and selects it. An edit that changed nothing records nothing and
    /// merges nothing.
    fn record(&mut self, edited: AnnotationId, before: Option<AnnotationData>) {
        let store = &mut self.document.annotations;
        let after = store.get(edited).map(|a| a.data.clone());
        if after.is_none() || after == before {
            return;
        }
        let mut step = vec![Change {
            id: edited,
            before,
            after,
        }];
        let merged = annotations::merge(store, edited, self.legend.by_stream());
        step.extend(merged.iter().map(|(id, data)| Change {
            id: *id,
            before: store.get(*id).map(|a| a.data.clone()),
            after: data.clone(),
        }));
        store.set_all(merged).expect("merged annotations are valid");
        self.history.push(step);
        self.legend.sync(store);
        self.selected = Some(edited);
    }

    /// When the description field gives up the keyboard (Enter, a press in the traces,
    /// which selects only on release), the selected annotation gets what was typed, unless
    /// Esc took the keyboard (egui does that before any widget sees the key); while it
    /// doesn't have it, it shows the selected annotation's description.
    fn sync_draft(&mut self, ctx: &egui::Context) {
        let typing = ctx.memory(|m| m.has_focus(description_field_id()));
        let stopped = std::mem::replace(&mut self.typing, typing) && !typing;
        if typing {
            return;
        }
        let escaped = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let typed = self.draft.take();
        if stopped
            && !escaped
            && let (Some(typed), Some(id)) = (typed, self.selected)
        {
            self.relabel(id, typed);
        }
        self.draft = self
            .selected
            .filter(|_| self.editing)
            .and_then(|id| self.document.annotations.get(id))
            .map(|a| a.data.description.clone());
    }

    /// Gives annotation `id` the description `description`, unless it is empty, as one
    /// step; it merges as any edit does, and its description is shown.
    fn relabel(&mut self, id: AnnotationId, description: String) {
        let Some(a) = self.document.annotations.get(id) else {
            return;
        };
        if description.is_empty() || a.data.description == description {
            return;
        }
        let before = a.data.clone();
        let after = AnnotationData {
            description: description.clone(),
            ..before.clone()
        };
        let stream = self.legend.stream_of(&after);
        history::set(&mut self.document.annotations, id, Some(after))
            .expect("a new description keeps it valid");
        self.legend.sync(&self.document.annotations);
        self.legend.set_shown(stream, &description, true);
        self.record(id, Some(before));
    }

    /// Puts the annotation of a drag back as it was before; returns whether there was one.
    fn cancel_drag(&mut self) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        let store = &mut self.document.annotations;
        history::set(store, drag.id, drag.before).expect("its state before the drag is valid");
        self.legend.sync(store);
        true
    }

    /// What a press `x` points from the trace area's left edge grabs of the selected
    /// annotation, on an area `width` points wide with `ppp` pixels per point.
    fn grip_at(&self, x: f64, width: f64, ppp: f32) -> Option<(AnnotationData, annotations::Grip)> {
        let a = &self.document.annotations.get(self.selected?)?.data;
        let left = self.view.x_at(a.onset, width);
        let right = self.view.x_at(a.end(), width);
        let grip = annotations::grip(left, right, x, f64::from(EDGE_GRIP), f64::from(1.0 / ppp))?;
        Some((a.clone(), grip))
    }

    /// Shows the recording in `ui`, with the sidebar if `sidebar`, its annotations in the
    /// colors picked in `annotation_colors` (which the legend changes). The sidebar spans
    /// the window's height; the traces and the status line under them are in the main
    /// area's color ([`theme::content_fill`]). Returns what its controls asked of the app
    /// (see [`Shown`]).
    #[must_use]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        gpu: &Gpu,
        keymap: &Keymap,
        sidebar: bool,
        annotation_colors: &mut AnnotationColors,
        mut top_bar: Option<TopBar>,
    ) -> Shown {
        self.sync_stim(ui.ctx());
        self.legend.apply_colors(annotation_colors);
        if let Some(id) = self.selected
            && !self.selectable(id)
        {
            self.selected = None;
        }
        let mut relabel = None;
        let mut info = false;
        let mut windows = TypeWindows::default();
        let mut marks = None;
        let types_before = self.types.clone();
        // Dragging the sidebar's edge past its narrowest, close to the window's edge, hides
        // it; back out again while dragging, it shows again; released, it stays hidden.
        // The drag goes on while the panel (its edge) is hidden, as egui keeps a drag whose
        // widget is gone.
        let resize = ui.scope_id().with("header").with("__resize");
        let dragging = sidebar && ui.ctx().dragged_id() == Some(resize);
        let window_left = ui.max_rect().left();
        let was_hiding = self.sidebar_hiding;
        self.sidebar_hiding = dragging
            && ui
                .input(|i| i.pointer.interact_pos())
                .is_some_and(|p| p.x < window_left + SIDEBAR_HIDE_AT);
        // Released while hidden (not aborted with Escape, the button still down).
        let hide = was_hiding && !dragging && !ui.input(|i| i.pointer.primary_down());
        if self.sidebar_hiding {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeEast);
        }
        let panel = egui::Panel::left("header")
            .resizable(true)
            .default_size(300.0)
            .min_size(SIDEBAR_MIN_WIDTH)
            .max_size((ui.available_width() * SIDEBAR_MAX_FRACTION).max(SIDEBAR_MIN_WIDTH));
        let open = sidebar && !self.sidebar_hiding && !hide;
        let (_, shown) = show_sliding(ui, panel, "header", open, self.animations, |ui| {
            // Clear of the window buttons, level with the traces below the bar.
            if let Some(bar) = &top_bar {
                ui.add_space(bar.height);
            }
            let header = within_width(ui, |ui| {
                header_panel(
                    ui,
                    HeaderSource {
                        recording: self.serial,
                        document: &self.document,
                        summary: &self.summary,
                        platform: keymap.platform(),
                    },
                    &mut self.view,
                    &mut self.types,
                    AnnotationPanel {
                        legend: &mut self.legend,
                        colors: annotation_colors,
                        field: self.editing.then(|| match &mut self.draft {
                            Some(draft) => DescriptionField::Selected {
                                current: self
                                    .selected
                                    .and_then(|id| self.document.annotations.get(id))
                                    .map_or("", |a| &a.data.description),
                                draft,
                            },
                            None => DescriptionField::New(&mut self.description),
                        }),
                    },
                )
            });
            relabel = header.relabel;
            info = header.info;
            windows = header.windows;
            marks = header.marks;
        });
        if let Some((channels, bad)) = marks {
            self.mark_bad(&channels, bad);
        }
        if let Some(description) = relabel
            && let Some(id) = self.selected
        {
            self.relabel(id, description);
        }
        // Beside the sidebar, the main area, in its own color, as the content areas of the
        // systems' own apps are.
        let content = theme::content_fill(ui.visuals());
        if let Some(bar) = &mut top_bar {
            (bar.draw)(ui, 1.0 - shown);
        }
        let (asked, calibrate) = self.status_line_panel(ui, keymap, content);
        let minimap = egui::CentralPanel::default()
            .frame(egui::Frame::central_panel(ui.style()).fill(content))
            .show(ui, |ui| self.trace_region(ui, gpu, keymap))
            .inner;
        windows.all_types |= std::mem::take(&mut self.menu_all_types);
        self.sync_draft(ui.ctx());

        // The status line was laid out before the traces moved; show the new texts in the
        // next frame, and only ask for one if they changed.
        let status = self.status_line();
        if status != self.status {
            self.status = status;
            ui.ctx().request_repaint();
        }
        let action = if hide {
            Some(Action::ToggleSidebar)
        } else if asked.is_some() {
            asked
        } else if info {
            Some(Action::RecordingInfo)
        } else if minimap.hide {
            Some(Action::ToggleMinimap)
        } else {
            None
        };
        let types = (self.types != types_before).then(|| {
            self.view.set_type_settings(self.types.clone());
            self.types.clone()
        });
        Shown {
            action,
            channel_types: windows.all_types,
            filter: windows.filter,
            calibrate,
            types,
            minimap_height: minimap.height,
            minimap_signals: minimap.signals,
        }
    }

    /// The status line at the bottom of what is left of `ui`, in `fill`, unless it is
    /// hidden; the action of a click on its range (Go to Time), its cutoffs (Filters) or its
    /// playback speed (Play / Pause), and whether its paper scale was clicked, for Calibrate Screen.
    ///
    /// The range is always whole. The paper scale gets at most half of the rest and the
    /// cutoffs half of what it leaves, so they don't change as the texts on the left do;
    /// those get what then remains. What is
    /// too long is shortened, and hovering it shows it in full.
    fn status_line_panel(
        &self,
        ui: &mut Ui,
        keymap: &Keymap,
        fill: Color32,
    ) -> (Option<Action>, bool) {
        let mut asked = None;
        let mut calibrate = false;
        if !self.show_status_bar {
            return (asked, calibrate);
        }
        let panel =
            egui::Panel::bottom("status").frame(egui::Frame::side_top_panel(ui.style()).fill(fill));
        panel.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if self.range_button(ui, keymap).clicked() {
                        asked = Some(Action::GoToTime);
                    }
                    if !self.status.paper.is_empty() {
                        let text = self.status.paper.as_str();
                        let hint = self.paper_hint();
                        calibrate = scale_button(ui, text, &hint).clicked();
                    }
                    if !self.status.filters.is_empty() {
                        let hint = format!(
                            "{}{}",
                            Action::Filters.label(),
                            shortcut_hint(Action::Filters, keymap)
                        );
                        if scale_button(ui, &self.status.filters, &hint).clicked() {
                            asked = Some(Action::Filters);
                        }
                    }
                    if !self.status.playback.is_empty() {
                        let hint =
                            format!("Pause{}", shortcut_hint(Action::TogglePlayback, keymap));
                        if scale_button(ui, &self.status.playback, &hint).clicked() {
                            asked = Some(Action::TogglePlayback);
                        }
                    }
                    if !self.status.right.is_empty() {
                        ui.scope(|ui| {
                            // An error may be long.
                            ui.set_max_width(ui.available_width() / 2.0);
                            ui.add(egui::Label::new(&self.status.right).truncate());
                        });
                    }
                    ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                        if let Some(color) = self.status.swatch {
                            let side = ui.text_style_height(&TextStyle::Body) * 0.7;
                            let (rect, _) =
                                ui.allocate_exact_size(vec2(side, side), Sense::hover());
                            let color = annotation_color(color, ui.visuals());
                            ui.painter().rect_filled(rect, 2.0, color);
                        }
                        ui.add(egui::Label::new(&self.status.left).truncate());
                    });
                });
            });
        });
        (asked, calibrate)
    }

    /// What the paper scale's millimeters rest on, for its tooltip, which opens Calibrate
    /// Screen as the button does.
    fn paper_hint(&self) -> String {
        let source = match self.density.map(|d| d.source) {
            Some(Source::Calibrated) => "This screen is calibrated.",
            Some(Source::Reported) => {
                "This screen is not calibrated: millimeters follow the size the system reports."
            }
            _ => {
                "This screen is not calibrated: millimeters assume 96 pixels per inch, as its \
                 size is not known."
            }
        };
        format!("{source} {CALIBRATE_SCREEN}\u{2026}")
    }

    /// The window's start and end in the status line: a [`crate::ui::text_button`], as a
    /// channel's Bad is, which opens Go to Time. It keeps
    /// the width of the widest range at its decimals, so scrolling doesn't shift its
    /// neighbors (the digits are all one width), and its text keeps to its right edge, so
    /// the end stays put when the times grow a digit (at 10:00).
    fn range_button(&self, ui: &mut Ui, keymap: &Keymap) -> egui::Response {
        let font = TextStyle::Body.resolve(ui.style());
        let color = ui.visuals().text_color();
        let widest = ui
            .painter()
            .layout_no_wrap(self.status.widest_range.clone(), font, color)
            .size()
            .x;
        let width = widest + 2.0 * ui.spacing().button_padding.x;
        let shortcut = shortcut_hint(Action::GoToTime, keymap);
        let span = format_duration(self.view.span());
        let text = self
            .status
            .range
            .as_str()
            .atom_grow(true)
            .atom_align(Align2::RIGHT_CENTER);
        ui.add(crate::ui::text_button(text, None).min_size(vec2(width, 0.0)))
            .on_hover_text(format!("{span} shown. Go to Time…{shortcut}"))
    }

    /// Brings the stim annotations up to the build and the rule, and the legend with them.
    fn sync_stim(&mut self, ctx: &egui::Context) {
        let Some(stim) = &mut self.stim else {
            return;
        };
        let service = live(&self.service);
        let rec = &self.document.recording;
        let view = &self.view;
        // A stim channel given another type has no annotations, until it is stim again.
        let mut too_many = Vec::new();
        let changes = || -> Vec<kymo_core::stim::StimChanges> {
            let changes: Vec<_> = (0..rec.grids().len() as u32)
                .filter_map(|grid| service.pyramid(GridId(grid)))
                .flat_map(|pyramid| pyramid.stim_changes(rec))
                .filter(|changes| view.kind_of(changes.channel).is_stim())
                .collect();
            too_many.extend(changes.iter().filter(|c| c.too_many()).map(|c| c.channel));
            changes
        };
        let progress = (service.progress().done, view.kinds_revision());
        let now = ctx.input(|i| i.time);
        match stim.update(&mut self.document.annotations, rec, progress, now, changes) {
            Update::Changed => {
                self.legend.sync(&self.document.annotations);
                self.summary.warnings = rec.warnings().to_vec();
                self.summary.warnings.extend(too_many.into_iter().map(|c| {
                    let name = &rec.channel(c).name;
                    format!("{name} changes too often to hold event codes and gives no events")
                }));
            }
            Update::Wait(seconds) => ctx.request_repaint_after(Duration::from_secs_f64(seconds)),
            Update::Unchanged => {}
        }
    }

    fn status_line(&self) -> StatusLine {
        let service = self.service();
        let rec = &self.document.recording;
        // Over the minimap, its time, its row's channel without a reading, and its
        // annotations.
        let (time, channel, row, pointed) = match &self.minimap_pointer {
            Some((time, row, under)) => (Some(*time), None, *row, under.clone()),
            None => (
                self.hover.time,
                self.hover.channel,
                None,
                self.pointed.clone(),
            ),
        };
        let left = time
            .map(|time| {
                let rate = rec.sfreq();
                let row = row.map(|id| (rec.channel(id).name.as_str(), None));
                let channel = channel.map(|id| {
                    let info = rec.channel(id);
                    let (unit, factor) = reading_unit(rec, &self.view, id);
                    let reading = self.read(id, time, self.width_px.max(1)).map(|r| {
                        let r = r.relative_to(self.reading_baseline(id)).scaled(factor);
                        status::reading_text(r, &unit)
                    });
                    (info.name.as_str(), reading)
                });
                status::pointer_text(
                    time,
                    status::time_decimals(rate),
                    self.clock(),
                    channel.or(row),
                )
            })
            .unwrap_or_default();
        let selected = self
            .selected
            .and_then(|id| self.document.annotations.get(id));
        let swatch = selected
            .and_then(|a| self.legend.of(&a.data))
            .map(|e| e.color);
        let mode = self.editing.then(|| match selected {
            Some(a) => status::selection_text(
                &a.data.description,
                a.data.onset,
                a.data.duration,
                status::time_decimals(rec.sfreq()),
                self.clock(),
            ),
            None => "Editing annotations".to_owned(),
        });
        let hint = self.shift_hint.clone().unwrap_or_default();
        // The measurement in full while it is made or the pointer is over its band, in
        // place of the reading and the annotations under the pointer.
        let measured = self.measurement.and_then(|m| {
            let span = m.span(rec);
            let over = |t: f64| span.start <= t && t <= span.end;
            (self.measuring.is_some() || self.hover.time.is_some_and(over))
                .then(|| self.measurement_details(m, &span))
        });
        let (left, pointed) = match measured {
            Some(details) => (details, String::new()),
            None => (left, pointed),
        };
        let left = [mode.unwrap_or_default(), hint, left, pointed]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        // The overview's build while it runs, or why it stopped; nothing once it is done.
        // The filtered signal's overview is built after it.
        let filtering = || status::filtering_text(&self.filtering_progress()?);
        let right = status::build_text(&service.progress())
            .or_else(filtering)
            .unwrap_or_default();
        let time = self.view.time();
        // From the span the view is heading to, so the range's width (and with it the
        // paper scale's place) doesn't change partway through a zoom.
        let decimals = status::range_decimals(self.view.target_span());
        let clock = self.clock();
        let end = self.view.duration();
        StatusLine {
            swatch,
            left,
            right,
            range: status::range_text(time.start, time.end, decimals, clock),
            widest_range: status::range_text(end, end, decimals, clock),
            paper: self.paper_text(),
            filters: self.filters_text(),
            playback: if self.playing() {
                format!("Playing {}", self.playback_speed.label())
            } else {
                String::new()
            },
        }
    }

    /// The cutoffs of the types on screen, but stim, in the order of their first rows, as
    /// the traces show them; empty while none is filtered.
    fn filters_text(&self) -> String {
        if !self.signal.is_filtered() {
            return String::new();
        }
        let mut types: Vec<(String, Band)> = Vec::new();
        for &c in self.view.visible_channels() {
            let kind = self.view.kind_of(c);
            let band = self.signal.band(c).unwrap_or(filters::OFF);
            let seen = |(name, b): &(String, Band)| name == kind.name() && *b == band;
            if !kind.is_stim() && !types.iter().any(seen) {
                types.push((kind.name().to_owned(), band));
            }
        }
        status::filters_text(&types)
    }

    /// The paper scale of the types on screen (those that share one, but stim), in the
    /// order of their first rows, named when other types are on screen too; empty without
    /// Paper Scale.
    fn paper_text(&self) -> String {
        let Some(speed) = self.view.speed() else {
            return String::new();
        };
        let rec = &self.document.recording;
        let mut kinds: Vec<&ChannelKind> = Vec::new();
        let mut groups: Vec<ScaleGroup> = Vec::new();
        let mut sensitivities = Vec::new();
        for &c in self.view.visible_channels() {
            let kind = self.view.kind_of(c);
            if !kind.is_stim() && !kinds.contains(&kind) {
                kinds.push(kind);
            }
            let group = self.view.scale_group(c);
            if !matches!(group, ScaleGroup::Shared(..)) || groups.contains(&group) {
                continue;
            }
            let Some(si) = self.view.group_sensitivity(&group) else {
                continue;
            };
            let (unit, factor) = display_unit(kind, &rec.channel(c).unit);
            sensitivities.push(status::Sensitivity {
                name: kind.name().to_owned(),
                value: si / self.view.to_si(c) * factor,
                unit,
            });
            groups.push(group);
        }
        let approximate = self.density.is_none_or(|d| d.approximate());
        status::paper_text(&sensitivities, kinds.len() > 1, speed, approximate)
    }

    /// The smallest and largest physical value of `channel` in the band, exact; `None`
    /// while tiles are missing (asked for here) or where no sample has a value.
    fn band_extremes(&self, channel: ChannelId, span: &Span) -> Option<(f64, f64)> {
        let service = self.service();
        let rec = &self.document.recording;
        match readout::extremes(
            rec,
            service.cache(),
            &self.signal,
            channel,
            span.inside.clone(),
        ) {
            readout::Extremes::Ready(extremes) => extremes,
            readout::Extremes::Missing(keys) => {
                // Behind the view's own tiles; again each frame, as a new view's request
                // drops what is still queued.
                service.submit(self.view.generation(), keys);
                None
            }
        }
    }

    /// The measurement in full for the status line and screen readers: its channel, the
    /// ends' times, the interval with its samples, and the readings at both ends as the
    /// status line reads them (see [`Viewer::reading_baseline`], in the scale bar's unit) with their difference.
    fn measurement_details(&self, m: Measurement, span: &Span) -> String {
        let rec = &self.document.recording;
        let (unit, factor) = reading_unit(rec, &self.view, m.channel);
        let baseline = self.reading_baseline(m.channel);
        let read = |t: f64| {
            self.read(m.channel, t, self.width_px.max(1))
                .map(|r| r.relative_to(baseline).scaled(factor))
        };
        measure::details_text(
            &rec.channel(m.channel).name,
            span,
            self.clock(),
            &unit,
            [read(span.start), read(span.end)],
        )
    }

    /// The color of a channel's trace and name: its type's, or grayed out if it is bad.
    fn channel_color(&self, channel: ChannelId, visuals: &egui::Visuals) -> Color32 {
        if self.view.is_bad(channel) {
            bad_color(visuals)
        } else {
            type_color(self.view.kind_of(channel), &self.types, visuals)
        }
    }
}

impl Drop for Viewer {
    /// Stopping the tile service joins its threads, which may wait for a build step; that
    /// happens on a thread of its own so the window never waits.
    fn drop(&mut self) {
        if let Some(service) = self.service.take() {
            // If no thread starts, the closure and the service are dropped right here.
            let _ = std::thread::Builder::new()
                .name("kymo-close".into())
                .spawn(move || drop(service));
        }
    }
}

/// A button in the status line with the paper scale or the cutoffs, `text`, and `hint` as
/// its tooltip: at most half of the room left wide, shortened in the middle, so that both
/// ends stay.
fn scale_button(ui: &mut Ui, text: &str, hint: &str) -> egui::Response {
    let width = ui.available_width() / 2.0;
    let font = TextStyle::Button.resolve(ui.style());
    let room = width - 2.0 * ui.spacing().button_padding.x;
    let Some(short) = elide_middle(ui.ctx(), text, &font, room) else {
        return ui
            .add(crate::ui::text_button(text, None))
            .on_hover_text(hint);
    };
    let response = ui.add(crate::ui::text_button(short, None));
    // Screen readers read all of it.
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), text));
    response.on_hover_text(format!("{text}\n{hint}"))
}

/// `action`'s shortcut for a tooltip, after a space and in parentheses; empty without one.
fn shortcut_hint(action: Action, keymap: &Keymap) -> String {
    Keymap::chord(action)
        .map(|c| format!(" ({})", c.display(keymap.platform())))
        .unwrap_or_default()
}

/// Shows `panel` (made with `id_salt`) if `open`, sliding it in and out as rows move
/// ([`motion::SECONDS`], eased the same way) when `animate`, at once otherwise; what is
/// beside it follows. Also returns how far it is shown, from 0 to 1. Only `open` decides: egui's own toggles (dragging the edge past the
/// narrowest, double-clicking it) are left out, as the sidebar hides only when dragged
/// close to the window's edge.
fn show_sliding<R>(
    ui: &mut Ui,
    panel: egui::Panel,
    id_salt: &str,
    open: bool,
    animate: bool,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> (Option<R>, f32) {
    // egui slides the panel for the style's animation time, from where it was last; moved
    // on here first, in our time, the panel is where egui looks, as no time passes in
    // between (unless egui's time is 0, its animations off: then it is there at once).
    let seconds = if animate { motion::SECONDS as f32 } else { 0.0 };
    let id = ui.scope_id().with(id_salt).with("animation");
    let shown = ui.ctx().animate_bool_with_time(id, open, seconds);
    let mut expanded = open;
    let inner = panel
        .drag_to_open(false)
        .show_collapsible(ui, &mut expanded, add_contents)
        .map(|shown| shown.inner);
    (inner, shown)
}

/// The viewer's tile service, borrowed on its own so other fields can be borrowed mutably
/// beside it. Only `drop` takes it.
fn live(service: &Option<TileService>) -> &TileService {
    service
        .as_ref()
        .expect("the tile service lives as long as the viewer")
}

/// An egui color as the renderer's premultiplied RGBA.
fn rgba(color: Color32) -> [f32; 4] {
    color.to_normalized_gamma_f32()
}

/// An annotation label's text color: its annotation's, darker on light themes, where thin
/// text in the lighter palette colors (pink, green) reads poorly on its plate; dark themes
/// lighten the palette already.
fn annotation_text_color(color: Color32, visuals: &egui::Visuals) -> Color32 {
    if visuals.dark_mode {
        color
    } else {
        color.lerp_to_gamma(Color32::BLACK, 0.4)
    }
}

/// BIDS' suffixes of recordings, which a `channels.tsv`'s name replaces.
const BIDS_SUFFIXES: [&str; 6] = ["eeg", "meg", "ieeg", "nirs", "physio", "motion"];
