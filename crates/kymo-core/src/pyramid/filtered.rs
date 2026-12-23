//! Building the pyramid of a filtered signal, a chunk of samples at a time.

use std::ops::Range;
use std::sync::{Arc, Mutex};

use super::build::Envelopes;
use super::{MemStorage, Pyramid, PyramidStorage};
use crate::filter::Filtering;
use crate::sample::Sample;
use crate::tile::{
    BYTES_PER_SAMPLE, FIRST_FILTERED_LEVEL, LANES, Row, SignalVersion, TILE_LEN, by_filter,
    filter_rows, max_level,
};
use crate::{Grid, GridId, ReadError, Recording, lock};

/// Memory for the samples being filtered, on all threads together. A cutoff so low that one
/// channel needs more takes what it needs.
const MEMORY: u64 = 96 << 20;
/// The most values (all channels) per step, so progress and canceling don't wait long.
const MAX_CHUNK_VALUES: u64 = 1 << 26;
/// Upper bound on the threads a build uses by default.
const MAX_THREADS: usize = 8;

/// Builds the pyramid of a filtered signal of one grid: the minimum and maximum of all its
/// filtered samples per bucket, from [`FIRST_FILTERED_LEVEL`] on.
///
/// Each [`step`](Self::step) filters one chunk of every filtered channel, up to eight
/// channels per thread at once, each with its filter's padding around the chunk. A chunk is
/// at least two paddings long, so at most half of what is computed is padding; how many
/// channels are filtered at the same time follows from that, to stay within a fixed amount
/// of memory. Rows of channels that aren't filtered hold empty buckets.
pub struct FilteredBuilder<'a> {
    recording: &'a Recording,
    grid: GridId,
    version: SignalVersion,
    /// Channels filtered as one, by filter.
    jobs: Vec<Job>,
    filtering: Arc<Filtering>,
    len: u64,
    plan: Plan,
    max_threads: usize,
    /// Set by [`with_chunk_len`](Self::with_chunk_len).
    chunk_len: Option<u64>,
    done: u64,
    storage: Arc<dyn PyramidStorage>,
    envelopes: Envelopes<f32>,
    /// The chunk's (min, max) pairs at the first level, channel-major.
    pairs: Vec<f32>,
}

impl std::fmt::Debug for FilteredBuilder<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FilteredBuilder")
            .field("grid", &self.grid)
            .field("version", &self.version)
            .field("len", &self.len)
            .field("plan", &self.plan)
            .field("done", &self.done)
            .finish_non_exhaustive()
    }
}

/// Channels of one filter and their rows.
type Job = Vec<Row>;

/// How a grid's samples are split up.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Plan {
    /// Samples per step, whole buckets of the first level.
    chunk_len: u64,
    threads: usize,
    /// Channels per thread at once.
    lanes: usize,
}

impl Plan {
    /// For `channels` filtered channels with a padding of at most `padding` samples, on up to
    /// `threads` threads.
    fn new(channels: usize, padding: u64, threads: usize) -> Plan {
        let bucket = FIRST_FILTERED_LEVEL.bucket_len();
        let channels = channels.max(1);
        let threads = threads.clamp(1, channels.div_ceil(LANES));
        // The samples a thread can hold per channel; a longer chunk repeats less padding.
        let room = MEMORY / (BYTES_PER_SAMPLE * (threads * LANES) as u64);
        let most = (MAX_CHUNK_VALUES / channels as u64).max(bucket);
        let (chunk_len, threads, lanes) = if room >= 4 * padding + bucket {
            let least = (2 * padding).max(bucket);
            ((room - 2 * padding).min(most).max(least), threads, LANES)
        } else {
            let at_once = MEMORY / (BYTES_PER_SAMPLE * 4 * padding);
            let threads = (at_once / LANES as u64).clamp(1, threads as u64) as usize;
            // As many as one of the filter's vectors holds.
            let lanes = [8, 4, 2].into_iter().find(|&l| l <= at_once);
            (2 * padding, threads, lanes.unwrap_or(1) as usize)
        };
        Plan {
            chunk_len: chunk_len.next_multiple_of(bucket),
            threads,
            lanes,
        }
    }
}

