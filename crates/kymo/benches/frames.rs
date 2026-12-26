//! Frame times, kymo's work in each frame, step latency and peak memory of the viewer on
//! a recording. It drives the real window through kymo's public API and egui's input, as
//! the keys and the trackpad do:
//!
//! ```text
//! cargo bench -p kymo --bench frames -- FILE [--fresh] [--thin|--thick] [--minimap] [--edit] [--measure] [--play SPEED] [--filter HIGH LOW]
//! ```
//!
//! The window (1280×800, vsync off, drawing continuously) opens FILE at the default view
//! (20 s, 20 channels) and waits until it is complete. Then, in steps, each followed by
//! frames until the view is complete (no tile drawn from a coarser one) or [`STEP_LIMIT`]
//! has passed:
//!
//! - **pan:** 40 × Pan Right, a quarter window each;
//! - **zoom out, zoom in:** Zoom Out (×2) until the whole recording shows, and as many Zoom In;
//! - **page down, page up:** Channel Page Down until the last channel shows, and as many
//!   Channel Page Up.
//!
//! And continuously, one input per frame without waiting, as on a trackpad:
//!
//! - **glide:** [`GLIDE_FRAMES`] scrolls of 1/100 of the window to later times;
//! - **overscroll:** from the start of the recording (Start of Recording, not timed),
//!   [`OVERSCROLL_CYCLES`] times the fingers touching, [`PULL_FRAMES`] scrolls of 1/100 of
//!   the window to earlier times (or, every other time, of the rows to earlier channels),
//!   pulling the traces beyond the edge, then the fingers lifting and [`SPRING_FRAMES`]
//!   frames as the traces spring back;
//! - **pinch out, pinch in:** pinches of 2^(1/16) around the middle of the traces until the
//!   whole recording shows, and as many back.
//!
//! With `--filter HIGH LOW` (cutoffs in Hz, `-` for none), first the filters, set for every
//! channel type but stim and on for everything after:
//!
//! - **filter:** [`FILTER_STEPS`] changes of the high-pass (or the low-pass, without one) by
//!   1% each to the given one, the first turning the filters on, each until the filtered
//!   view is complete. Then, without `--fresh`, the overview of the filtered signal is
//!   waited for (not timed).
//!
//! With `--measure`, then a measurement, before the steps above, which stays on screen for
//! everything after:
//!
//! - **measure:** with the whole recording shown (Fit, not timed), a ⇧-drag of
//!   [`EDIT_FRAMES`] frames from the traces' left edge to near their right; then Default
//!   Window (not timed) returns to the opening view, inside the measurement.
//!
//! With `--play`, then playback at that speed instead of the steps above, with vsync on, as
//! in the app:
//!
//! - **play:** [`PLAY_FRAMES`] frames of it. The report also says how far the window moved from frame
//!   to frame: whole pixels, which should differ by one at most, also where a frame came
//!   late.
//!
//! With `--edit`, then annotation editing, one input per frame (for the target of 60 Hz
//! with 10,000 annotations, `kymo-testgen edf+c-annotations`): annotation mode on,
//!
//! - **create:** a drag of [`EDIT_FRAMES`] points creating an annotation;
//! - **move:** a drag of its middle by half as far;
//! - **resize:** a drag of its end by [`EDIT_FRAMES`] points;
//! - **undo:** [`UNDO_STEPS`] × Undo and Redo, alternating, so each changes the store.
//!
//! Without `--fresh` the sidecar in the user's cache directory (with `--filter`, also the
//! filtered signal's) is used, built first (and then the benchmark started again, so the
//! build doesn't count towards peak memory); with `--fresh` the pyramid builds into an empty
//! directory during the run, as on a first open, and after it, with `--filter`, the filtered
//! signal's.
//! Traces are drawn Medium wide, as by default, or Thin with `--thin`, Thick with `--thick`.
//! With `--minimap`, the minimap is shown below the traces throughout, with signals.

// A measuring tool: panicking on a broken input is the point.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Event, MouseWheelSource, MouseWheelUnit, Pos2, TouchPhase, Ui, Vec2};
use kymo::action::Action;
use kymo::app::{KymoApp, Menus, Options};
use kymo::filters::{self, Side, TypeFilters};
use kymo::keymap::Platform;
use kymo::playback::Speed;
use kymo::settings::{Settings, TraceWidth, UNLIMITED};
use kymo::ui::gpu::Gpu;
use kymo::view::ViewState;
use kymo_core::filter::{Band, Filtering};
use kymo_core::pyramid::Sidecar;
use kymo_core::tile::SignalVersion;
use kymo_core::{GridId, Recording};

