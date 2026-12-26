//! What the trace area shows and how it moves, without any GUI.
//!
//! Times are seconds from the recording start and positions are points (logical pixels)
//! within the trace area, all in f64. Every change is clamped to the recording.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

use kymo_core::tile::{
    Direction, MAX_FILTERED_LEVEL, SignalVersion, TileKey, View, prefetch, samples_in,
    tiles_for_view,
};
use kymo_core::{ChannelId, ChannelKind, Quantity, Recording, StreamContent, Unit};

use crate::action::{Action, Gesture};
use crate::motion;
use crate::signal::Signal;
use crate::types::{self, TypeSettings};

/// Seconds shown at first and after [`Action::DefaultWindow`], unless set otherwise.
pub const DEFAULT_SPAN: f64 = 20.0;
/// Millimeters per second shown with Paper Scale at first and after
/// [`Action::DefaultWindow`], unless set otherwise; as on clinical EEG paper.
pub const DEFAULT_PAPER_SPEED: f64 = 30.0;
/// The row height in millimeters a starting amplitude is converted at for a sensitivity
/// where there is no standard (see [`types::standard_sensitivity`]).
pub const STANDARD_ROW_MM: f64 = 10.0;
/// Channel rows shown at first, unless set otherwise; as MNE's `n_channels`.
pub const DEFAULT_ROWS: usize = 20;
/// The shortest window, in samples of the fastest grid.
pub const MIN_SPAN_SAMPLES: f64 = 10.0;
/// Time magnification per [`Action::ZoomIn`].
pub const ZOOM_STEP: f64 = 2.0;
/// Trace height factor per [`Action::ScaleUp`]: 2^(1/4), so four steps double it.
pub const SCALE_STEP: f64 = 1.189_207_115_002_721;
/// Factor on the number of rows per [`Action::MoreChannels`].
pub const ROWS_STEP: f64 = 1.25;
/// The sensitivities Paper Scale steps through: these times powers of ten
/// (1, 1.5, 2, 3, 5, 7, 10 µV/mm …), in SI units per millimeter.
pub const SENSITIVITIES: [f64; 6] = [1.0, 1.5, 2.0, 3.0, 5.0, 7.0];

/// The paper speeds Paper Scale zooms through: these times powers of ten (10,
/// 15, 20, 30, 60 mm/s …), in millimeters per second.
const SPEEDS: [f64; 5] = [1.0, 1.5, 2.0, 3.0, 6.0];

/// The filter cutoffs that arrow keys step through: these times powers of ten (0.1, 0.2,
/// 0.3, 0.5, 0.7, 1 Hz …), in Hz.
const CUTOFFS: [f64; 5] = [1.0, 2.0, 3.0, 5.0, 7.0];

/// Which value of a series [`snap_sensitivity`] and [`snap_speed`] take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Snap {
    /// The nearest one (on a log scale).
    Nearest,
    /// The smallest one at least as large: traces as tall or smaller, so they still fit.
    Up,
    /// The next larger one.
    Next,
    /// The next smaller one.
    Previous,
}

/// The value of the series [`SENSITIVITIES`] (times powers of ten) `snap` picks for
/// `value`; `value` itself if it isn't positive and finite.
pub fn snap_sensitivity(value: f64, snap: Snap) -> f64 {
    snap_to(&SENSITIVITIES, value, snap)
}

/// The paper speed of the series Paper Scale zooms through (10, 15, 20, 30, 60 mm/s …)
/// `snap` picks for `value`; `value` itself if it isn't positive and finite.
pub fn snap_speed(value: f64, snap: Snap) -> f64 {
    snap_to(&SPEEDS, value, snap)
}

/// The filter cutoff of the series arrow keys step through (0.1, 0.2, 0.3, 0.5, 0.7, 1 Hz …)
/// `snap` picks for `value`; `value` itself if it isn't positive and finite.
pub fn snap_cutoff(value: f64, snap: Snap) -> f64 {
    snap_to(&CUTOFFS, value, snap)
}

/// The value of the series `mantissas` (in [1, 10), times powers of ten) `snap` picks for
/// `value`; `value` itself if it isn't positive and finite.
fn snap_to(mantissas: &[f64], value: f64, snap: Snap) -> f64 {
    if !(value.is_finite() && value > 0.0) {
        return value;
    }
    const TOLERANCE: f64 = 1e-9;
    let exponent = value.log10().floor() as i32;
    let series = (exponent - 1..=exponent + 1)
        .flat_map(|e| mantissas.iter().map(move |m| times_power_of_ten(*m, e)));
    let found = match snap {
        Snap::Nearest => series.min_by(|a, b| {
            let distance = |x: &f64| (x / value).ln().abs();
            distance(a).total_cmp(&distance(b))
        }),
        Snap::Up => series
            .filter(|&x| x >= value * (1.0 - TOLERANCE))
            .reduce(f64::min),
        Snap::Next => series
            .filter(|&x| x > value * (1.0 + TOLERANCE))
            .reduce(f64::min),
        Snap::Previous => series
            .filter(|&x| x < value * (1.0 - TOLERANCE))
            .reduce(f64::max),
    };
    found.unwrap_or(value)
}

/// `m` × 10^`e`, dividing for negative `e` so that values such as 1.5e-5 come out as the
/// closest number to them (multiplying by 1e-5 would be off in the last digit).
fn times_power_of_ten(m: f64, e: i32) -> f64 {
    if e < 0 {
        m / 10f64.powi(-e)
    } else {
        m * 10f64.powi(e)
    }
}

/// Size of the trace area in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub width: f64,
    pub height: f64,
}

/// What a channel's unit measures, as far as sharing an amplitude goes: a quantity kymo
/// scales (µV and mV alike are volts), or else the label itself ("°C", "bpm", "").
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum UnitKey {
    Quantity(Quantity),
    Label(String),
}

impl UnitKey {
    pub fn of(unit: &Unit) -> UnitKey {
        match unit.quantity() {
            Some(quantity) => UnitKey::Quantity(quantity),
            None => UnitKey::Label(unit.label.trim().to_owned()),
        }
    }
}

/// Channels that share an amplitude per channel spacing: those of one type whose units
/// share a [`UnitKey`], or one channel of a type scaled each channel on its own.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ScaleGroup {
    Shared(ChannelKind, UnitKey),
    Channel(ChannelId),
}

/// The amplitude channels of `kind` in units of `unit` start at, SI units: the type's
/// ([`types::start`]) in its own quantity, or for a type without one; 1 otherwise (an EEG
/// channel in °C, or in a unit kymo doesn't know, isn't drawn as microvolts).
fn group_default(kind: &ChannelKind, unit: &UnitKey) -> f64 {
    let start = types::start(kind);
    match (start.quantity, unit) {
        (None, _) => start.amplitude,
        (Some(own), UnitKey::Quantity(q)) if own == *q => start.amplitude,
        _ => 1.0,
    }
}

/// Per channel, the index of the recording's stream it belongs to; all `None` without
/// streams.
fn stream_of(recording: &Recording) -> Vec<Option<usize>> {
    let mut of = vec![None; recording.channels().len()];
    for (s, stream) in recording.streams().iter().enumerate() {
        if let StreamContent::Channels(channels) = &stream.content {
            for c in channels {
                of[c.0 as usize] = Some(s);
            }
        }
    }
    of
}

/// Every channel in the order: the streams in file order, each by type (see
/// [`types::rank`], the types kymo doesn't know in the order their first channel has in the
/// file), a type's channels in file order.
fn sorted(stream_of: &[Option<usize>], kinds: &[ChannelKind]) -> Vec<ChannelId> {
    let mut first_seen = HashMap::new();
    for (c, kind) in kinds.iter().enumerate() {
        first_seen.entry(kind.clone()).or_insert(c);
    }
    let mut order: Vec<ChannelId> = (0..kinds.len() as u32).map(ChannelId).collect();
    order.sort_unstable_by_key(|c| {
        let c = c.0 as usize;
        (stream_of[c], types::rank(&kinds[c], &first_seen), c)
    });
    order
}

/// Where the window and the traces were drawn when a change set off (see
/// [`ViewState::advance`]), and when it did.
#[derive(Clone, Debug, PartialEq)]
struct Transition {
    start: f64,
    span: f64,
    /// Per channel (by id): its amplitude per channel spacing, in its own unit.
    amplitudes: Vec<f64>,
    /// `None` until the next [`ViewState::advance`].
    began: Option<f64>,
}

/// The span and scales a view had, kept while Paper Scale replaces them.
#[derive(Clone, Debug)]
struct Scales {
    span: f64,
    fitted: HashMap<ScaleGroup, f64>,
    scale: f64,
    alone: BTreeSet<ChannelId>,
}

