//! Automatic amplitude scale: per scale group (a channel type's channels whose units measure
//! the same, or a channel on its own; see [`ScaleGroup`]), the amplitude at which what the
//! window draws fits the rows.
//!
//! What a channel draws in a pixel column spans the lowest to the highest of its samples
//! there (or of its buckets, when zoomed out), each counted in the column it starts in.
//! The channel's center is the median of its columns' midpoints, so a DC offset doesn't
//! matter, whatever the row is centered on. Every column deviates from it by its farther end, above
//! or below alike. A group's amplitude is the [`PERCENTILE`] of the deviations over its
//! good channels on screen: as ±amplitude spans a row, that much of what they draw stays
//! in their rows, and a single artifact doesn't shrink the rest. Working per column keeps
//! the cost to the screen's rows times its width, however many samples a column holds.
//!
//! A stim channel's codes are fitted differently: its row stays centered on 0 and clips the
//! trace, and its pulses may be too rare for the percentile. Its amplitude is the largest
//! code drawn, with some room ([`STIM_HEADROOM`]).

use std::collections::HashMap;

use kymo_core::tile::{Level, Query, Tile, TileData, samples_in};
use kymo_core::{ChannelId, Recording};

use crate::row_values::{Edge, edge};
use crate::view::{ScaleGroup, ViewState};

/// The share of a type's deviations that stays within the rows.
pub const PERCENTILE: f64 = 0.99;

/// A stim channel's amplitude over its largest code, which so stays clear of the edge its
/// row clips the trace at.
pub const STIM_HEADROOM: f64 = 1.1;

/// Per scale group with a good, non-flat channel on screen, the amplitude per channel
/// spacing (SI units) that fits what `query` draws of the window of `view` in a trace area
/// `width_px` pixels wide; none for stim channels with only code 0 there.
pub fn fit(
    recording: &Recording,
    view: &ViewState,
    query: &Query,
    width_px: u32,
) -> HashMap<ScaleGroup, f64> {
    let wanted: HashMap<ChannelId, ScaleGroup> = view
        .visible_channels()
        .iter()
        .filter(|&&c| !view.is_bad(c))
        .map(|&c| (c, view.scale_group(c)))
        .collect();
    let time = view.time();
    let width = width_px.max(1) as usize;
    let column = |t: f64| {
        let x = (t - time.start) / (time.end - time.start) * width as f64;
        (x.floor().max(0.0) as usize).min(width - 1)
    };

    // Per channel and pixel column, the lowest and highest value drawn there, in SI.
    let mut drawn: HashMap<ChannelId, Vec<(f64, f64)>> = HashMap::new();
    let want = |c: ChannelId| wanted.contains_key(&c);
    visit_drawn(recording, view, query, want, |channel, t, low, high| {
        let to_si = view.to_si(channel);
        let columns = drawn
            .entry(channel)
            .or_insert_with(|| vec![(f64::INFINITY, f64::NEG_INFINITY); width]);
        let (lo, hi) = &mut columns[column(t)];
        *lo = lo.min(low * to_si);
        *hi = hi.max(high * to_si);
    });

    let mut deviations: HashMap<ScaleGroup, Vec<f64>> = HashMap::new();
    for (channel, mut items) in drawn {
        items.retain(|&(lo, hi)| lo <= hi);
        if view.kind_of(channel).is_stim() {
            let largest = items
                .iter()
                .fold(0.0, |max: f64, (lo, hi)| max.max(lo.abs()).max(hi.abs()));
            // On its own in its group, as stim channels never share an amplitude.
            deviations.insert(wanted[&channel].clone(), vec![largest * STIM_HEADROOM]);
            continue;
        }
        let mut midpoints: Vec<f64> = items.iter().map(|&(lo, hi)| (lo + hi) / 2.0).collect();
        let Some(center) = quantile(&mut midpoints, 0.5) else {
            continue;
        };
        let own = items.iter().map(|&(lo, hi)| (hi - center).max(center - lo));
        let all = deviations.entry(wanted[&channel].clone()).or_default();
        let start = all.len();
        all.extend(own);
        // A flat channel says nothing about the scale.
        if all[start..].iter().all(|&d| d == 0.0) {
            all.truncate(start);
        }
    }
    deviations
        .into_iter()
        .filter_map(|(group, mut d)| {
            let amplitude = quantile(&mut d, PERCENTILE)?;
            (amplitude.is_finite() && amplitude > 0.0).then_some((group, amplitude))
        })
        .collect()
}