/// How long a step may wait for a complete view.
const STEP_LIMIT: Duration = Duration::from_secs(2);
/// How long the first view may take to complete.
const OPEN_LIMIT: Duration = Duration::from_secs(30);
/// How long the overview of the filtered signal may take to open.
const OVERVIEW_LIMIT: Duration = Duration::from_secs(30);
const FILTER_STEPS: usize = 10;
const PAN_STEPS: usize = 40;
const GLIDE_FRAMES: usize = 300;
const OVERSCROLL_CYCLES: usize = 4;
const PULL_FRAMES: usize = 30;
/// Frames after the fingers lift, long enough for the traces to be back (see
/// `kymo::elastic::RATE`).
const SPRING_FRAMES: usize = 40;
/// Pinches per doubling of the window.
const PINCHES_PER_DOUBLING: f32 = 16.0;
/// Frames of each editing drag, moving the pointer a point per frame.
const EDIT_FRAMES: usize = 120;
const UNDO_STEPS: usize = 20;
/// Frames the recording plays for with `--play`: 20 s at 60 Hz.
const PLAY_FRAMES: usize = 1200;

fn main() {
    // `cargo bench` passes `--bench`.
    let args: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| a != "--bench")
        .collect();
    let mut rest = args.clone();
    let filter = rest.iter().position(|a| a == "--filter").map(|at| {
        let cutoffs: Vec<String> = rest.drain(at..rest.len().min(at + 3)).skip(1).collect();
        band_of(&cutoffs).unwrap_or_else(|e| {
            eprintln!("--filter: {e}");
            std::process::exit(2);
        })
    });
    let fresh = args.iter().any(|a| a == "--fresh");
    let edit = args.iter().any(|a| a == "--edit");
    let measure = args.iter().any(|a| a == "--measure");
    let play = rest.iter().position(|a| a == "--play").map(|at| {
        let speed = rest.drain(at..rest.len().min(at + 2)).nth(1);
        speed.and_then(|s| Speed::parse(&s)).unwrap_or_else(|| {
            let speeds = Speed::ALL.map(|s| s.factor().to_string());
            eprintln!("--play takes a speed: {}", speeds.join(", "));
            std::process::exit(2);
        })
    });
    let settings = Settings {
        trace_width: if args.iter().any(|a| a == "--thin") {
            TraceWidth::Thin
        } else if args.iter().any(|a| a == "--thick") {
            TraceWidth::Thick
        } else {
            TraceWidth::Medium
        },
        minimap: args.iter().any(|a| a == "--minimap"),
        // A step goes on once its view is complete, often before an animation would have
        // arrived; each Zoom Out would then start again from where the window is drawn, and
        // the whole recording would take thousands of steps to show.
        animations: false,
        // The sidecars of a long recording can be larger than the limit, which would delete
        // the filtered signal's as the recording opens, and others in the user's cache.
        disk_cache_mb: UNLIMITED,
        playback_speed: play.unwrap_or_default(),
        ..Settings::default()
    };
    let files: Vec<PathBuf> = rest
        .iter()
        .filter(|a| {
            !matches!(
                a.as_str(),
                "--fresh" | "--thin" | "--thick" | "--minimap" | "--edit" | "--measure"
            )
        })
        .map(PathBuf::from)
        .collect();
    let [path] = &files[..] else {
        if args.is_empty() {
            eprintln!(
                "skipping: run `cargo bench -p kymo --bench frames -- FILE [--fresh] [--thin|--thick] [--minimap] [--edit] [--measure] [--play SPEED] [--filter HIGH LOW]`"
            );
            return;
        }
        eprintln!(
            "usage: cargo bench -p kymo --bench frames -- FILE [--fresh] [--thin|--thick] [--minimap] [--edit] [--measure] [--play SPEED] [--filter HIGH LOW]"
        );
        std::process::exit(2);
    };

    let fresh_dir = fresh.then(|| {
        let dir = std::env::temp_dir().join(format!("kymo-bench-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    });
    let sidecar_dir = match &fresh_dir {
        Some(dir) => dir.clone(),
        None => {
            let dir = Sidecar::default_dir().expect("no cache directory");
            if build_sidecars(&dir, path, filter) {
                // Measure in a process that hasn't built anything.
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(&args)
                    .status()
                    .unwrap();
                std::process::exit(status.code().unwrap_or(1));
            }
            dir
        }
    };

    let sequence = Sequence {
        filter,
        fresh,
        measure,
        play: play.is_some(),
        edit,
    };
    let report = run(path, sidecar_dir, settings.clone(), sequence);
    if let Some(dir) = fresh_dir {
        let _ = std::fs::remove_dir_all(dir);
    }
    println!("{}", path.display());
    println!(
        "sidecar: {}",
        if fresh {
            "built during the run"
        } else {
            "complete"
        }
    );
    println!("traces: {}", settings.trace_width.label());
    println!(
        "minimap: {}",
        if settings.minimap {
            "on, with signals"
        } else {
            "off"
        }
    );
    println!("filters: {}", filter.map_or("off".into(), band_text));
    report.print();
    match peak_resident_bytes() {
        Some(bytes) => println!("peak resident memory: {:.0} MB", bytes as f64 / 1e6),
        None => println!("peak resident memory: not measured on this platform"),
    }
    if let Some(bytes) = peak_footprint_bytes() {
        println!(
            "peak physical footprint: {:.0} MB (without file pages the system can drop)",
            bytes as f64 / 1e6
        );
    }
    println!(
        "budgets: tile cache {:.0} MB, GPU {:.0} MB",
        settings.tile_cache_bytes() as f64 / 1e6,
        settings.gpu_memory_bytes() as f64 / 1e6
    );
}

/// The band of `--filter`'s two arguments.
fn band_of(cutoffs: &[String]) -> Result<Band, String> {
    let [high, low] = cutoffs else {
        return Err("needs two cutoffs in Hz (- for none)".into());
    };
    let cutoff = |arg: &str| match arg {
        "-" => Ok(None),
        hz => hz.parse().map(Some).map_err(|_| format!("no cutoff: {hz}")),
    };
    let band = filters::band(cutoff(high)?, cutoff(low)?).map_err(|r| r.text().to_owned())?;
    if band == filters::OFF {
        return Err("needs at least one cutoff".into());
    }
    Ok(band)
}

fn band_text(band: Band) -> String {
    let [high, low] = Side::BOTH.map(|side| side.of(band).map_or("–".into(), filters::cutoff_text));
    format!("high-pass {high} Hz, low-pass {low} Hz")
}

/// `band` for every type of `recording`'s channels.
fn filters_for(recording: &Recording, band: Band) -> TypeFilters {
    let mut filters = TypeFilters::default();
    for channel in recording.channels() {
        filters.set(&channel.kind, band);
    }
    filters
}

/// Builds the sidecar of `path` in `dir` unless it is complete, and that of the signal
/// filtered with `filter`; whether it built one.
fn build_sidecars(dir: &Path, path: &Path, filter: Option<Band>) -> bool {
    std::fs::create_dir_all(dir).unwrap();
    let recording = kymo::document::open(path).unwrap().recording;
    let mut built = false;
    let sidecar = Sidecar::open_or_create(dir, &recording).unwrap();
    if !sidecar.is_complete() {
        eprintln!("building the sidecar first (not measured)…");
        assert!(sidecar.build(&recording).unwrap());
        built = true;
    }
    if let Some(band) = filter {
        let types = filters_for(&recording, band);
        let band = |c| Some(types.band(&recording.channel(c).kind)).filter(|b| *b != filters::OFF);
        let filtering = Arc::new(Filtering::new(&recording, band));
        let sidecar = Sidecar::filtered(dir, &recording, filtering, SignalVersion(1)).unwrap();
        if !sidecar.is_complete() {
            eprintln!("building the filtered signal's sidecar first (not measured)…");
            for grid in (0..recording.grids().len() as u32).map(GridId) {
                if let Some(builder) = sidecar.filtered_builder(&recording, grid) {
                    builder.finish().unwrap();
                }
            }
            sidecar.finish().unwrap();
            built = true;
        }
    }
    built
}

/// Opens the window, runs the sequence and returns what it measured.
fn run(path: &Path, sidecar_dir: PathBuf, settings: Settings, sequence: Sequence) -> Report {
    let report = Rc::new(RefCell::new(Report::default()));
    let out = Rc::clone(&report);
    let path = path.to_owned();
    let mut native = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("kymo bench")
            .with_inner_size([1280.0, 800.0])
            .with_resizable(false),
        persist_window: false,
        ..Default::default()
    };
    native.wgpu_options.wgpu_setup = kymo::render::wgpu_setup();
    if !sequence.play {
        native.wgpu_options.surface.present_mode = eframe::wgpu::PresentMode::AutoNoVsync;
    }
    eframe::run_native(
        "kymo-bench",
        native,
        Box::new(move |cc| {
            let gpu = Gpu::new(cc.wgpu_render_state.as_ref());
            let options = Options {
                sidecar_dir: Some(sidecar_dir),
                menus: Menus::Egui(Platform::current()),
                settings,
                annotation_colors: Default::default(),
                calibrations: Default::default(),
                edids: true,
                recent: Default::default(),
                updates: None,
                update_state: Default::default(),
                system_font: true,
            };
            let app = KymoApp::new(&cc.egui_ctx, gpu, options, Some(path));
            Ok(Box::new(Bench::new(app, out, sequence)))
        }),
    )
    .unwrap();
    report.take()
}

/// What the run does besides the view phases.
#[derive(Clone, Copy)]
struct Sequence {
    /// The filters turned on first, for everything after.
    filter: Option<Band>,
    /// Whether the pyramids build during the run.
    fresh: bool,
    /// Whether a measurement comes before the view phases.
    measure: bool,
    /// Whether the recording plays instead of the view phases.
    play: bool,
    /// Whether annotation editing follows them.
    edit: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Opening,
    Filter,
    /// Waiting for the overview of the filtered signal (not timed).
    FilterOverview,
    /// Fit, before measuring (not timed).
    MeasureFit,
    Measure,
    /// Default Window, after measuring (not timed).
    MeasureBack,
    Play,
    Pan,
    ZoomOut,
    ZoomIn,
    PageDown,
    PageUp,
    Glide,
    /// Start of Recording, before overscrolling (not timed).
    OverscrollStart,
    Overscroll,
    PinchOut,
    PinchIn,
    EditMode,
    Create,
    Move,
    Resize,
    Undo,
    Done,
}

impl Phase {
    const MEASURED: [Phase; 17] = [
        Phase::Filter,
        Phase::Measure,
        Phase::Play,
        Phase::Pan,
        Phase::ZoomOut,
        Phase::ZoomIn,
        Phase::PageDown,
        Phase::PageUp,
        Phase::Glide,
        Phase::Overscroll,
        Phase::PinchOut,
        Phase::PinchIn,
        Phase::EditMode,
        Phase::Create,
        Phase::Move,
        Phase::Resize,
        Phase::Undo,
    ];

    fn name(self) -> &'static str {
        match self {
            Phase::Opening => "opening",
            Phase::Filter => "filter",
            Phase::FilterOverview => "overview",
            Phase::MeasureFit => "fit",
            Phase::Measure => "measure",
            Phase::MeasureBack => "back",
            Phase::Play => "play",
            Phase::Pan => "pan",
            Phase::ZoomOut => "zoom out",
            Phase::ZoomIn => "zoom in",
            Phase::PageDown => "page down",
            Phase::PageUp => "page up",
            Phase::Glide => "glide",
            Phase::OverscrollStart => "start",
            Phase::Overscroll => "overscroll",
            Phase::PinchOut => "pinch out",
            Phase::PinchIn => "pinch in",
            Phase::EditMode => "edit mode",
            Phase::Create => "create",
            Phase::Move => "move",
            Phase::Resize => "resize",
            Phase::Undo => "undo",
            Phase::Done => "done",
        }
    }

    /// One input per frame, without waiting for a complete view.
    fn continuous(self) -> bool {
        !matches!(
            self,
            Phase::Opening
                | Phase::Filter
                | Phase::FilterOverview
                | Phase::MeasureFit
                | Phase::MeasureBack
                | Phase::Pan
                | Phase::ZoomOut
                | Phase::ZoomIn
                | Phase::PageDown
                | Phase::PageUp
                | Phase::OverscrollStart
        )
    }

    fn after(self) -> Phase {
        match self {
            Phase::Opening => Phase::Filter,
            Phase::Filter => Phase::FilterOverview,
            Phase::FilterOverview => Phase::MeasureFit,
            Phase::MeasureFit => Phase::Measure,
            Phase::Measure => Phase::MeasureBack,
            Phase::MeasureBack => Phase::Play,
            Phase::Play => Phase::Pan,
            Phase::Pan => Phase::ZoomOut,
            Phase::ZoomOut => Phase::ZoomIn,
            Phase::ZoomIn => Phase::PageDown,
            Phase::PageDown => Phase::PageUp,
            Phase::PageUp => Phase::Glide,
            Phase::Glide => Phase::OverscrollStart,
            Phase::OverscrollStart => Phase::Overscroll,
            Phase::Overscroll => Phase::PinchOut,
            Phase::PinchOut => Phase::PinchIn,
            Phase::PinchIn => Phase::EditMode,
            Phase::EditMode => Phase::Create,
            Phase::Create => Phase::Move,
            Phase::Move => Phase::Resize,
            Phase::Resize => Phase::Undo,
            Phase::Undo | Phase::Done => Phase::Done,
        }
    }
}

/// What a step does.
#[derive(Clone, Copy, Debug)]
enum Input {
    Key(Action),
    /// Filters on, with this band.
    Filter(Band),
    /// Nothing, but to wait.
    Wait,
    /// A trackpad scroll moving the content by this many points, with the fingers on it
    /// or lifting.
    Scroll(Vec2, TouchPhase),
    /// A pinch by this factor (above 1 spreads).
    Pinch(f32),
    /// The pointer at a position, pressing or releasing the primary button there.
    Pointer {
        pos: Pos2,
        press: Option<bool>,
    },
}

/// Step `count` of a drag from `from` that moves the pointer `offset(step)` points to the
/// right at each of [`EDIT_FRAMES`] steps: the press, the moves, the release.
fn drag_step(count: usize, from: Pos2, offset: impl Fn(usize) -> f32) -> Option<Input> {
    let at = |c: usize| from + Vec2::new(offset(c), 0.0);
    match count {
        0 => Some(Input::Pointer {
            pos: from,
            press: Some(true),
        }),
        c if c <= EDIT_FRAMES => Some(Input::Pointer {
            pos: at(c),
            press: None,
        }),
        c if c == EDIT_FRAMES + 1 => Some(Input::Pointer {
            pos: at(EDIT_FRAMES),
            press: Some(false),
        }),
        _ => None,
    }
}

/// Step `count` of the changes to `band`, the last of which is `band` itself.
fn filter_step(count: usize, band: Band) -> Option<Input> {
    let left = FILTER_STEPS.checked_sub(count + 1)?;
    let side = if Side::High.of(band).is_some() {
        Side::High
    } else {
        Side::Low
    };
    let cutoff = side.of(band)? * (1.0 + left as f64 / 100.0);
    Some(Input::Filter(filters::with(band, side, Some(cutoff)).ok()?))
}

/// The sequence, decided one step at a time from the view.
struct Script {
    phase: Phase,
    /// Steps taken in the current phase.
    count: usize,
    /// Steps of the phase before, to undo in this one.
    undo: usize,
    sequence: Sequence,
}

impl Script {
    /// The next step and its phase, or `None` at the end, on traces at `traces`.
    fn next(&mut self, view: &ViewState, traces: egui::Rect) -> Option<(Phase, Input)> {
        let width = traces.width();
        let whole = view.span() >= view.duration();
        // The new annotation spans `EDIT_FRAMES` points from here, then half as many later.
        let start = traces.left_center() + Vec2::new(0.3 * width, 0.0);
        let frames = EDIT_FRAMES as f32;
        let pinch = (1.0 / PINCHES_PER_DOUBLING).exp2();
        // From just inside the left edge (clear of the sidebar's handle) to 98% of the width.
        let inset = 12.0;
        let measure_from = traces.left_center() + Vec2::new(inset, 0.0);
        let measure_step = (0.98 * width - inset) / frames;
        loop {
            let input = match self.phase {
                Phase::Opening => None,
                Phase::Filter => self
                    .sequence
                    .filter
                    .and_then(|band| filter_step(self.count, band)),
                Phase::FilterOverview => {
                    let wait = self.sequence.filter.is_some() && !self.sequence.fresh;
                    (wait && self.count == 0).then_some(Input::Wait)
                }
                Phase::MeasureFit | Phase::Measure | Phase::MeasureBack
                    if !self.sequence.measure =>
                {
                    None
                }
                Phase::MeasureFit => (self.count == 0).then_some(Input::Key(Action::Fit)),
                Phase::Measure => drag_step(self.count, measure_from, |c| c as f32 * measure_step),
                Phase::MeasureBack => {
                    (self.count == 0).then_some(Input::Key(Action::DefaultWindow))
                }
                Phase::Play if !self.sequence.play => None,
                Phase::Play => match self.count {
                    0 | PLAY_FRAMES => Some(Input::Key(Action::TogglePlayback)),
                    1..PLAY_FRAMES => Some(Input::Wait),
                    _ => {
                        // Instead of the view phases.
                        self.count = 0;
                        self.phase = Phase::EditMode;
                        continue;
                    }
                },
                Phase::Pan => (self.count < PAN_STEPS).then_some(Input::Key(Action::PanRight)),
                Phase::ZoomOut => (!whole).then_some(Input::Key(Action::ZoomOut)),
                Phase::ZoomIn => (self.count < self.undo).then_some(Input::Key(Action::ZoomIn)),
                Phase::PageDown => (view.visible_rows().end < view.row_count())
                    .then_some(Input::Key(Action::ChannelPageDown)),
                Phase::PageUp => {
                    (self.count < self.undo).then_some(Input::Key(Action::ChannelPageUp))
                }
                Phase::Glide => (self.count < GLIDE_FRAMES).then_some(Input::Scroll(
                    Vec2::new(-width / 100.0, 0.0),
                    TouchPhase::Move,
                )),
                Phase::OverscrollStart => (self.count == 0).then_some(Input::Key(Action::ToStart)),
                Phase::Overscroll => {
                    let cycle = 1 + PULL_FRAMES + 1 + SPRING_FRAMES;
                    // A trackpad scroll keeps to one direction: time, then the rows.
                    let pull = if (self.count / cycle).is_multiple_of(2) {
                        Vec2::new(width / 100.0, 0.0)
                    } else {
                        Vec2::new(0.0, traces.height() / 100.0)
                    };
                    (self.count < OVERSCROLL_CYCLES * cycle).then(|| {
                        match self.count % cycle {
                            0 => Input::Scroll(Vec2::ZERO, TouchPhase::Start),
                            c if c <= PULL_FRAMES => Input::Scroll(pull, TouchPhase::Move),
                            c if c == PULL_FRAMES + 1 => Input::Scroll(Vec2::ZERO, TouchPhase::End),
                            // Frames without input while the traces spring back.
                            _ => Input::Scroll(Vec2::ZERO, TouchPhase::Move),
                        }
                    })
                }
                Phase::PinchOut => (!whole).then_some(Input::Pinch(1.0 / pinch)),
                Phase::PinchIn => (self.count < self.undo).then_some(Input::Pinch(pinch)),
                Phase::EditMode if !self.sequence.edit => return None,
                Phase::EditMode => (self.count == 0).then_some(Input::Key(Action::ToggleEditing)),
                Phase::Create => drag_step(self.count, start, |c| c as f32),
                Phase::Move => drag_step(self.count, start + Vec2::new(frames / 2.0, 0.0), |c| {
                    c as f32 / 2.0
                }),
                Phase::Resize => drag_step(self.count, start + Vec2::new(1.5 * frames, 0.0), |c| {
                    c as f32
                }),
                Phase::Undo => (self.count < 2 * UNDO_STEPS).then_some(Input::Key(
                    if self.count.is_multiple_of(2) {
                        Action::Undo
                    } else {
                        Action::Redo
                    },
                )),
                Phase::Done => return None,
            };
            if let Some(input) = input {
                self.count += 1;
                return Some((self.phase, input));
            }
            self.undo = self.count;
            self.count = 0;
            self.phase = self.phase.after();
        }
    }
}

/// Frame intervals, kymo's work in them and step latencies, in seconds, per phase.
#[derive(Default)]
struct Report {
    frames: Vec<(Phase, f64)>,
    /// The time each frame spent in kymo's own code, without egui's tessellation, the GPU
    /// and presenting, which the window system and the display pace.
    work: Vec<(Phase, f64)>,
    steps: Vec<(Phase, f64)>,
    /// Steps whose view wasn't complete within [`STEP_LIMIT`], and frames of the continuous
    /// phases drawn partly from coarser tiles.
    incomplete: Vec<Phase>,
    opening: Option<f64>,
    /// Annotations at the start and at the end, with `--edit`.
    annotations: Option<(usize, usize)>,
    /// With `--measure`: whether the measurement was still there after the view phases.
    measurement_kept: Option<bool>,
    /// With `--filter`: when the overview of the filtered signal was complete, and the phase
    /// it was in.
    overview: Option<(f64, Phase)>,
    /// The farthest the traces were drawn beyond the edges in the overscroll phase, in
    /// fractions of the trace area's width and height.
    overscroll: [f64; 2],
    /// Where the window started at each frame while playing, in seconds.
    played: Vec<f64>,
}

impl Report {
    fn print(&self) {
        match self.opening {
            Some(s) => println!("first complete view after {}", ms(s)),
            None => println!("first view not complete after {} s", OPEN_LIMIT.as_secs()),
        }
        println!(
            "{:<10} {:>6} {:>9} {:>9} {:>9}   {:>9} {:>9}   {:>6} {:>9} {:>9} {:>9}   {:>10}",
            "",
            "frames",
            "p50",
            "p99",
            "max",
            "work p99",
            "max",
            "steps",
            "p50",
            "p99",
            "max",
            "incomplete"
        );
        let rows = Phase::MEASURED
            .iter()
            .map(|&p| (p.name(), vec![p]))
            .chain([("all", Phase::MEASURED.to_vec())]);
        for (name, phases) in rows {
            if !self.frames.iter().any(|(p, _)| phases.contains(p)) {
                continue;
            }
            let pick = |v: &[(Phase, f64)]| -> Vec<f64> {
                v.iter()
                    .filter(|(p, _)| phases.contains(p))
                    .map(|&(_, s)| s)
                    .collect()
            };
            let frames = Stats::of(pick(&self.frames));
            let work = Stats::of(pick(&self.work));
            let steps = Stats::of(pick(&self.steps));
            let incomplete = self
                .incomplete
                .iter()
                .filter(|p| phases.contains(p))
                .count();
            println!(
                "{name:<10} {:>6} {:>9} {:>9} {:>9}   {:>9} {:>9}   {:>6} {:>9} {:>9} {:>9}   {incomplete:>10}",
                frames.n,
                ms(frames.p50),
                ms(frames.p99),
                ms(frames.max),
                ms(work.p99),
                ms(work.max),
                steps.n,
                ms(steps.p50),
                ms(steps.p99),
                ms(steps.max),
            );
        }
        println!(
            "overscroll: up to {:.1}% of the width, {:.1}% of the height",
            100.0 * self.overscroll[0],
            100.0 * self.overscroll[1]
        );
        // Without the first frames, which fill the display's queue at once.
        let steps: Vec<f64> = (self.played.windows(2).skip(60))
            .map(|w| w[1] - w[0])
            .collect();
        if !steps.is_empty() {
            let least = steps.iter().copied().fold(f64::INFINITY, f64::min);
            let steps = Stats::of(steps);
            println!(
                "playback: {} per frame (p50), {} to {}",
                ms(steps.p50),
                ms(least),
                ms(steps.max)
            );
        }
        if let Some((s, phase)) = self.overview {
            println!(
                "filtered overview: complete {s:.1} s after the start, in {}",
                phase.name()
            );
        }
        if let Some(kept) = self.measurement_kept {
            println!(
                "measurement: {}",
                if kept {
                    "on screen through the view phases"
                } else {
                    "GONE before the view phases ended"
                }
            );
        }
        if let Some((start, end)) = self.annotations {
            println!("annotations: {start} at the start, {end} after editing");
        }
        println!(
            "frames: from one frame's start to the next; work: kymo's part of a frame (its \
             interface and the frame's tiles), without tessellating, the GPU and presenting. \
             steps: from the change to a complete \
             view, up to {} s; incomplete: steps that weren't complete by then, and frames of \
             the continuous phases (glide, overscroll, pinch) drawn partly from coarser tiles.",
            STEP_LIMIT.as_secs()
        );
    }
}

struct Stats {
    n: usize,
    p50: f64,
    p99: f64,
    max: f64,
}

impl Stats {
    /// Nearest-rank percentiles.
    fn of(mut values: Vec<f64>) -> Stats {
        values.sort_by(f64::total_cmp);
        let rank = |p: f64| {
            let i = (p * values.len() as f64).ceil() as usize;
            values.get(i.saturating_sub(1)).copied().unwrap_or(f64::NAN)
        };
        Stats {
            n: values.len(),
            p50: rank(0.5),
            p99: rank(0.99),
            max: values.last().copied().unwrap_or(f64::NAN),
        }
    }
}

fn ms(seconds: f64) -> String {
    if seconds.is_nan() {
        "–".into()
    } else {
        format!("{:.1} ms", seconds * 1e3)
    }
}

/// The window's app: kymo's, with the sequence and the clock around it.
struct Bench {
    app: KymoApp,
    script: Script,
    report: Rc<RefCell<Report>>,
    started: Instant,
    /// When the last frame started, the phase of the step it drew and kymo's work in it.
    last_frame: Option<(Instant, Option<Phase>, f64)>,
    /// The current step's phase and when it was taken.
    step: Option<(Phase, Instant)>,
    /// The middle of the traces, where the pointer is kept for scrolls and pinches.
    pointer: Option<Pos2>,
    /// A scroll, pinch or button for the next frame's input.
    event: Option<Event>,
    /// Whether ⇧ is held, while measuring.
    shift: bool,
}

impl Bench {
    fn new(app: KymoApp, report: Rc<RefCell<Report>>, sequence: Sequence) -> Bench {
        Bench {
            app,
            script: Script {
                phase: Phase::Opening,
                count: 0,
                undo: 0,
                sequence,
            },
            report,
            started: Instant::now(),
            last_frame: None,
            step: None,
            pointer: None,
            event: None,
            shift: false,
        }
    }

    /// Takes the next step, or closes the window after the last.
    fn advance(&mut self, ctx: &egui::Context) {
        let Some(viewer) = self.app.viewer() else {
            return;
        };
        let Some(layout) = viewer.layout() else {
            return;
        };
        self.pointer = Some(layout.traces.center());
        let before = self.script.phase;
        if before == Phase::Overscroll {
            let mut report = self.report.borrow_mut();
            let now = viewer.view().overscroll();
            report.overscroll = [0, 1].map(|i| report.overscroll[i].max(now[i]));
        }
        let next = self.script.next(viewer.view(), layout.traces);
        // The view phases end at Pinch In; editing's first click would remove it.
        if self.script.sequence.measure
            && before == Phase::PinchIn
            && next.is_none_or(|(phase, _)| phase != Phase::PinchIn)
        {
            self.report.borrow_mut().measurement_kept = Some(viewer.measurement().is_some());
        }
        match next {
            Some((phase, input)) => {
                self.shift = phase == Phase::Measure;
                let modifiers = if self.shift {
                    egui::Modifiers::SHIFT
                } else {
                    egui::Modifiers::NONE
                };
                match input {
                    Input::Key(action) => self.app.perform(ctx, action),
                    Input::Filter(band) => {
                        let filters = filters_for(&viewer.document().recording, band);
                        self.app.set_settings(Settings {
                            filters,
                            ..self.app.settings().clone()
                        });
                        self.app.set_filters_on(true);
                    }
                    Input::Wait => {}
                    Input::Scroll(delta, phase) => {
                        self.event = Some(Event::MouseWheel {
                            unit: MouseWheelUnit::Point,
                            delta,
                            phase,
                            source: MouseWheelSource::Trackpad,
                            modifiers: egui::Modifiers::NONE,
                        });
                    }
                    Input::Pinch(factor) => self.event = Some(Event::Zoom(factor)),
                    Input::Pointer { pos, press } => {
                        self.pointer = Some(pos);
                        self.event = press.map(|pressed| Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers,
                        });
                    }
                }
                self.step = Some((phase, Instant::now()));
            }
            None => {
                if self.script.sequence.edit {
                    // The edits happened: one undo step each, the last redone.
                    assert!(viewer.edited() && viewer.history().can_undo());
                    let mut report = self.report.borrow_mut();
                    let start = report.annotations.map_or(0, |(start, _)| start);
                    report.annotations = Some((start, viewer.document().annotations.len()));
                    drop(report);
                    // Saved, the edits ask nothing on closing; the file goes right away.
                    let saved = std::env::temp_dir()
                        .join(format!("kymo-bench-{}-annot.tsv", std::process::id()));
                    assert!(self.app.save_annotations_to(&saved));
                    let _ = std::fs::remove_file(saved);
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

impl eframe::App for Bench {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let now = Instant::now();
        let ctx = ui.ctx().clone();
        if self.script.phase == Phase::Done {
            // Closing.
            self.app.frame(ui);
            return;
        }
        // The time since the last frame started went to drawing that frame: it counts
        // towards the step it drew (none while opening).
        if let Some((last, Some(phase), work)) = self.last_frame {
            let mut report = self.report.borrow_mut();
            report.frames.push((phase, (now - last).as_secs_f64()));
            report.work.push((phase, work));
        }
        let phase = self.step.map(|(phase, _)| phase);

        let started = Instant::now();
        self.app.frame(ui);
        if let Some(viewer) = self.app.viewer().filter(|v| v.playing()) {
            let start = viewer.view().start();
            self.report.borrow_mut().played.push(start);
        }
        self.last_frame = Some((now, phase, started.elapsed().as_secs_f64()));
        ctx.request_repaint();
        if let Some(error) = self.app.error() {
            panic!("cannot open the recording: {error}");
        }
        let Some(complete) = self.app.viewer().map(|v| v.complete()) else {
            return;
        };
        let end = Instant::now();
        let mut report = self.report.borrow_mut();
        let overview = self.app.viewer().and_then(|v| v.filtering_progress());
        if let Some(error) = overview.as_ref().and_then(|p| p.error.as_ref()) {
            panic!("cannot build the filtered signal's overview: {error}");
        }
        let filtered = overview.is_some_and(|p| p.complete);
        // Between the filter steps, only the last one's overview counts.
        if let Some((phase, _)) = self.step
            && filtered
            && phase != Phase::Filter
            && report.overview.is_none()
        {
            report.overview = Some(((end - self.started).as_secs_f64(), phase));
        }
        match self.step {
            None => {
                let waited = end - self.started;
                if !complete && waited < OPEN_LIMIT {
                    return;
                }
                report.opening = complete.then_some(waited.as_secs_f64());
                let count = self
                    .app
                    .viewer()
                    .map_or(0, |v| v.document().annotations.len());
                report.annotations = Some((count, count));
            }
            Some((Phase::FilterOverview, taken)) => {
                assert!(
                    filtered || end - taken < OVERVIEW_LIMIT,
                    "the filtered signal's overview didn't open"
                );
                if !filtered {
                    return;
                }
            }
            Some((phase, _)) if phase.continuous() => {
                if !complete {
                    report.incomplete.push(phase);
                }
            }
            Some((phase, taken)) => {
                let waited = end - taken;
                if !complete && waited < STEP_LIMIT {
                    return;
                }
                report.steps.push((phase, waited.as_secs_f64()));
                if !complete {
                    report.incomplete.push(phase);
                }
            }
        }
        drop(report);
        self.advance(&ctx);
    }

    /// Keeps the pointer over the traces, whatever the real one does, and adds the step's
    /// scroll or pinch.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        // ⇧ as the step has it, after the window's own events: losing focus, which the
        // window reports around every frame here, clears the modifiers.
        let modifiers = if self.shift {
            egui::Modifiers::SHIFT
        } else {
            egui::Modifiers::NONE
        };
        raw_input.events.push(Event::ModifiersChanged(modifiers));
        if let Some(pointer) = self.pointer {
            raw_input
                .events
                .retain(|e| !matches!(e, Event::PointerMoved(_) | Event::PointerGone));
            raw_input.events.push(Event::PointerMoved(pointer));
        }
        raw_input.events.extend(self.event.take());
    }
}

/// The process's peak resident memory so far.
#[cfg(unix)]
#[allow(unsafe_code)]
fn peak_resident_bytes() -> Option<u64> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: `getrusage` fills the struct it is given and reads nothing else.
    let usage = unsafe {
        if libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) != 0 {
            return None;
        }
        usage.assume_init()
    };
    let max = u64::try_from(usage.ru_maxrss).ok()?;
    // Bytes on macOS, kilobytes elsewhere.
    Some(if cfg!(target_os = "macos") {
        max
    } else {
        max * 1024
    })
}

#[cfg(not(unix))]
fn peak_resident_bytes() -> Option<u64> {
    None
}

/// The process's peak physical footprint so far, as Activity Monitor's Memory column counts
/// it: resident memory without the clean file pages (of the mapped recording and sidecar)
/// that the system can drop at any time.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn peak_footprint_bytes() -> Option<u64> {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: `proc_pid_rusage` fills the struct of the flavor it is given (V4 here) and
    // reads nothing else.
    let info = unsafe {
        let buffer = info.as_mut_ptr().cast::<libc::rusage_info_t>();
        if libc::proc_pid_rusage(std::process::id() as i32, libc::RUSAGE_INFO_V4, buffer) != 0 {
            return None;
        }
        info.assume_init()
    };
    Some(info.ri_lifetime_max_phys_footprint)
}

#[cfg(not(target_os = "macos"))]
fn peak_footprint_bytes() -> Option<u64> {
    None
}