/// The value a fraction `t` of the way from `from` to `to` on a log scale, where steps are
/// factors; `to` unless both are positive and finite.
fn log_mix(from: f64, to: f64, t: f64) -> f64 {
    if from.is_finite() && to.is_finite() && from > 0.0 && to > 0.0 {
        from * (to / from).powf(t)
    } else {
        to
    }
}

/// Whether the view takes its time to show what `action` changes, when changes animate.
fn animates(action: Action) -> bool {
    matches!(
        action,
        Action::PanLeft
            | Action::PanRight
            | Action::PageLeft
            | Action::PageRight
            | Action::ToStart
            | Action::ToEnd
            | Action::ZoomIn
            | Action::ZoomOut
            | Action::DefaultWindow
            | Action::Fit
            | Action::ScaleUp
            | Action::ScaleDown
            | Action::ScaleSelectedUp
            | Action::ScaleSelectedDown
            | Action::DefaultScale
    )
}

/// The viewer's display state for one recording.
///
/// Its window (start and span) and amplitudes are where the last changes sent them; while
/// a change animates (see [`advance`](Self::advance)), the getters that drawing uses
/// ([`time`](Self::time), [`start`](Self::start), [`span`](Self::span),
/// [`shown`](Self::shown), [`channel_amplitude`](Self::channel_amplitude) and those built
/// on them) give where they are drawn, on their way there.
#[derive(Clone, Debug)]
pub struct ViewState {
    duration: f64,
    min_span: f64,
    /// Every channel, top to bottom; a stream's channels stay together, and within it a
    /// type's.
    order: Vec<ChannelId>,
    /// Per channel (by id): its place in `order`.
    place: Vec<usize>,
    /// Per channel (by id): the recording's stream it belongs to (its index there), if the
    /// recording has streams.
    stream_of: Vec<Option<usize>>,
    /// The rows, top to bottom: the shown channels in `order`.
    rows_order: Vec<ChannelId>,
    /// Per channel (by id): whether it is hidden.
    hidden: Vec<bool>,
    /// Per channel (by id): its type, its unit's factor to SI and what its unit measures.
    kinds: Vec<ChannelKind>,
    /// Per channel (by id): its type as the file gives it.
    file_kinds: Vec<ChannelKind>,
    /// The signal to show, and whether the overview of its filtered channels is there.
    signal: Signal,
    overview: bool,
    /// Counts the changes of channels' types, for [`kinds_revision`](Self::kinds_revision).
    kinds_revision: u64,
    /// The channels selected in the channel list, and the one a range selection starts
    /// from (the last clicked).
    selected: BTreeSet<ChannelId>,
    anchor: Option<ChannelId>,
    to_si: Vec<Option<f64>>,
    units: Vec<UnitKey>,
    start: f64,
    span: f64,
    /// Seconds shown at first and after [`Action::DefaultWindow`].
    default_span: f64,
    /// Millimeters per second [`Action::DefaultWindow`] and turning on Paper Scale show.
    paper_speed: f64,
    /// The first row on screen; fractional while scrolling smoothly.
    top: f64,
    /// Rows on screen as last chosen; fewer while fewer channels are shown.
    rows: usize,
    /// Counts the moves of the rows they may slide in (see [`jumps`](Self::jumps)).
    jumps: u64,
    /// Amplitude per channel spacing (SI units) of the scale groups Auto Scale fitted, before
    /// `scale`; the others have their defaults ([`group_default`]).
    fitted: HashMap<ScaleGroup, f64>,
    /// The factor on every amplitude from scaling up and down.
    scale: f64,
    /// The trace area's width and height in millimeters on screen, once known (see
    /// [`set_area_mm`](Self::set_area_mm)).
    area_mm: Option<[f64; 2]>,
    /// Whether Paper Scale is on (see [`set_paper_scale`](Self::set_paper_scale)): `fitted`
    /// and `scale` give amplitudes per millimeter, and the span follows the trace area's
    /// width.
    paper_scale: bool,
    /// The window's span and the scales from before Paper Scale was turned on, which
    /// turning it off returns to.
    before_paper: Option<Scales>,
    /// The channels scaled on their own by hand (see [`scale_channels`](Self::scale_channels)),
    /// each a scale group of its own whatever its type's setting.
    alone: BTreeSet<ChannelId>,
    /// What scrolling the number of rows left over from rounding to whole rows, as a factor
    /// on the rows shown (see [`Gesture::Rows`]).
    rows_residual: f64,
    types: TypeSettings,
    bad: BTreeSet<ChannelId>,
    direction: Direction,
    generation: u64,
    requested: Option<(View, SignalVersion, bool)>,
    /// The baseline windows last asked for.
    mean_requested: Vec<(ChannelId, Range<u64>)>,
    /// How far the traces and rows are drawn beyond the recording's edges while rubber
    /// banding (see [`crate::elastic`]): fractions of the trace area's width and height,
    /// positive to the right and down (beyond the start and the first row).
    overscroll: [f64; 2],
    /// Where a change in progress set off from; `None` without one.
    transition: Option<Transition>,
    /// The time of the last [`advance`](Self::advance) and the seconds it gave changes.
    now: f64,
    seconds: f64,
}

impl ViewState {
    /// [`DEFAULT_SPAN`] from the start (or the whole recording if shorter), the first
    /// [`DEFAULT_ROWS`] channels, default amplitudes, the channels the file
    /// marks as bad (FIFF) bad.
    pub fn new(recording: &Recording) -> Self {
        Self::with_default_span(recording, DEFAULT_SPAN)
    }

    /// As [`new`](Self::new), showing `seconds` at first and after
    /// [`Action::DefaultWindow`].
    pub fn with_default_span(recording: &Recording, seconds: f64) -> Self {
        Self::with_defaults(recording, seconds, DEFAULT_ROWS)
    }

    /// As [`with_default_span`](Self::with_default_span), with `rows` rows at first (at
    /// least 1; all of them if there are fewer).
    pub fn with_defaults(recording: &Recording, seconds: f64, rows: usize) -> Self {
        let channels = recording.channels();
        let rate = recording.sfreq();
        let stream_of = stream_of(recording);
        let kinds: Vec<ChannelKind> = channels.iter().map(|c| c.kind.clone()).collect();
        let order = sorted(&stream_of, &kinds);
        let mut place = vec![0; channels.len()];
        for (i, c) in order.iter().enumerate() {
            place[c.0 as usize] = i;
        }
        let mut state = ViewState {
            duration: recording.duration().max(0.0),
            min_span: if rate > 0.0 {
                MIN_SPAN_SAMPLES / rate
            } else {
                0.0
            },
            rows_order: order.clone(),
            order,
            place,
            stream_of,
            hidden: vec![false; channels.len()],
            file_kinds: kinds.clone(),
            kinds,
            kinds_revision: 0,
            signal: Signal::default(),
            overview: false,
            selected: BTreeSet::new(),
            anchor: None,
            to_si: channels.iter().map(|c| c.unit.to_si).collect(),
            units: channels.iter().map(|c| UnitKey::of(&c.unit)).collect(),
            start: 0.0,
            span: DEFAULT_SPAN,
            default_span: DEFAULT_SPAN,
            paper_speed: DEFAULT_PAPER_SPEED,
            top: 0.0,
            rows: rows.max(1),
            jumps: 0,
            fitted: HashMap::new(),
            scale: 1.0,
            area_mm: None,
            paper_scale: false,
            before_paper: None,
            alone: BTreeSet::new(),
            rows_residual: 1.0,
            types: TypeSettings::default(),
            bad: recording.bad_channels().iter().copied().collect(),
            direction: Direction::Forward,
            generation: 0,
            requested: None,
            mean_requested: Vec::new(),
            overscroll: [0.0; 2],
            transition: None,
            now: 0.0,
            seconds: 0.0,
        };
        state.set_default_span(seconds);
        state.span = state.default_span;
        state.clamp();
        state
    }

    pub fn duration(&self) -> f64 {
        self.duration
    }

    /// Seconds shown: on the way to the window a change sent them to while it animates.
    pub fn time(&self) -> Range<f64> {
        let start = self.start();
        start..start + self.span()
    }

    /// The start of [`time`](Self::time).
    pub fn start(&self) -> f64 {
        match self.eased() {
            Some((from, t)) => from.start + (self.start - from.start) * t,
            None => self.start,
        }
    }

    /// Whether the window lies at the recording's end, or is on its way there.
    pub fn at_end(&self) -> bool {
        // As `clamp` puts it there: `start + span` may round to less than the duration.
        self.start >= self.duration - self.span
    }

    /// Seconds drawn across the trace area: [`time`](Self::time), moved by the
    /// [`overscroll`](Self::overscroll), so beyond the recording's edges while rubber
    /// banding.
    pub fn shown(&self) -> Range<f64> {
        let span = self.span();
        let start = self.start() - self.overscroll[0] * span;
        start..start + span
    }