impl<'a> FilteredBuilder<'a> {
    /// A builder that keeps the pyramid of `grid`, filtered as `filtering` says, in memory;
    /// its tiles get the version `version`. `filtering` must be made for `recording`.
    pub fn new(
        recording: &'a Recording,
        grid: GridId,
        filtering: Arc<Filtering>,
        version: SignalVersion,
    ) -> Result<Self, ReadError> {
        let g = recording
            .grids()
            .get(grid.0 as usize)
            .ok_or(ReadError::UnknownGrid(grid))?;
        let threads = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(MAX_THREADS);
        let mut builder = FilteredBuilder {
            recording,
            grid,
            version,
            jobs: Vec::new(),
            filtering,
            len: g.len(),
            plan: Plan::new(1, 0, 1),
            max_threads: threads,
            chunk_len: None,
            done: 0,
            storage: Arc::new(MemStorage::new()),
            envelopes: Envelopes::new(g.channels().len(), g.len(), FIRST_FILTERED_LEVEL),
            pairs: Vec::new(),
        };
        builder.plan();
        Ok(builder)
    }

    /// Whether a filtered signal has a pyramid for `grid`: if it filters any channel, and the
    /// grid is long enough for the first level.
    pub(crate) fn needed(grid: &Grid, filtering: &Filtering) -> bool {
        max_level(grid.len()) >= FIRST_FILTERED_LEVEL
            && grid
                .channels()
                .iter()
                .any(|&c| filtering.filter(c).is_some())
    }

    fn plan(&mut self) {
        let channels = self.recording.grid(self.grid).channels();
        let groups = by_filter(&self.filtering, channels);
        let filtered = groups.iter().map(|(_, rows)| rows.len()).sum();
        let padding = self.filtering.padding(channels);
        self.plan = Plan::new(filtered, padding, self.max_threads);
        if let Some(len) = self.chunk_len {
            self.plan.chunk_len = len;
        }
        self.jobs = groups
            .iter()
            .flat_map(|(_, rows)| rows.chunks(self.plan.lanes).map(<[Row]>::to_vec))
            .collect();
    }

    /// Writes into `storage` instead of memory. Call before the first step.
    pub(crate) fn with_storage(mut self, storage: Arc<dyn PyramidStorage>) -> Self {
        self.storage = storage;
        self
    }

    /// Filters `samples` samples per step, rounded up to whole buckets.
    pub fn with_chunk_len(mut self, samples: u64) -> Self {
        let bucket = FIRST_FILTERED_LEVEL.bucket_len();
        self.chunk_len = Some(samples.max(1).next_multiple_of(bucket));
        self.plan();
        self
    }

    /// Filters on up to `threads` threads (at least 1), fewer where memory asks for it. The
    /// default is the number of CPUs, up to 8.
    pub fn with_threads(mut self, threads: usize) -> Self {
        self.max_threads = threads.max(1);
        self.plan();
        self
    }

    /// Samples of the grid.
    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Samples processed so far; everything is stored once this reaches [`len`](Self::len).
    pub fn done(&self) -> u64 {
        self.done
    }

    /// Processes the next chunk. Returns whether the build is complete. Once `canceled`
    /// returns true, it returns early without having done the chunk.
    pub fn step(&mut self, canceled: &(dyn Fn() -> bool + Sync)) -> Result<bool, ReadError> {
        if self.done >= self.len {
            return Ok(true);
        }
        let chunk = self.done..self.done.saturating_add(self.plan.chunk_len).min(self.len);
        if !self.filter(&chunk, canceled)? {
            return Ok(false);
        }
        self.store(&chunk);
        self.done = chunk.end;
        self.storage.publish(self.done);
        Ok(self.done >= self.len)
    }