/// Items a block of [`window_edges`]'s scan holds: after each, a channel whose trace has
/// shown to be in its row is left alone.
const EDGE_BLOCK: usize = 512;

/// Per channel of `rows` (its row's baseline and amplitude, in its own unit) whose trace
/// lies wholly beyond an edge of its row over the window of `view`, as `query` draws it,
/// that edge (see [`edge`]). The scan goes through each tile's contiguous run of a
/// channel's items in view in blocks, a min/max in native units each, and leaves a channel
/// as soon as its trace has shown to be in its row (or on both sides of it): the first
/// block for a trace in its row, all of the window only for one that left it.
pub fn window_edges(
    recording: &Recording,
    view: &ViewState,
    query: &Query,
    rows: &HashMap<ChannelId, (f64, f64)>,
) -> HashMap<ChannelId, Edge> {
    let time = view.time();
    // The physical extremes so far of each channel still in question; `None` once in its row.
    let mut seen: HashMap<ChannelId, Option<(f64, f64)>> = HashMap::new();
    for placed in &query.draw {
        let tile = &placed.tile;
        let key = tile.key();
        let grid = recording.grid(key.block.grid);
        let visible = samples_in(grid, &time);
        let start = placed.samples.start.max(visible.start);
        let end = placed.samples.end.min(visible.end);
        if start >= end {
            continue;
        }
        let first_sample = key.sample_range().start;
        let bucket = key.level.bucket_len();
        let items = (start - first_sample) / bucket..(end - first_sample).div_ceil(bucket);
        // Raw samples one value each, buckets their minimum and maximum side by side.
        let per_item = if key.level == Level::RAW { 1 } else { 2 };
        for (row, &channel) in key.block.channels(grid).iter().enumerate() {
            let Some(&(baseline, amplitude)) = rows.get(&channel) else {
                continue;
            };
            let state = seen
                .entry(channel)
                .or_insert(Some((f64::INFINITY, f64::NEG_INFINITY)));
            let Some(extremes) = state else {
                continue;
            };
            let (gain, offset) = recording.channel(channel).tile_scaling();
            let base = row * tile.len();
            'runs: for valid in tile.valid() {
                let lo = u64::from(valid.start).max(items.start) as usize;
                let hi = u64::from(valid.end).min(items.end) as usize;
                let mut at = lo;
                while at < hi {
                    let next = (at + EDGE_BLOCK).min(hi);
                    let run = (base + at) * per_item..(base + next) * per_item;
                    at = next;
                    let (a, b) = match tile.data() {
                        TileData::I16(d) => i16_extremes(&d[run]),
                        TileData::I32(d) => i32_extremes(&d[run]),
                        TileData::F32(d) => float_extremes(&d[run]),
                    };
                    if a > b {
                        continue;
                    }
                    // A negative gain swaps the ends.
                    let (a, b) = (a * gain + offset, b * gain + offset);
                    *extremes = (extremes.0.min(a.min(b)), extremes.1.max(a.max(b)));
                    if edge(baseline, amplitude, *extremes).is_none() {
                        *state = None;
                        break 'runs;
                    }
                }
            }
        }
    }
    seen.into_iter()
        .filter_map(|(channel, state)| {
            let extremes = state.filter(|(lo, hi)| lo <= hi)?;
            let (baseline, amplitude) = rows[&channel];
            Some((channel, edge(baseline, amplitude, extremes)?))
        })
        .collect()
}

/// Lanes of the min/max passes: wide enough for the compiler's SIMD on any target.
const LANES: usize = 32;

