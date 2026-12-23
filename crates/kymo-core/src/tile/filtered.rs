//! Filtered tiles, computed from the recording for a stretch of neighboring tiles at once, as
//! every stretch needs its filters' padding on both sides.

use std::ops::Range;
use std::sync::Arc;

use super::{
    ChannelBlock, LEVEL1_BUCKET, Level, SignalVersion, TILE_LEN, Tile, TileData, TileKey,
    valid_items,
};
use crate::filter::{Filter, Filtering, buffer, run_of};
use crate::sample::Sample;
use crate::{ChannelId, Grid, GridId, ReadError, Recording, SampleType, TileError};

/// The coarsest level filtered tiles are computed at from the recording.
pub const MAX_FILTERED_LEVEL: Level = Level(1);

/// The finest level a filtered signal's pyramid holds, above those.
pub const FIRST_FILTERED_LEVEL: Level = Level(MAX_FILTERED_LEVEL.0 + 1);

/// A channel and its row in the tiles.
pub(crate) type Row = (usize, ChannelId);

/// Channels filtered at once at most, as one vector.
pub(crate) const LANES: usize = 8;

/// Filtered samples handed on at once.
const BLOCK: usize = 1024;

/// The most memory filtering takes per sample and channel: the sample as read and as f64.
pub(crate) const BYTES_PER_SAMPLE: u64 = 12;

/// The tiles of `key`'s block and level at the time indices `times`, filtered as `filtering`
/// says, up to [`MAX_FILTERED_LEVEL`]: values in the grid's native unit as float32 (see
/// [`Filtering::tile_scaling`]), in the layout of raw tiles. Rows of channels that aren't
/// filtered hold no values: NaN at level 0, empty buckets above.
///
/// A run of samples is filtered on its own from gap to gap (and from break to break of a
/// segmented time base). Missing samples (NaN or infinite) stay missing. For the filter, a
/// straight line replaces up to half its padding of them; more end the run.
///
/// The tiles' values don't depend on the stretch they are computed in, but for what lies
/// beyond a filter's padding.
pub fn compute_filtered(
    recording: &Recording,
    filtering: &Filtering,
    key: TileKey,
    times: Range<u64>,
) -> Result<Vec<Tile>, TileError> {
    if key.version == SignalVersion::RAW {
        return Err(TileError::UnknownVersion(key));
    }
    if key.level > MAX_FILTERED_LEVEL {
        return Err(TileError::TooCoarse(key));
    }
    let grid = recording
        .grids()
        .get(key.block.grid.0 as usize)
        .filter(|g| key.block.index < ChannelBlock::count(g))
        .ok_or(TileError::UnknownBlock(key))?;
    let mut tiles: Vec<Out> = Vec::new();
    for time in times {
        let key = TileKey { time, ..key };
        let span = key.sample_range();
        if span.start >= grid.len() {
            return Err(TileError::PastEnd {
                key,
                len: grid.len(),
            });
        }
        tiles.push(Out::new(key, span.start..span.end.min(grid.len()), grid));
    }
    fill(recording, filtering, grid, key.block, &mut tiles)?;
    Ok(tiles.into_iter().map(|out| out.finish(grid)).collect())
}

/// A tile being filled.
struct Out {
    key: TileKey,
    samples: Range<u64>,
    /// Items per channel.
    len: usize,
    values: Vec<f32>,
}

impl Out {
    fn new(key: TileKey, samples: Range<u64>, grid: &Grid) -> Out {
        let len = (samples.end - samples.start).div_ceil(key.level.bucket_len()) as usize;
        let channels = key.block.channels(grid).len();
        let values = if key.level == Level::RAW {
            vec![f32::NAN; channels * len]
        } else {
            [f32::EMPTY_MIN, f32::EMPTY_MAX].repeat(channels * len)
        };
        Out {
            key,
            samples,
            len,
            values,
        }
    }