    /// The row drawn first: [`top`](Self::top), moved by the
    /// [`overscroll`](Self::overscroll).
    pub fn shown_top(&self) -> f64 {
        self.top - self.overscroll[1] * self.rows() as f64
    }

    /// How far the traces (horizontally) and rows (vertically) are drawn beyond the
    /// recording's edges, in fractions of the trace area, positive to the right and down.
    pub fn overscroll(&self) -> [f64; 2] {
        self.overscroll
    }

    /// Draws the traces and rows `overscroll` beyond the recording's edges (see
    /// [`overscroll`](Self::overscroll)); what is shown otherwise stays.
    pub fn set_overscroll(&mut self, overscroll: [f64; 2]) {
        self.overscroll = overscroll.map(|v| if v.is_finite() { v } else { 0.0 });
    }

    /// The length of [`time`](Self::time). It changes on a log scale while a change
    /// animates, so a zoom looks as fast all the way.
    pub fn span(&self) -> f64 {
        match self.eased() {
            Some((from, t)) => log_mix(from.span, self.span, t),
            None => self.span,
        }
    }

    /// The length of the window the last changes sent the view to: [`span`](Self::span)
    /// once they have animated.
    pub fn target_span(&self) -> f64 {
        self.span
    }

    /// Moves the window and the amplitudes on toward where the last changes sent them, at
    /// time `now` (seconds): view actions ([`apply`](Self::apply)), fitted amplitudes
    /// ([`set_amplitudes`](Self::set_amplitudes)) and [`go_to`](Self::go_to) take `seconds`
    /// from the next call to get there from where they were drawn (eased as rows move, see
    /// [`motion::ease`]; at once for 0). A change while one is on its way sets off from
    /// where it is drawn, toward where both go. Other changes (gestures, dragging) take
    /// effect at once: the window from where it is drawn, the amplitudes changing as much
    /// as where they go. Returns whether a change is still on its way.
    pub fn advance(&mut self, now: f64, seconds: f64) -> bool {
        self.now = now;
        self.seconds = if seconds.is_finite() && seconds > 0.0 {
            seconds
        } else {
            0.0
        };
        let arrived = self.transition.as_mut().is_some_and(|from| {
            let began = *from.began.get_or_insert(now);
            now - began >= self.seconds
        });
        if arrived {
            self.transition = None;
        }
        self.transition.is_some()
    }

    /// Whether a change is on its way (see [`advance`](Self::advance)).
    pub fn changing(&self) -> bool {
        self.transition.is_some()
    }

    /// Whether the window is drawn where the last changes sent it (not on its way there).
    pub fn arrived(&self) -> bool {
        self.start() == self.start && self.span() == self.span
    }

    /// The change on its way and how far it has come, eased; `None` without one.
    fn eased(&self) -> Option<(&Transition, f64)> {
        let from = self.transition.as_ref()?;
        let t = match from.began {
            None => 0.0,
            Some(began) if self.seconds > 0.0 => motion::ease((self.now - began) / self.seconds),
            Some(_) => 1.0,
        };
        Some((from, t))
    }

    /// The amplitudes the last changes sent the channels to (by id), in their own units.
    fn amplitude_targets(&self) -> Vec<f64> {
        (0..self.kinds.len() as u32)
            .map(|c| self.target_amplitude(ChannelId(c)))
            .collect()
    }

    /// Makes `change` show over the next [`advance`](Self::advance)'s seconds, from where
    /// the window and the amplitudes are drawn now.
    fn animated<R>(&mut self, change: impl FnOnce(&mut Self) -> R) -> R {
        let mut from = Transition {
            start: self.start(),
            span: self.span(),
            amplitudes: (0..self.kinds.len() as u32)
                .map(|c| self.channel_amplitude(ChannelId(c)))
                .collect(),
            began: None,
        };
        self.transition = None;
        let result = change(self);
        // A move of more than a window sets off a window away, so the traces don't rush
        // by (nor ask for tiles all the way).
        let reach = from.span.max(self.span);
        from.start = from.start.clamp(self.start - reach, self.start + reach);
        let moves = from.start != self.start
            || from.span != self.span
            || from.amplitudes != self.amplitude_targets();
        if self.seconds > 0.0 && moves {
            self.transition = Some(from);
        }
        result
    }

    /// Makes `change` at once: the window first stops where it is drawn, and the
    /// amplitudes change as much as where they go, then carry on there.
    fn at_once<R>(&mut self, change: impl FnOnce(&mut Self) -> R) -> R {
        if self.transition.is_none() {
            return change(self);
        }
        let (start, span) = (self.start(), self.span());
        let before = self.amplitude_targets();
        let mut transition = self.transition.take();
        self.start = start;
        self.span = span;
        let result = change(self);
        if let Some(from) = &mut transition {
            from.start = self.start;
            from.span = self.span;
            let after = self.amplitude_targets();
            for ((from, before), after) in from.amplitudes.iter_mut().zip(before).zip(after) {
                let factor = after / before;
                if factor.is_finite() && factor > 0.0 {
                    *from *= factor;
                }
            }
        }
        self.transition = transition;
        result
    }

    /// The first row on screen, fractional while scrolling.
    pub fn top(&self) -> f64 {
        self.top
    }

    /// All channel rows, on screen or not: the shown channels.
    pub fn row_count(&self) -> usize {
        self.rows_order.len()
    }

    /// Rows that fit on screen: as many as last chosen, at most all, at least 1.
    pub fn rows(&self) -> usize {
        self.rows.min(self.rows_order.len()).max(1)
    }

    /// Indices of the rows on screen, including partly visible ones.
    pub fn visible_rows(&self) -> Range<usize> {
        let n = self.rows_order.len();
        let first = (self.top.floor() as usize).min(n);
        let last = ((self.top + self.rows() as f64).ceil() as usize).min(n);
        first..last.max(first)
    }

    /// The row a channel is shown in, `None` if it is hidden.
    pub fn row_of(&self, channel: ChannelId) -> Option<usize> {
        if !self.is_shown(channel) {
            return None;
        }
        // Rows are in the channels' order.
        let place = self.place[channel.0 as usize];
        self.rows_order
            .binary_search_by_key(&place, |c| self.place[c.0 as usize])
            .ok()
    }

    /// Every channel, shown or not, top to bottom.
    pub fn order(&self) -> &[ChannelId] {
        &self.order
    }

    /// The channels of all rows, on screen or not, top to bottom: the shown channels.
    pub fn row_channels(&self) -> &[ChannelId] {
        &self.rows_order
    }

    /// The channels on screen, top to bottom.
    pub fn visible_channels(&self) -> &[ChannelId] {
        &self.rows_order[self.visible_rows()]
    }

    /// Amplitude per channel spacing for a channel type's channels in its own quantity, in
    /// SI units (V for EEG), unless the type is scaled each channel on its own; for a type
    /// without a quantity of its own, of its channels without a unit.
    pub fn amplitude(&self, kind: &ChannelKind) -> f64 {
        let unit = match types::start(kind).quantity {
            Some(quantity) => UnitKey::Quantity(quantity),
            None => UnitKey::Label(String::new()),
        };
        self.group_amplitude(&ScaleGroup::Shared(kind.clone(), unit))
    }

    /// Amplitude per channel spacing for a scale group, in SI units, where the last changes
    /// sent it.
    pub fn group_amplitude(&self, group: &ScaleGroup) -> f64 {
        self.group_base(group) * self.scale * self.per_row(group)
    }

    /// Whether a scale group's amplitude is per millimeter: with Paper Scale, but for stim
    /// channels, whose rows hold codes rather than amplitudes.
    fn per_mm(&self, group: &ScaleGroup) -> bool {
        self.paper_scale && !self.kind_and_unit(group).0.is_stim()
    }

    /// A scale group's amplitude before `scale`: per row, or per millimeter with Paper
    /// Scale. Where Auto Scale and scaling left none it is the default, with Paper Scale
    /// [`paper_default`](Self::paper_default).
    fn group_base(&self, group: &ScaleGroup) -> f64 {
        if let Some(&base) = self.fitted.get(group) {
            return base;
        }
        if self.per_mm(group) {
            return self.paper_default(group);
        }
        let (kind, unit) = self.kind_and_unit(group);
        group_default(kind, unit)
    }

    /// A scale group's sensitivity with Paper Scale where Auto Scale and scaling left none, in SI units per millimeter: its type's (as set, or its standard), which is
    /// in the type's quantity, or for a type without one in its channels' own unit. Channels
    /// in another quantity than their type's take their default amplitude over
    /// [`STANDARD_ROW_MM`], in their own unit too.
    fn paper_default(&self, group: &ScaleGroup) -> f64 {
        let (kind, unit) = self.kind_and_unit(group);
        match types::start(kind).quantity {
            Some(own) if *unit == UnitKey::Quantity(own) => {
                self.types.sensitivity(kind).unwrap_or(1.0)
            }
            None => self.types.sensitivity(kind).unwrap_or(1.0) * self.group_to_si(group),
            Some(_) => group_default(kind, unit) / STANDARD_ROW_MM * self.group_to_si(group),
        }
    }