macro_rules! int_extremes_of {
    ($name:ident, $t:ty) => {
        /// The smallest and largest of `values`; ±infinity the wrong way round for none.
        fn $name(values: &[$t]) -> (f64, f64) {
            let mut lo = [<$t>::MAX; LANES];
            let mut hi = [<$t>::MIN; LANES];
            let (chunks, rest) = values.as_chunks::<LANES>();
            for chunk in chunks {
                for i in 0..LANES {
                    lo[i] = lo[i].min(chunk[i]);
                    hi[i] = hi[i].max(chunk[i]);
                }
            }
            for (i, &v) in rest.iter().enumerate() {
                lo[i] = lo[i].min(v);
                hi[i] = hi[i].max(v);
            }
            if values.is_empty() {
                return (f64::INFINITY, f64::NEG_INFINITY);
            }
            let lo = lo.iter().copied().min().unwrap_or(<$t>::MAX);
            let hi = hi.iter().copied().max().unwrap_or(<$t>::MIN);
            (f64::from(lo), f64::from(hi))
        }
    };
}
int_extremes_of!(i16_extremes, i16);
int_extremes_of!(i32_extremes, i32);

/// The smallest and largest of `values` that aren't NaN; ±infinity the wrong way round for
/// none.
fn float_extremes(values: &[f32]) -> (f64, f64) {
    let mut lo = [f32::INFINITY; LANES];
    let mut hi = [f32::NEG_INFINITY; LANES];
    let (chunks, rest) = values.as_chunks::<LANES>();
    for chunk in chunks {
        for i in 0..LANES {
            // `min` and `max` drop NaN, returning the other value.
            lo[i] = lo[i].min(chunk[i]);
            hi[i] = hi[i].max(chunk[i]);
        }
    }
    for (i, &v) in rest.iter().enumerate() {
        lo[i] = lo[i].min(v);
        hi[i] = hi[i].max(v);
    }
    let lo = lo.iter().copied().fold(f32::INFINITY, f32::min);
    let hi = hi.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    (f64::from(lo), f64::from(hi))
}

/// Calls `visit` with each item `query` draws of the channels `wanted` within the window of
/// `view` (a sample, or a bucket when zoomed out): its channel, its time, and its low and
/// high physical value in the channel's own unit. NaN may come as either end, where `min`
/// and `max` drop it.
fn visit_drawn(
    recording: &Recording,
    view: &ViewState,
    query: &Query,
    wanted: impl Fn(ChannelId) -> bool,
    mut visit: impl FnMut(ChannelId, f64, f64, f64),
) {
    let time = view.time();
    for placed in &query.draw {
        let tile = &placed.tile;
        let key = tile.key();
        let grid = recording.grid(key.block.grid);
        let visible = samples_in(grid, &time);
        let start = placed.samples.start.max(visible.start);
        let end = placed.samples.end.min(visible.end);
        if start >= end {
            continue;
        }
        let first_sample = key.sample_range().start;
        let bucket = key.level.bucket_len();
        let items = (start - first_sample) / bucket..(end - first_sample).div_ceil(bucket);
        for (row, &channel) in key.block.channels(grid).iter().enumerate() {
            if !wanted(channel) {
                continue;
            }
            let (gain, offset) = recording.channel(channel).tile_scaling();
            let physical = |native: f64| native * gain + offset;
            for valid in tile.valid() {
                let lo = u64::from(valid.start).max(items.start);
                let hi = u64::from(valid.end).min(items.end);
                for item in lo..hi {
                    let (a, b) = extremes(tile, row, item as usize);
                    let (a, b) = (physical(a), physical(b));
                    // NaN drops out here: `min` and `max` return the other value.
                    let t = grid.time_of(first_sample + item * bucket);
                    visit(channel, t, a.min(b), a.max(b));
                }
            }
        }
    }
}

/// The low and high end of item `item` of row `row` in native units: a sample twice at
/// level 0, a bucket's minimum and maximum above.
fn extremes(tile: &Tile, row: usize, item: usize) -> (f64, f64) {
    let at = |index: usize| -> f64 {
        match tile.data() {
            TileData::I16(d) => f64::from(d[index]),
            TileData::I32(d) => f64::from(d[index]),
            TileData::F32(d) => f64::from(d[index]),
        }
    };
    let index = row * tile.len() + item;
    if tile.key().level == Level::RAW {
        let v = at(index);
        (v, v)
    } else {
        (at(2 * index), at(2 * index + 1))
    }
}

/// The value at quantile `q` (0 to 1) of `values`, nearest rank; reorders them.
fn quantile(values: &mut [f64], q: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let rank = ((values.len() - 1) as f64 * q).round() as usize;
    Some(*values.select_nth_unstable_by(rank, f64::total_cmp).1)
}