    /// Puts `values`, from sample `start` on, into row `row`, as far as they are in the tile;
    /// NaN is missing.
    fn put(&mut self, row: usize, start: u64, values: &[f32]) {
        let from = start.max(self.samples.start);
        let to = (start + values.len() as u64).min(self.samples.end);
        if from >= to {
            return;
        }
        let values = &values[(from - start) as usize..(to - start) as usize];
        let first = (from - self.samples.start) as usize;
        if self.key.level == Level::RAW {
            self.values[row * self.len + first..][..values.len()].copy_from_slice(values);
            return;
        }
        let bucket = LEVEL1_BUCKET as usize;
        let pairs = &mut self.values[row * self.len * 2..][..self.len * 2];
        let mut i = 0;
        while i < values.len() {
            let k = (first + i) / bucket;
            let end = ((k + 1) * bucket - first).min(values.len());
            let pair = &mut pairs[2 * k..][..2];
            (pair[0], pair[1]) = f32::min_max(&values[i..end], pair[0], pair[1]);
            i = end;
        }
    }

    fn finish(self, grid: &Grid) -> Tile {
        let first = self.key.time * TILE_LEN;
        let valid = valid_items(grid, self.key.level, first, self.len as u64);
        let channels = self.key.block.channels(grid).len() as u32;
        let data = TileData::F32(self.values.into_boxed_slice());
        Tile::new(self.key, channels, self.len as u32, data, valid)
    }
}

/// Filters every run in the stretch `tiles`, whose samples follow each other.
fn fill(
    recording: &Recording,
    filtering: &Filtering,
    grid: &Grid,
    block: ChannelBlock,
    tiles: &mut [Out],
) -> Result<(), ReadError> {
    let (Some(first), Some(last)) = (tiles.first(), tiles.last()) else {
        return Ok(());
    };
    let stretch = first.samples.start..last.samples.end;
    let mut scratch = Vec::new();
    for (filter, rows) in by_filter(filtering, block.channels(grid)) {
        for rows in rows.chunks(LANES) {
            filter_rows(
                recording,
                block.grid,
                filter,
                rows,
                &stretch,
                &mut scratch,
                |row, start, values| {
                    for tile in tiles.iter_mut() {
                        tile.put(row, start, values);
                    }
                },
            )?;
        }
    }
    Ok(())
}

/// The filtered ones of `channels`, whose positions are their rows, by filter: a few, one per
/// channel type.
pub(crate) fn by_filter<'a>(
    filtering: &'a Filtering,
    channels: &[ChannelId],
) -> Vec<(&'a Filter, Vec<Row>)> {
    let mut groups: Vec<(&Arc<Filter>, Vec<Row>)> = Vec::new();
    for (row, &id) in channels.iter().enumerate() {
        let Some(filter) = filtering.shared(id) else {
            continue;
        };
        match groups.iter_mut().find(|(f, _)| Arc::ptr_eq(f, filter)) {
            Some((_, rows)) => rows.push((row, id)),
            None => groups.push((filter, vec![(row, id)])),
        }
    }
    groups
        .into_iter()
        .map(|(filter, rows)| (&**filter, rows))
        .collect()
}

/// Filters the samples `stretch` of up to [`LANES`] channels of `grid`, whose rows are
/// `rows`, and hands them to `put` in parts without a gap: a row, the first sample, and
/// values, NaN where a sample is missing. Samples in gaps are left out.
///
/// This takes memory for the stretch and the filter's padding on both sides:
/// [`BYTES_PER_SAMPLE`] for each sample of each channel.
pub(crate) fn filter_rows(
    recording: &Recording,
    grid: GridId,
    filter: &Filter,
    rows: &[Row],
    stretch: &Range<u64>,
    scratch: &mut Vec<f32>,
    put: impl FnMut(usize, u64, &[f32]),
) -> Result<(), ReadError> {
    match recording.grid(grid).sample_type() {
        SampleType::I16 => {
            filter_rows_as::<i16>(recording, grid, filter, rows, stretch, scratch, put)
        }
        SampleType::I32 => {
            filter_rows_as::<i32>(recording, grid, filter, rows, stretch, scratch, put)
        }
        SampleType::F32 => {
            filter_rows_as::<f32>(recording, grid, filter, rows, stretch, scratch, put)
        }
    }
}