    /// Folds the filtered samples of `chunk` into `pairs`; false if canceled.
    fn filter(
        &mut self,
        chunk: &Range<u64>,
        canceled: &(dyn Fn() -> bool + Sync),
    ) -> Result<bool, ReadError> {
        let (recording, grid, filtering) = (self.recording, self.grid, &*self.filtering);
        let bucket = FIRST_FILTERED_LEVEL.bucket_len();
        let buckets = (chunk.end - chunk.start).div_ceil(bucket) as usize;
        let channels = recording.grid(grid).channels().len();
        self.pairs.clear();
        self.pairs.resize(channels * buckets * 2, f32::EMPTY_MIN);
        for pair in self.pairs.as_chunks_mut::<2>().0 {
            pair[1] = f32::EMPTY_MAX;
        }
        let mut rows: Vec<Option<&mut [f32]>> =
            self.pairs.chunks_mut(buckets * 2).map(Some).collect();
        // Each job with the pairs of its rows.
        let jobs: Vec<(&Job, Vec<&mut [f32]>)> = self
            .jobs
            .iter()
            .map(|job| (job, job.iter().filter_map(|r| rows[r.0].take()).collect()))
            .collect();
        let jobs = Mutex::new(jobs.into_iter());
        let next_chunk = chunk.end..chunk.end.saturating_add(self.plan.chunk_len);

        let work = || -> Result<bool, ReadError> {
            let mut scratch = Vec::new();
            loop {
                if canceled() {
                    return Ok(false);
                }
                let Some((job, mut pairs)) = lock(&jobs).next() else {
                    return Ok(true);
                };
                let Some(filter) = job.first().and_then(|&(_, id)| filtering.filter(id)) else {
                    continue;
                };
                // Rows by position in the job, as its pairs are.
                let rows: Vec<Row> = job.iter().map(|r| r.1).enumerate().collect();
                let put = |row: usize, start: u64, values: &[f32]| {
                    fold(pairs[row], start - chunk.start, values, bucket);
                };
                filter_rows(recording, grid, filter, &rows, chunk, &mut scratch, put)?;
            }
        };
        std::thread::scope(|scope| {
            scope.spawn(|| recording.prefetch(grid, next_chunk));
            let others: Vec<_> = (1..self.plan.threads).map(|_| scope.spawn(work)).collect();
            let mut result = work();
            for other in others {
                let other = other
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
                result = result.and_then(|done| Ok(done && other?));
            }
            result
        })
    }

    /// Moves the chunk's pairs into the first level's tiles, and stores those it completes and
    /// the levels above.
    fn store(&mut self, chunk: &Range<u64>) {
        let bucket = FIRST_FILTERED_LEVEL.bucket_len();
        let buckets = chunk.start / bucket..chunk.end.div_ceil(bucket);
        let n = (buckets.end - buckets.start) as usize;
        let mut at = buckets.start;
        while at < buckets.end {
            let Some(tile) = self.envelopes.lowest() else {
                return;
            };
            let tile_end = (tile.time + 1) * TILE_LEN;
            let end = tile_end.min(buckets.end);
            let from = (at - buckets.start) as usize * 2..(end - buckets.start) as usize * 2;
            let to = (at % TILE_LEN) as usize * 2;
            let rows = tile.pairs.as_chunks_mut::<{ TILE_LEN as usize * 2 }>().0;
            for (tile, new) in rows.iter_mut().zip(self.pairs.chunks_exact(n * 2)) {
                tile[to..to + from.len()].copy_from_slice(&new[from.clone()]);
            }
            if end == tile_end || chunk.end == self.len {
                self.envelopes.finish_tile(&*self.storage);
            }
            at = end;
        }
    }

    /// The pyramid being built: readable now, its tiles appear as the build passes them.
    pub fn pyramid(&self) -> Pyramid {
        let grid = self.recording.grid(self.grid).clone();
        Pyramid::filtered(self.grid, grid, self.version, Arc::clone(&self.storage))
    }

    /// Runs the remaining steps and returns the pyramid.
    pub fn finish(mut self) -> Result<Pyramid, ReadError> {
        while !self.step(&|| false)? {}
        Ok(self.pyramid())
    }
}

/// Folds `values`, from sample `start` of the chunk on, into its buckets of `bucket` samples.
fn fold(pairs: &mut [f32], start: u64, values: &[f32], bucket: u64) {
    let (start, bucket) = (start as usize, bucket as usize);
    let mut i = 0;
    while i < values.len() {
        let k = (start + i) / bucket;
        let end = ((k + 1) * bucket - start).min(values.len());
        let pair = &mut pairs[2 * k..][..2];
        (pair[0], pair[1]) = f32::min_max(&values[i..end], pair[0], pair[1]);
        i = end;
    }
}