    /// Whether a scale group has no standard sensitivity with Paper Scale, so that Auto
    /// Scale fits it as Paper Scale starts: its channels aren't in their type's quantity,
    /// or the type has none and no sensitivity was set for it. Never without Paper Scale,
    /// and never for stim channels.
    pub fn without_standard(&self, group: &ScaleGroup) -> bool {
        let (kind, unit) = self.kind_and_unit(group);
        self.per_mm(group)
            && match types::start(kind).quantity {
                Some(own) => *unit != UnitKey::Quantity(own),
                None => self.types.sensitivity(kind) == types::standard_sensitivity(kind),
            }
    }

    fn kind_and_unit<'a>(&'a self, group: &'a ScaleGroup) -> (&'a ChannelKind, &'a UnitKey) {
        match group {
            ScaleGroup::Shared(kind, unit) => (kind, unit),
            ScaleGroup::Channel(c) => (self.kind_of(*c), self.unit_of(*c)),
        }
    }

    /// The factor from the unit of a scale group's channels to SI: that of its first
    /// channel, as channels in volts and microvolts may share one.
    fn group_to_si(&self, group: &ScaleGroup) -> f64 {
        let channel = match group {
            ScaleGroup::Channel(c) => Some(*c),
            ScaleGroup::Shared(kind, unit) => (0..self.kinds.len() as u32)
                .map(ChannelId)
                .find(|&c| self.kind_of(c) == kind && self.unit_of(c) == unit),
        };
        channel.map_or(1.0, |c| self.to_si(c))
    }

    /// Millimeters per row for a scale group whose amplitude is per millimeter, 1 for one
    /// whose amplitude is per row.
    fn per_row(&self, group: &ScaleGroup) -> f64 {
        match self.row_mm() {
            Some(row_mm) if self.per_mm(group) => row_mm,
            _ => 1.0,
        }
    }

    /// The height of a row in millimeters on screen, once the trace area's is known.
    pub fn row_mm(&self) -> Option<f64> {
        self.area_mm.map(|[_, height]| height / self.rows() as f64)
    }

    /// Tells the trace area's width and height in millimeters on screen, which Paper Scale
    /// keeps amplitudes per millimeter and its paper speed at: a wider area shows more
    /// seconds, from the same start. Sizes that aren't positive and finite (a minimized
    /// window's) are ignored.
    pub fn set_area_mm(&mut self, mm: [f64; 2]) {
        if !mm.iter().all(|x| x.is_finite() && *x > 0.0) {
            return;
        }
        let before = self.area_mm.replace(mm);
        if let (true, Some([was, _])) = (self.paper_scale, before)
            && was != mm[0]
        {
            self.at_once(|view| {
                view.span *= mm[0] / was;
                view.clamp();
            });
        }
    }

    /// The paper speed with Paper Scale: millimeters on screen per second, where the last
    /// changes sent the window; `None` without it.
    pub fn speed(&self) -> Option<f64> {
        let [width, _] = self.area_mm?;
        self.paper_scale.then_some(width / self.span)
    }

    /// Makes the span that of the paper speed set (see
    /// [`set_paper_speed`](Self::set_paper_speed)) from the same start (as far as the
    /// recording goes).
    fn paper_span(&mut self) {
        if let Some([width, _]) = self.area_mm {
            self.span = width / self.paper_speed;
            self.clamp();
        }
    }

    /// Makes the span that of the speed of [`SPEEDS`] `snap` picks from the one now, from
    /// the same start (as far as the recording goes); nothing without Paper Scale.
    fn snap_span(&mut self, snap: Snap) {
        if let (Some(speed), Some([width, _])) = (self.speed(), self.area_mm) {
            self.span = width / snap_speed(speed, snap);
            self.clamp();
        }
    }

    /// Whether Paper Scale is on: amplitudes per millimeter on screen rather than per row,
    /// and time as a paper speed.
    pub fn paper_scale(&self) -> bool {
        self.paper_scale
    }

    /// Turns Paper Scale on or off. Turned on, every scale group goes to its type's
    /// sensitivity (see [`TypeSettings::sensitivity`]) and the window to the paper speed
    /// (see [`set_paper_speed`](Self::set_paper_speed)), from the same start. Turned off,
    /// the window's span and the scales return to what they were before (what changed
    /// meanwhile is dropped), from the same start. Either way the change animates like a
    /// view action if `animate` (not as a recording opens). Turning it on needs the trace
    /// area's size ([`set_area_mm`](Self::set_area_mm)); returns whether Paper Scale is as
    /// asked.
    pub fn set_paper_scale(&mut self, on: bool, animate: bool) -> bool {
        if on == self.paper_scale {
            return true;
        }
        if self.area_mm.is_none() {
            return !on;
        }
        let change = |view: &mut Self| {
            if !on {
                view.paper_scale = false;
                if let Some(before) = view.before_paper.take() {
                    view.span = before.span;
                    view.fitted = before.fitted;
                    view.scale = before.scale;
                    view.alone = before.alone;
                }
                view.clamp();
                return;
            }
            view.before_paper = Some(Scales {
                span: view.span,
                fitted: view.fitted.clone(),
                scale: view.scale,
                alone: view.alone.clone(),
            });
            // The groups with a standard go to it. The others keep their traces' height,
            // rounded to the next step of the series (no taller), and stim rows their
            // amplitude, as `scale` starts over.
            let groups = view.all_groups();
            let amplitudes: Vec<f64> = groups.iter().map(|g| view.group_amplitude(g)).collect();
            let row_mm = view.row_mm().unwrap_or(1.0);
            view.paper_scale = true;
            view.scale = 1.0;
            for (group, amplitude) in groups.into_iter().zip(amplitudes) {
                if !view.per_mm(&group) {
                    view.fitted.insert(group, amplitude);
                } else if view.without_standard(&group) {
                    let sensitivity = snap_sensitivity(amplitude / row_mm, Snap::Up);
                    view.fitted.insert(group, sensitivity);
                } else {
                    view.fitted.remove(&group);
                }
            }
            view.paper_span();
        };
        if animate {
            self.animated(change);
        } else {
            self.at_once(change);
        }
        true
    }

    /// Fits the scales turning Paper Scale off returns to with `amplitudes` (per row, SI
    /// units), where none were fitted: a recording that opens with Paper Scale on is fitted
    /// for when it is turned off too.
    pub fn fit_before_paper(&mut self, amplitudes: &HashMap<ScaleGroup, f64>) {
        let Some(before) = &mut self.before_paper else {
            return;
        };
        for (group, &amplitude) in amplitudes {
            if amplitude.is_finite() && amplitude > 0.0 {
                before
                    .fitted
                    .entry(group.clone())
                    .or_insert(amplitude / before.scale);
            }
        }
    }

    /// A scale group's sensitivity with Paper Scale: SI units per millimeter on screen;
    /// `None` without it, and for stim channels.
    pub fn group_sensitivity(&self, group: &ScaleGroup) -> Option<f64> {
        self.per_mm(group)
            .then(|| self.group_base(group) * self.scale)
    }

    /// The scale groups of every channel.
    fn all_groups(&self) -> Vec<ScaleGroup> {
        let mut groups: Vec<ScaleGroup> = Vec::new();
        for c in 0..self.kinds.len() as u32 {
            let group = self.scale_group(ChannelId(c));
            if !groups.contains(&group) {
                groups.push(group);
            }
        }
        groups
    }

    /// Steps every scale group's sensitivity to the next of [`SENSITIVITIES`]: smaller
    /// (taller traces) if `up`. Stim channels scale by [`SCALE_STEP`], as without Paper
    /// Scale.
    fn step_groups(&mut self, up: bool) {
        for group in self.all_groups() {
            let base = self.stepped(&group, up);
            self.fitted.insert(group, base);
        }
    }

    /// A scale group's base after a step (see [`step_groups`](Self::step_groups)).
    fn stepped(&self, group: &ScaleGroup, up: bool) -> f64 {
        let base = self.group_base(group);
        if !self.per_mm(group) {
            return if up {
                base / SCALE_STEP
            } else {
                base * SCALE_STEP
            };
        }
        let snap = if up { Snap::Previous } else { Snap::Next };
        snap_sensitivity(base * self.scale, snap) / self.scale
    }

    /// Steps `channels`' sensitivities each on its own, as
    /// [`scale_channels`](Self::scale_channels) scales them.
    fn step_channels(&mut self, channels: &[ChannelId], up: bool) {
        for &c in channels {
            if c.0 as usize >= self.kinds.len() {
                continue;
            }
            let base = self.stepped(&self.scale_group(c), up);
            self.alone.insert(c);
            self.fitted.insert(ScaleGroup::Channel(c), base);
        }
    }

    /// Amplitude per channel spacing for one channel, in its own physical unit. A unit
    /// without a known SI factor counts as SI.
    /// On its way there while a change animates (on a log scale, so a step looks as large
    /// all the way).
    pub fn channel_amplitude(&self, channel: ChannelId) -> f64 {
        let to = self.target_amplitude(channel);
        match self.eased() {
            Some((from, t)) => match from.amplitudes.get(channel.0 as usize) {
                Some(&from) => log_mix(from, to, t),
                None => to,
            },
            None => to,
        }
    }

    /// Where the last changes sent [`channel_amplitude`](Self::channel_amplitude).
    fn target_amplitude(&self, channel: ChannelId) -> f64 {
        self.group_amplitude(&self.scale_group(channel)) / self.to_si(channel)
    }

    /// The channels `channel` shares its amplitude with: its own group if it was scaled on
    /// its own or its type is scaled each channel on its own, else those of its type whose
    /// units measure the same.
    pub fn scale_group(&self, channel: ChannelId) -> ScaleGroup {
        let kind = self.kind_of(channel);
        if self.alone.contains(&channel) || self.types.own_scale(kind) {
            ScaleGroup::Channel(channel)
        } else {
            ScaleGroup::Shared(kind.clone(), self.unit_of(channel).clone())
        }
    }

    /// Makes `channels` `factor` times taller, each on its own: a channel that shares its
    /// type's amplitude leaves the group for one of its own, starting where the group's is.
    pub fn scale_channels(&mut self, channels: &[ChannelId], factor: f64) {
        if !(factor.is_finite() && factor > 0.0) {
            return;
        }
        self.at_once(|view| {
            for &c in channels {
                if c.0 as usize >= view.kinds.len() {
                    continue;
                }
                let base = view.group_base(&view.scale_group(c));
                view.alone.insert(c);
                view.fitted.insert(ScaleGroup::Channel(c), base / factor);
            }
        });
    }

    /// The channels a scaling over `channel` scales: the selection if `channel` is in it,
    /// else `channel` alone.
    pub fn scale_targets(&self, channel: ChannelId) -> Vec<ChannelId> {
        if self.is_selected(channel) {
            self.selected()
        } else {
            vec![channel]
        }
    }

    /// Whether `channel` was scaled on its own though its type shares an amplitude: the
    /// channel list marks it, and [`rejoin`](Self::rejoin) returns it to its group.
    pub fn scaled_alone(&self, channel: ChannelId) -> bool {
        self.alone.contains(&channel) && !self.types.own_scale(self.kind_of(channel))
    }

    /// Returns `channels` to their type's amplitude. A channel of a type scaled each channel
    /// on its own keeps its amplitude.
    pub fn rejoin(&mut self, channels: &[ChannelId]) {
        self.at_once(|view| {
            for &c in channels {
                if view.alone.remove(&c) && !view.types.own_scale(view.kind_of(c)) {
                    view.fitted.remove(&ScaleGroup::Channel(c));
                }
            }
        });
    }

    fn unit_of(&self, channel: ChannelId) -> &UnitKey {
        const NONE: &UnitKey = &UnitKey::Label(String::new());
        self.units.get(channel.0 as usize).unwrap_or(NONE)
    }

    /// The factor from a channel's physical unit to SI; 1 for a unit without a known one.
    pub fn to_si(&self, channel: ChannelId) -> f64 {
        let i = channel.0 as usize;
        self.to_si.get(i).copied().flatten().unwrap_or(1.0)
    }

    /// Sets the amplitude per channel spacing (SI units) of each scale group given; the
    /// others, and values that aren't positive and finite, stay as they are. With Paper
    /// Scale, the sensitivity becomes the one of [`SENSITIVITIES`] that keeps the traces no
    /// taller. If `animate`, the traces take their time to get there (see
    /// [`advance`](Self::advance)).
    pub fn set_amplitudes(&mut self, amplitudes: HashMap<ScaleGroup, f64>, animate: bool) {
        let change = |view: &mut Self| {
            for (group, amplitude) in amplitudes {
                if amplitude.is_finite() && amplitude > 0.0 {
                    let base = if view.per_mm(&group) {
                        snap_sensitivity(amplitude / view.per_row(&group), Snap::Up)
                    } else {
                        amplitude
                    };
                    view.fitted.insert(group, base / view.scale);
                }
            }
        };
        if animate {
            self.animated(change);
        } else {
            self.at_once(change);
        }
    }

    /// The channel's type (misc for a channel not in the recording).
    pub fn kind_of(&self, channel: ChannelId) -> &ChannelKind {
        self.kinds
            .get(channel.0 as usize)
            .unwrap_or(&ChannelKind::MISC)
    }

    /// The recording's channel types, each once, in the order.
    pub fn kinds(&self) -> Vec<ChannelKind> {
        let mut kinds: Vec<ChannelKind> = Vec::new();
        for &c in &self.order {
            let kind = self.kind_of(c);
            if !kinds.contains(kind) {
                kinds.push(kind.clone());
            }
        }
        kinds
    }

    /// A channel's type as the file gives it (misc for a channel not in the recording).
    pub fn file_kind(&self, channel: ChannelId) -> &ChannelKind {
        self.file_kinds
            .get(channel.0 as usize)
            .unwrap_or(&ChannelKind::MISC)
    }

    /// Whether a channel's type differs from the file's.
    pub fn retyped(&self, channel: ChannelId) -> bool {
        self.kind_of(channel) != self.file_kind(channel)
    }

    /// Counts the changes of channels' types: it differs after any change.
    pub fn kinds_revision(&self) -> u64 {
        self.kinds_revision
    }

    /// Gives `channels` the type `kind`, never stim (only [`kinds_from_file`] makes a channel
    /// stim again, as only the readers make one). The order follows: each changed channel
    /// moves to its new type's channels in its stream, by its place in the file. The first
    /// row on screen stays first unless it changed. Returns whether a type changed.
    ///
    /// [`kinds_from_file`]: Self::kinds_from_file
    pub fn set_kind(&mut self, channels: &[ChannelId], kind: &ChannelKind) -> bool {
        if kind.is_stim() {
            return false;
        }
        let changes: Vec<_> = channels.iter().map(|&c| (c, kind.clone())).collect();
        self.retype(changes)
    }

    /// Returns `channels` to the types the file gives them, as [`set_kind`](Self::set_kind).
    pub fn kinds_from_file(&mut self, channels: &[ChannelId]) -> bool {
        let changes: Vec<_> = channels
            .iter()
            .map(|&c| (c, self.file_kind(c).clone()))
            .collect();
        self.retype(changes)
    }

    /// Gives each channel of `changes` its type, as a loaded `channels.tsv` says, in one
    /// change: stim only where the file gives the channel stim (as only the readers make a
    /// channel stim). Returns whether a type changed, and how many changes to stim were
    /// left out.
    pub fn apply_kinds(&mut self, changes: &[(ChannelId, ChannelKind)]) -> (bool, usize) {
        let (taken, refused): (Vec<_>, Vec<_>) = changes
            .iter()
            .cloned()
            .partition(|(c, kind)| !kind.is_stim() || self.file_kind(*c).is_stim());
        (self.retype(taken), refused.len())
    }

    fn retype(&mut self, changes: Vec<(ChannelId, ChannelKind)>) -> bool {
        self.at_once(|view| view.retype_now(changes))
    }

    fn retype_now(&mut self, changes: Vec<(ChannelId, ChannelKind)>) -> bool {
        let mut changed = BTreeSet::new();
        for (c, kind) in changes {
            if let Some(old) = self.kinds.get_mut(c.0 as usize)
                && *old != kind
            {
                *old = kind;
                changed.insert(c);
            }
        }
        if changed.is_empty() {
            return false;
        }
        self.kinds_revision += 1;
        // The first channel on screen that keeps its type stays where it is.
        let anchor = self.rows_order[self.visible_rows()]
            .iter()
            .copied()
            .find(|c| !changed.contains(c));
        let fraction = self.top - self.top.floor();
        self.order = sorted(&self.stream_of, &self.kinds);
        for (i, c) in self.order.iter().enumerate() {
            self.place[c.0 as usize] = i;
        }
        self.rows_order = self.shown_in_order();
        if let Some(row) = anchor.and_then(|c| self.row_of(c)) {
            self.top = row as f64 + fraction;
        }
        self.clamp();
        true
    }

    /// Whether a channel is selected in the channel list.
    pub fn is_selected(&self, channel: ChannelId) -> bool {
        self.selected.contains(&channel)
    }

    /// The selected channels, in the order.
    pub fn selected(&self) -> Vec<ChannelId> {
        self.order
            .iter()
            .copied()
            .filter(|c| self.selected.contains(c))
            .collect()
    }

    /// Selects `channel` alone.
    pub fn select(&mut self, channel: ChannelId) {
        self.selected = BTreeSet::from([channel]);
        self.anchor = Some(channel);
    }

    /// Adds `channel` to the selection or takes it out (⌘-click).
    pub fn toggle_selected(&mut self, channel: ChannelId) {
        if !self.selected.remove(&channel) {
            self.selected.insert(channel);
        }
        self.anchor = Some(channel);
    }

    /// Selects the channels of `listed` (the list's rows, in its order) from the last clicked
    /// one to `channel` (⇧-click), or `channel` alone if the last clicked isn't listed.
    pub fn select_range(&mut self, listed: &[ChannelId], channel: ChannelId) {
        let from = self
            .anchor
            .and_then(|a| listed.iter().position(|&c| c == a));
        let (Some(from), Some(to)) = (from, listed.iter().position(|&c| c == channel)) else {
            self.select(channel);
            return;
        };
        self.selected = listed[from.min(to)..=from.max(to)]
            .iter()
            .copied()
            .collect();
    }

    /// Selects the channels of a type (in `stream`, for a recording grouped by stream),
    /// hidden ones too.
    pub fn select_group(&mut self, stream: Option<usize>, kind: &ChannelKind) {
        self.selected = (0..self.order.len())
            .filter(|&c| self.in_group(c, stream, kind))
            .map(|c| ChannelId(c as u32))
            .collect();
        self.anchor = None;
    }

    /// Selects every channel, hidden ones too.
    pub fn select_all(&mut self) {
        self.selected = self.order.iter().copied().collect();
        self.anchor = None;
    }

    /// Selects the bad channels.
    pub fn select_bad(&mut self) {
        self.selected = self.bad.clone();
        self.anchor = None;
    }

    /// Clears the selection; returns whether anything was selected.
    pub fn clear_selection(&mut self) -> bool {
        self.anchor = None;
        !std::mem::take(&mut self.selected).is_empty()
    }

    /// Whether `channel` removes the offset, centered on its mean over the window and read from
    /// it: its type's Remove Offset (never stim). Other channels but stim ones are centered on their mean
    /// over the whole recording.
    pub fn removes_offset(&self, channel: ChannelId) -> bool {
        self.types.remove_offset(self.kind_of(channel))
    }

    pub fn type_settings(&self) -> &TypeSettings {
        &self.types
    }

    /// The per-type settings from now on (the app's settings decide). Amplitudes fitted to
    /// groups that no longer exist stay, for when they come back. With Paper Scale, the
    /// types whose sensitivity changed go to it.
    pub fn set_type_settings(&mut self, types: TypeSettings) {
        self.at_once(|view| {
            if view.paper_scale {
                let before = &view.types;
                view.fitted.retain(|group, _| match group {
                    ScaleGroup::Shared(kind, _) => {
                        before.sensitivity(kind) == types.sensitivity(kind)
                    }
                    ScaleGroup::Channel(_) => true,
                });
            }
            view.types = types;
        });
    }

    pub fn is_bad(&self, channel: ChannelId) -> bool {
        self.bad.contains(&channel)
    }

    pub fn bad_channels(&self) -> impl Iterator<Item = ChannelId> + '_ {
        self.bad.iter().copied()
    }

    /// Whether a channel has a row (on screen or not); `false` for unknown channels.
    pub fn is_shown(&self, channel: ChannelId) -> bool {
        self.hidden.get(channel.0 as usize) == Some(&false)
    }

    /// The group a channel belongs to in the order: its stream (by its index in the
    /// recording; `None` without streams) and its type. A group's channels stay together,
    /// as do a stream's groups.
    pub fn group_of(&self, channel: ChannelId) -> (Option<usize>, ChannelKind) {
        self.group(channel.0 as usize)
    }

    /// How many channels of a group (see [`group_of`](Self::group_of)) are shown, and how
    /// many it has.
    pub fn group_shown(&self, stream: Option<usize>, kind: &ChannelKind) -> (usize, usize) {
        (0..self.order.len())
            .filter(|&c| self.in_group(c, stream, kind))
            .fold((0, 0), |(shown, all), c| {
                (shown + usize::from(!self.hidden[c]), all + 1)
            })
    }

    /// Applies a view action; those that move the window or scale traces take their time
    /// (see [`advance`](Self::advance)). Returns `false` for actions outside the view
    /// (open, quit, ...).
    pub fn apply(&mut self, action: Action) -> bool {
        if animates(action) {
            self.animated(|view| view.apply_now(action))
        } else {
            self.apply_now(action)
        }
    }

    /// Moves the window to start at `seconds` from the start of the recording, as far as
    /// the recording goes, taking its time (see [`advance`](Self::advance)).
    pub fn go_to(&mut self, seconds: f64) {
        self.animated(|view| view.pan(seconds - view.start));
    }

    fn apply_now(&mut self, action: Action) -> bool {
        let rows = self.rows() as f64;
        match action {
            Action::PanLeft => self.pan(-self.span / 4.0),
            Action::PanRight => self.pan(self.span / 4.0),
            Action::PageLeft => self.pan(-self.span),
            Action::PageRight => self.pan(self.span),
            Action::ToStart => self.pan(-self.duration),
            Action::ToEnd => self.pan(self.duration),
            // From the window's start, as Default Window keeps it, so zooming in and out
            // returns to the same window unless the end of the recording moved it.
            Action::ZoomIn if self.paper_scale => self.snap_span(Snap::Next),
            Action::ZoomOut if self.paper_scale => self.snap_span(Snap::Previous),
            Action::ZoomIn => self.zoom(ZOOM_STEP, 0.0),
            Action::ZoomOut => self.zoom(1.0 / ZOOM_STEP, 0.0),
            Action::DefaultWindow if self.paper_scale => self.paper_span(),
            Action::DefaultWindow => {
                self.span = self.default_span;
                self.clamp();
            }
            Action::Fit => {
                self.start = 0.0;
                self.span = self.duration;
                self.clamp();
            }
            // Row steps land on whole rows, also after smooth scrolling. Rows slide to
            // where row actions take them, as after a jump to a channel.
            Action::ChannelUp => self.jump_to((self.top - 1.0).ceil()),
            Action::ChannelDown => self.jump_to((self.top + 1.0).floor()),
            Action::ChannelPageUp => self.jump_to((self.top - rows).ceil()),
            Action::ChannelPageDown => self.jump_to((self.top + rows).floor()),
            Action::FirstChannels => self.jump_to(0.0),
            Action::LastChannels => self.jump_to(f64::INFINITY),
            Action::MoreChannels => {
                let more = (rows * ROWS_STEP).round() as usize;
                self.jump(|view| view.set_rows(more.max(view.rows() + 1)));
            }
            Action::FewerChannels => {
                let fewer = (rows / ROWS_STEP).round() as usize;
                self.jump(|view| view.set_rows(fewer.min(view.rows().saturating_sub(1))));
            }
            Action::ScaleUp | Action::ScaleDown if self.paper_scale => {
                self.step_groups(action == Action::ScaleUp);
            }
            Action::ScaleSelectedUp | Action::ScaleSelectedDown if self.paper_scale => {
                self.step_channels(&self.selected(), action == Action::ScaleSelectedUp);
            }
            Action::ScaleUp => self.scale(SCALE_STEP),
            Action::ScaleDown => self.scale(1.0 / SCALE_STEP),
            Action::ScaleSelectedUp => self.scale_channels(&self.selected(), SCALE_STEP),
            Action::ScaleSelectedDown => self.scale_channels(&self.selected(), 1.0 / SCALE_STEP),
            Action::SelectAllChannels => self.select_all(),
            Action::SelectBadChannels => self.select_bad(),
            Action::DeselectChannels => {
                self.clear_selection();
            }
            // With Paper Scale, the groups without a standard stay as they are, for the
            // viewer to fit them.
            Action::DefaultScale => {
                let kept: Vec<(ScaleGroup, f64)> = self
                    .all_groups()
                    .into_iter()
                    .filter(|g| self.without_standard(g))
                    .map(|g| {
                        let base = self.group_base(&g) * self.scale;
                        (g, base)
                    })
                    .collect();
                self.fitted.clear();
                self.alone.clear();
                self.scale = 1.0;
                self.fitted.extend(kept);
            }
            Action::Open
            | Action::GoToTime
            | Action::TogglePlayback
            | Action::OpenRecent(_)
            | Action::ClearRecent
            | Action::Close
            | Action::Quit
            | Action::Settings
            | Action::Shortcuts
            | Action::RecordingInfo
            | Action::About
            | Action::CheckForUpdates
            | Action::ToggleMenuBar
            | Action::ShowMenu
            | Action::ToggleSidebar
            | Action::ToggleStatusBar
            | Action::ToggleScaleBars
            | Action::ToggleMinimap
            | Action::ToggleClockTime
            | Action::TogglePaperScale
            | Action::ToggleFilters
            | Action::Filters
            | Action::PlaybackSpeed(_)
            | Action::AutoScale
            | Action::StimEveryChange
            | Action::StimFromZero
            | Action::StimIncreasing
            | Action::ToggleInitialCode
            | Action::ToggleEditing
            | Action::Undo
            | Action::Redo
            | Action::DeleteAnnotation
            | Action::MergeAnnotations
            | Action::Deselect
            | Action::LoadAnnotations
            | Action::SaveAnnotations
            | Action::ExportShownAnnotations
            | Action::LoadChannels
            | Action::SaveChannels => return false,
        }
        true
    }

    /// Applies a gesture made over a trace area of size `area`, with the pointer at
    /// `pointer_x` points from its left edge (zooming centers on the area without one).
    pub fn gesture(&mut self, gesture: Gesture, area: Area, pointer_x: Option<f64>) {
        match gesture {
            Gesture::Pan { points } => {
                self.pan_points(points, area.width);
            }
            Gesture::ScrollRows { points } => {
                self.scroll_points(points, area.height);
            }
            Gesture::Zoom { factor } => {
                let anchor = match pointer_x {
                    Some(x) if area.width > 0.0 => (x / area.width).clamp(0.0, 1.0),
                    _ => 0.5,
                };
                self.zoom(factor, anchor);
            }
            Gesture::Scale { factor } => self.scale(factor),
            Gesture::Rows { factor } => self.zoom_rows(factor),
            // Needs the channel under the pointer, which the viewer finds (see
            // [`scale_channels`](Self::scale_channels)).
            Gesture::ScaleChannel { .. } => {}
        }
    }

    /// Shows `factor` times fewer rows (above 1 magnifies them), in whole rows: what a step
    /// leaves over from rounding carries over to the next, so slow scrolling adds up.
    pub fn zoom_rows(&mut self, factor: f64) {
        if !(factor.is_finite() && factor > 0.0) {
            return;
        }
        let rows = self.rows();
        let wanted = rows as f64 * self.rows_residual / factor;
        let n = (wanted.round().max(1.0)) as usize;
        if n != rows {
            self.set_rows(n);
        }
        // At the ends (one row, or all of them) nothing carries over.
        let now = self.rows();
        self.rows_residual = if n == now && n > 1 {
            (wanted / now as f64).clamp(0.5, 2.0)
        } else {
            1.0
        };
    }

    /// Moves the window by `seconds` (positive is later).
    pub fn pan(&mut self, seconds: f64) {
        if !seconds.is_finite() || seconds == 0.0 {
            return;
        }
        self.at_once(|view| {
            view.direction = if seconds > 0.0 {
                Direction::Forward
            } else {
                Direction::Backward
            };
            view.start += seconds;
            view.clamp();
        });
    }

    /// Moves the traces right by `points` in an area `width` points wide, as dragging does.
    /// Returns the points the recording's edges stopped, signed as `points`.
    pub fn pan_points(&mut self, points: f64, width: f64) -> f64 {
        if !(width > 0.0 && points.is_finite()) {
            return 0.0;
        }
        self.at_once(|view| {
            let before = view.start;
            view.pan(-points / width * view.span);
            let moved = (before - view.start) / view.span * width;
            stopped(points, moved)
        })
    }

    /// Moves the rows down by `points` in an area `height` points tall, showing earlier
    /// channels. Returns the points the first and last rows stopped, signed as `points`.
    pub fn scroll_points(&mut self, points: f64, height: f64) -> f64 {
        let row = self.row_height(height);
        if !(row > 0.0 && points.is_finite()) {
            return 0.0;
        }
        let before = self.top;
        self.set_top(self.top - points / row);
        let moved = (before - self.top) * row;
        stopped(points, moved)
    }

    /// Magnifies time by `factor` (above 1 zooms in), keeping the time at `anchor` (0 is
    /// the left edge, 1 the right) in place unless the recording's edges stop it.
    pub fn zoom(&mut self, factor: f64, anchor: f64) {
        if !(factor.is_finite() && factor > 0.0) {
            return;
        }
        let anchor = anchor.clamp(0.0, 1.0);
        self.at_once(|view| {
            let at = view.start + anchor * view.span;
            view.span /= factor;
            view.clamp_span();
            view.start = at - anchor * view.span;
            view.clamp();
        });
    }

    /// Makes traces `factor` times taller.
    pub fn scale(&mut self, factor: f64) {
        if factor.is_finite() && factor > 0.0 {
            self.at_once(|view| view.scale /= factor);
        }
    }

    /// Seconds [`Action::DefaultWindow`] shows from now on; the window shown now stays.
    /// Values that aren't positive and finite are ignored.
    pub fn set_default_span(&mut self, seconds: f64) {
        if seconds.is_finite() && seconds > 0.0 {
            self.default_span = seconds;
        }
    }

    pub fn default_span(&self) -> f64 {
        self.default_span
    }

    /// Millimeters per second [`Action::DefaultWindow`] and turning on Paper Scale show from
    /// now on; the window shown now stays. Values that aren't positive and finite
    /// are ignored.
    pub fn set_paper_speed(&mut self, mm_per_second: f64) {
        if mm_per_second.is_finite() && mm_per_second > 0.0 {
            self.paper_speed = mm_per_second;
        }
    }

    pub fn paper_speed(&self) -> f64 {
        self.paper_speed
    }

    /// Marks a channel bad or good.
    pub fn set_bad(&mut self, channel: ChannelId, bad: bool) {
        if !bad {
            self.bad.remove(&channel);
        } else if (channel.0 as usize) < self.kinds.len() {
            self.bad.insert(channel);
        }
    }

    /// Shows `rows` rows (at least 1, at most all), keeping the top row. Asking for all
    /// rows or more keeps a larger number chosen before, for when hidden channels return.
    pub fn set_rows(&mut self, rows: usize) {
        let n = self.rows_order.len();
        self.rows = if rows >= n { self.rows.max(n) } else { rows };
        self.clamp();
    }

    /// Shows or hides a channel's row. The first row on screen stays first while it is
    /// shown; the rows on screen stay as many as chosen while there are enough.
    pub fn set_shown(&mut self, channel: ChannelId, shown: bool) {
        if let Some(hidden) = self.hidden.get_mut(channel.0 as usize) {
            *hidden = !shown;
            self.rebuild_rows();
        }
    }

    /// How many channels of a stream (by its index in the recording) are shown, and how many
    /// it has.
    pub fn stream_shown(&self, stream: usize) -> (usize, usize) {
        self.stream_of
            .iter()
            .zip(&self.hidden)
            .filter(|&(&s, _)| s == Some(stream))
            .fold((0, 0), |(shown, all), (_, &hidden)| {
                (shown + usize::from(!hidden), all + 1)
            })
    }

    /// Shows or hides every channel of a stream, as [`set_shown`](Self::set_shown).
    pub fn set_stream_shown(&mut self, stream: usize, shown: bool) {
        for (hidden, &s) in self.hidden.iter_mut().zip(&self.stream_of) {
            if s == Some(stream) {
                *hidden = !shown;
            }
        }
        self.rebuild_rows();
    }

    /// Shows or hides every channel of a group (see [`group_of`](Self::group_of)), as
    /// [`set_shown`](Self::set_shown).
    pub fn set_group_shown(&mut self, stream: Option<usize>, kind: &ChannelKind, shown: bool) {
        for c in 0..self.order.len() {
            if self.in_group(c, stream, kind) {
                self.hidden[c] = !shown;
            }
        }
        self.rebuild_rows();
    }

    /// Scrolls so that a shown channel's row is first on screen, or as close to it as the
    /// end of the list allows. Returns `false` for a hidden channel.
    pub fn scroll_to(&mut self, channel: ChannelId) -> bool {
        match self.row_of(channel) {
            Some(row) => {
                self.jump_to(row as f64);
                true
            }
            None => false,
        }
    }

    /// Scrolls just far enough that a shown channel's row is wholly on screen: it becomes
    /// the first row if it was above, the last if below; nothing moves if it is on screen.
    /// Returns `false` for a hidden channel.
    pub fn reveal(&mut self, channel: ChannelId) -> bool {
        let Some(row) = self.row_of(channel) else {
            return false;
        };
        let (row, rows) = (row as f64, self.rows() as f64);
        if row < self.top {
            self.jump_to(row);
        } else if row + 1.0 > self.top + rows {
            self.jump_to(row + 1.0 - rows);
        }
        true
    }

    /// How many times the rows moved in ways they may slide in, as they don't follow the
    /// pointer: jumps to a channel ([`scroll_to`](Self::scroll_to),
    /// [`reveal`](Self::reveal)), and the row actions ([`apply`](Self::apply): a row or a
    /// screen up or down, to the first or last rows, more or fewer rows).
    pub fn jumps(&self) -> u64 {
        self.jumps
    }

    fn jump_to(&mut self, top: f64) {
        self.jump(|view| view.set_top(top));
    }

    /// Makes `change` to the rows a jump (see [`jumps`](Self::jumps)) if the rows on screen
    /// moved or changed in number.
    fn jump(&mut self, change: impl FnOnce(&mut Self)) {
        let before = (self.top, self.rows());
        change(self);
        if (self.top, self.rows()) != before {
            self.jumps += 1;
        }
    }

    /// Scrolls so that row `top` (fractional for smooth scrolling) is first on screen.
    pub fn set_top(&mut self, top: f64) {
        if !top.is_nan() {
            self.top = top;
            self.clamp();
        }
    }

    /// The time at `x` points from the left edge of an area `width` points wide.
    pub fn time_at(&self, x: f64, width: f64) -> f64 {
        self.shown().start + x / width * self.span()
    }

    /// Points from the left edge at which time `t` lies.
    pub fn x_at(&self, t: f64, width: f64) -> f64 {
        (t - self.shown().start) / self.span() * width
    }

    /// Height of one row in an area `height` points tall.
    pub fn row_height(&self, height: f64) -> f64 {
        height / self.rows() as f64
    }

    /// The (fractional) row index at `y` points from the top.
    pub fn row_at(&self, y: f64, height: f64) -> f64 {
        self.shown_top() + y / self.row_height(height)
    }

    /// Points from the top of row `row`'s upper edge.
    pub fn y_of_row(&self, row: f64, height: f64) -> f64 {
        (row - self.shown_top()) * self.row_height(height)
    }

    /// The channel whose row is at `y` points from the top.
    pub fn channel_at(&self, y: f64, height: f64) -> Option<ChannelId> {
        let row = self.row_at(y, height);
        if row < 0.0 {
            return None;
        }
        self.rows_order.get(row.floor() as usize).copied()
    }

    /// The signal to show, whose tiles and means are asked for.
    pub fn signal(&self) -> &Signal {
        &self.signal
    }

    /// Asks for the tiles of `signal` from the next [`request`](Self::request) on, and until
    /// its filtered channels have their `overview` for what stands in for them, too.
    pub fn set_signal(&mut self, signal: Signal, overview: bool) {
        self.signal = signal;
        self.overview = overview;
    }

    /// What the tiles must cover for a trace area `width_px` physical pixels wide, of the
    /// signal as recorded.
    pub fn tile_view(&self, width_px: u32) -> View {
        View {
            version: SignalVersion::RAW,
            time: self.time(),
            width_px,
            channels: self.visible_channels().to_vec(),
        }
    }

    /// The generation of the last [`request`](Self::request), so other keys can join its
    /// queue.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The tiles to ask for when the tile view changed since the last call: a new
    /// generation and the keys from [`prefetch`], looking ahead in the direction of the
    /// last pan. `None` while the view stays the same.
    pub fn request(
        &mut self,
        recording: &Recording,
        width_px: u32,
        max_bytes: usize,
    ) -> Option<(u64, Vec<TileKey>)> {
        let view = self.tile_view(width_px);
        let asked = (view, self.signal.version(), self.overview);
        if self.requested.as_ref() == Some(&asked) {
            return None;
        }
        let keys = self.keys(recording, &asked.0, max_bytes);
        self.requested = Some(asked);
        self.generation += 1;
        Some((self.generation, keys))
    }

    /// The tiles for `view` and around it, most urgent first: with filtered channels, those
    /// on screen come before any others, then what stands in for the filtered ones while
    /// they wait for their overview.
    fn keys(&self, recording: &Recording, view: &View, max_bytes: usize) -> Vec<TileKey> {
        let around = |view: &View, bytes| prefetch(recording, view, self.direction, bytes);
        if !self.signal.is_filtered() {
            return around(view, max_bytes);
        }
        let views = self.signal.views(view);
        let [raw, filtered] = views.each_ref().map(|view| {
            let share = view.channels.len() as f64 / self.visible_channels().len().max(1) as f64;
            let mut keys = around(view, (max_bytes as f64 * share) as usize);
            let rest = keys.split_off(tiles_for_view(recording, view).len());
            (keys, rest)
        });
        let mut behind = Vec::new();
        if !self.overview && filtered.0.iter().any(|k| k.level > MAX_FILTERED_LEVEL) {
            let recorded = View {
                version: SignalVersion::RAW,
                ..views[1].clone()
            };
            behind = around(&recorded, 0);
        }
        [raw.0, filtered.0, behind, raw.1, filtered.1].concat()
    }

    /// The windows to ask for baseline means over when they changed since the last call:
    /// each visible channel's, top to bottom, except stim channels, which keep a baseline
    /// of 0. Channels centered on the window ([`removes_offset`](Self::removes_offset))
    /// ask for their samples in view; the others for all their samples once `whole` (the
    /// pyramid build has ended, so the mean of a whole recording is quick), their samples
    /// in view until then. So do channels a high-pass centers, for what stands in for them
    /// until they are filtered. `None` while nothing changed.
    pub fn mean_request(
        &mut self,
        recording: &Recording,
        whole: bool,
    ) -> Option<Vec<(ChannelId, Range<u64>)>> {
        let time = self.time();
        let windows: Vec<_> = self
            .visible_channels()
            .iter()
            .filter(|&&c| !self.kind_of(c).is_stim())
            .map(|&c| {
                let grid = recording.grid(recording.channel(c).grid);
                if whole && !self.removes_offset(c) && !self.signal.high_passed(c) {
                    (c, 0..grid.len())
                } else {
                    (c, samples_in(grid, &time))
                }
            })
            .collect();
        if self.mean_requested == windows {
            return None;
        }
        self.mean_requested = windows.clone();
        Some(windows)
    }

    /// The windows last asked for by [`ViewState::mean_request`].
    pub fn mean_windows(&self) -> &[(ChannelId, Range<u64>)] {
        &self.mean_requested
    }

    /// The rows after a change of what is shown, keeping the first channel on screen (or
    /// the next shown one after it) first.
    fn rebuild_rows(&mut self) {
        let row = self.top.floor();
        let anchor = self.rows_order.get(row as usize).copied();
        self.rows_order = self.shown_in_order();
        if let Some(anchor) = anchor {
            let place = self.place[anchor.0 as usize];
            let top = match self
                .rows_order
                .binary_search_by_key(&place, |c| self.place[c.0 as usize])
            {
                Ok(i) => i as f64 + (self.top - row),
                Err(i) => i as f64,
            };
            self.top = top;
        }
        self.clamp();
    }

    /// After the order changed: the places and rows follow it; the rows on screen stay.
    fn shown_in_order(&self) -> Vec<ChannelId> {
        self.order
            .iter()
            .copied()
            .filter(|&c| self.is_shown(c))
            .collect()
    }

    /// A channel's (by index) group, as [`group_of`](Self::group_of).
    fn group(&self, c: usize) -> (Option<usize>, ChannelKind) {
        (self.stream_of[c], self.kinds[c].clone())
    }

    /// Whether a channel (by index) is in the group of `stream` and `kind`.
    fn in_group(&self, c: usize, stream: Option<usize>, kind: &ChannelKind) -> bool {
        self.stream_of[c] == stream && self.kinds[c] == *kind
    }

    fn clamp_span(&mut self) {
        let shortest = self.min_span.min(self.duration);
        self.span = if self.span.is_nan() {
            self.duration
        } else {
            self.span.clamp(shortest, self.duration)
        };
    }

    fn clamp(&mut self) {
        self.clamp_span();
        let latest = self.duration - self.span;
        self.start = if self.start.is_nan() {
            0.0
        } else {
            self.start.clamp(0.0, latest.max(0.0))
        };
        self.rows = self.rows.max(1);
        let lowest = self.rows_order.len().saturating_sub(self.rows()) as f64;
        self.top = self.top.clamp(0.0, lowest);
    }
}

/// What of a move by `points` was stopped, when `moved` of it happened: none when (almost)
/// all of it did, as rounding leaves a trace of it in the middle of a recording.
fn stopped(points: f64, moved: f64) -> f64 {
    let rest = points - moved;
    if rest.abs() <= 1e-9 * points.abs().max(1.0) || rest.signum() != points.signum() {
        0.0
    } else {
        rest
    }
}