fn filter_rows_as<T: Sample>(
    recording: &Recording,
    id: GridId,
    filter: &Filter,
    rows: &[Row],
    stretch: &Range<u64>,
    scratch: &mut Vec<f32>,
    mut put: impl FnMut(usize, u64, &[f32]),
) -> Result<(), ReadError> {
    let grid = recording.grid(id);
    for present in grid.present_in(stretch.clone()) {
        let mut at = present.start;
        while at < present.end {
            let Some(run) = run_of(grid, at) else {
                return Ok(());
            };
            let span = at..present.end.min(run.end);
            Part::<T>::read(recording, id, filter, &run, &span, rows)?
                .filter(rows, scratch, &mut put);
            at = span.end;
        }
    }
    Ok(())
}

/// The samples of up to [`LANES`] channels that a span of a run is filtered from.
struct Part<'a, T> {
    filter: &'a Filter,
    span: Range<u64>,
    /// The span and the filter's padding, within the run.
    context: Range<u64>,
    /// Whether the run ends at the context's ends.
    ends: [bool; 2],
    /// What was read: the context, and for floats enough around it to tell how long each
    /// stretch of missing samples in it is.
    read: Range<u64>,
    samples: Vec<T>,
}

impl<'a, T: Sample> Part<'a, T> {
    fn read(
        recording: &Recording,
        grid: GridId,
        filter: &'a Filter,
        run: &Range<u64>,
        span: &Range<u64>,
        rows: &[Row],
    ) -> Result<Part<'a, T>, ReadError> {
        let local = span.start - run.start..span.end - run.start;
        let context = filter.context(run.end - run.start, &local);
        let context = run.start + context.start..run.start + context.end;
        let around = match T::TYPE {
            SampleType::F32 => longest_bridge(filter) + 1,
            SampleType::I16 | SampleType::I32 => 0,
        };
        let read = context.start.saturating_sub(around).max(run.start)
            ..context.end.saturating_add(around).min(run.end);
        let ids: Vec<ChannelId> = rows.iter().map(|&(_, id)| id).collect();
        let len = ids.len() * (read.end - read.start) as usize;
        let mut samples = buffer(len);
        samples.resize(len, T::default());
        recording.read_native(grid, &ids, read.clone(), T::as_samples_mut(&mut samples))?;
        Ok(Part {
            filter,
            span: span.clone(),
            ends: [context.start == run.start, context.end == run.end],
            context,
            read,
            samples,
        })
    }

    /// Filters the span and hands it to `put`: a row, the first sample, and values.
    fn filter(
        &self,
        rows: &[Row],
        scratch: &mut Vec<f32>,
        mut put: impl FnMut(usize, u64, &[f32]),
    ) {
        let n = (self.read.end - self.read.start) as usize;
        let complete = |k: &usize| {
            T::TYPE != SampleType::F32
                || self.samples[k * n..][..n]
                    .iter()
                    .all(|x| x.to_f64().is_finite())
        };
        let (together, alone): (Vec<usize>, Vec<usize>) = (0..rows.len()).partition(complete);
        match together.len() {
            0 => {}
            1 => self.filter_together::<1>(&together, rows, scratch, &mut put),
            2 => self.filter_together::<2>(&together, rows, scratch, &mut put),
            3..=4 => self.filter_together::<4>(&together, rows, scratch, &mut put),
            _ => self.filter_together::<LANES>(&together, rows, scratch, &mut put),
        }
        for k in alone {
            self.filter_with_missing(&self.samples[k * n..][..n], scratch, |start, values| {
                put(rows[k].0, start, values);
            });
        }
    }

    /// Filters the span of the channels `together` (up to `L` positions in `rows`), which
    /// miss no sample, as one vector.
    fn filter_together<const L: usize>(
        &self,
        together: &[usize],
        rows: &[Row],
        scratch: &mut Vec<f32>,
        put: &mut impl FnMut(usize, u64, &[f32]),
    ) {
        let n = (self.read.end - self.read.start) as usize;
        let first = (self.context.start - self.read.start) as usize;
        let out = self.filter.filter::<L>(
            (self.context.end - self.context.start) as usize,
            |i| {
                let mut lanes = [0.0; L];
                for (lane, k) in lanes.iter_mut().zip(together) {
                    *lane = self.samples[k * n + first + i].to_f64();
                }
                lanes
            },
            self.ends,
            local(&self.span, self.context.start),
        );
        // In blocks that fit the processor's caches, not channel by channel over all of it.
        let mut start = self.span.start;
        for block in out.chunks(BLOCK) {
            for (lane, &k) in together.iter().enumerate() {
                scratch.clear();
                scratch.extend(block.iter().map(|v| v[lane] as f32));
                put(rows[k].0, start, scratch);
            }
            start += block.len() as u64;
        }
    }

    /// Filters the span of one channel, `samples` being what was read of it, some missing.
    fn filter_with_missing(
        &self,
        samples: &[T],
        scratch: &mut Vec<f32>,
        mut put: impl FnMut(u64, &[f32]),
    ) {
        let mut x: Vec<f64> = samples.iter().map(|x| x.to_f64()).collect();
        for part in bridge(&mut x, longest_bridge(self.filter) as usize) {
            let part = self.read.start + part.start as u64..self.read.start + part.end as u64;
            let from = part.start.max(self.context.start)..part.end.min(self.context.end);
            let keep = part.start.max(self.span.start)..part.end.min(self.span.end);
            if keep.is_empty() {
                continue;
            }
            // A part that starts or ends inside the context does so at missing samples or at
            // the run's end.
            let ends = [
                part.start >= self.context.start && (part.start > self.read.start || self.ends[0]),
                part.end <= self.context.end && (part.end < self.read.end || self.ends[1]),
            ];
            let first = (from.start - self.read.start) as usize;
            let n = (from.end - from.start) as usize;
            let out =
                self.filter
                    .filter::<1>(n, |i| [x[first + i]], ends, local(&keep, from.start));
            let original = &samples[(keep.start - self.read.start) as usize..];
            scratch.clear();
            scratch.extend(out.iter().zip(original).map(|(&[y], x)| {
                if x.to_f64().is_finite() {
                    y as f32
                } else {
                    f32::NAN
                }
            }));
            put(keep.start, scratch);
        }
    }
}

fn local(range: &Range<u64>, start: u64) -> Range<usize> {
    (range.start - start) as usize..(range.end - start) as usize
}

/// The most missing samples in a row that a straight line replaces.
fn longest_bridge(filter: &Filter) -> u64 {
    filter.padding() / 2
}

/// Replaces up to `longest` missing samples in a row by a straight line between their
/// neighbors, and returns the parts of `x` between longer ones, all of whose samples are
/// finite then. Missing samples at either end are never replaced.
fn bridge(x: &mut [f64], longest: usize) -> Vec<Range<usize>> {
    let mut parts: Vec<Range<usize>> = Vec::new();
    let mut i = 0;
    while i < x.len() {
        if !x[i].is_finite() {
            i += 1;
            continue;
        }
        let start = i;
        while i < x.len() && x[i].is_finite() {
            i += 1;
        }
        match parts.last_mut() {
            Some(last) if start - last.end <= longest => {
                let (a, b) = (x[last.end - 1], x[start]);
                let steps = (start - last.end + 1) as f64;
                for (k, v) in x[last.end..start].iter_mut().enumerate() {
                    *v = a + (b - a) * (k + 1) as f64 / steps;
                }
                last.end = i;
            }
            _ => parts.push(start..i),
        }
    }
    parts
}
