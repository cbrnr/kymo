//! The tile service: computes the tiles a view asks for on a few worker threads, while the
//! pyramid builds in the background.
//!
//! The UI thread submits keys and reads the cache; it never waits for a tile. Workers
//! decode level-0 tiles from the recording and read higher levels from the pyramid. A
//! pyramid tile the build hasn't reached stays queued in its place until the build's
//! watermark passes it.
//!
//! Filtered signals ([`TileService::filtered`]) have tiles of their own. Workers filter the
//! finest levels from the recording, neighboring tiles in one go; coarser ones come from the
//! signal's overview ([`TileService::build_overview`]), pyramids of its own that are built
//! after the recording's, and wait for it as raw ones wait for theirs.
//!
//! Workers also compute window means for the viewer's baselines: one at a time, newest request first,
//! each once the block sums cover enough of its window (see
//! [`ServiceOptions::mean_decode_limit`]).

use std::collections::{HashMap, HashSet};
use std::io;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use crate::filter::Filtering;
use crate::pyramid::{
    FilteredBuilder, MemStorage, Pyramid, PyramidBuilder, PyramidStorage, Sidecar, SidecarError,
};
use crate::tile::{
    ChannelBlock, DEFAULT_BUDGET, Level, MAX_FILTERED_LEVEL, SignalVersion, TILE_LEN, Tile,
    TileCache, TileKey, compute_filtered, compute_raw,
};
use crate::{ChannelId, GridId, Recording, TileError, lock};

/// Where the pyramid is kept.
#[derive(Clone, Debug)]
pub enum PyramidStore {
    /// A sidecar file in `dir`, found by the recording's source files and reused when
    /// complete (see [`Sidecar`]); in memory if there can't be one (see
    /// [`TileService::sidecar_error`]).
    Sidecar { dir: PathBuf },
    /// In memory, about a twelfth of the recording's samples: with the disk cache off,
    /// without a cache directory or one that can't be written, and for tests and recordings without a file.
    Memory,
}

/// How a [`TileService`] runs.
#[derive(Clone, Debug)]
pub struct ServiceOptions {
    /// Worker threads computing tiles (at least 1).
    pub workers: usize,
    /// Byte budget of the tile cache.
    pub cache_budget: usize,
    pub pyramids: PyramidStore,
    /// Threads per build step (at least 1).
    pub build_threads: usize,
    /// Samples per build step; `None` for the builder's default.
    pub build_chunk_len: Option<u64>,
    /// Most samples a window mean may decode from the file, per channel. Means that would
    /// decode more (the build hasn't summed their blocks yet) wait for the build.
    pub mean_decode_limit: u64,
}

/// Default [`ServiceOptions::mean_decode_limit`]: 64 blocks, about 2 min at 2 kHz.
pub const DEFAULT_MEAN_DECODE_LIMIT: u64 = 64 * TILE_LEN;

/// Samples per channel from which filtering a stretch of tiles takes so much memory (64 MB
/// or more) that only one worker does so at a time: with a cutoff far below 1 Hz.
const HEAVY_STRETCH: u64 = 1 << 20;

impl ServiceOptions {
    /// Defaults: one worker per CPU up to 4, the default cache budget, half the CPUs for
    /// the build (so tile work stays responsive), the builder's own step size, and
    /// [`DEFAULT_MEAN_DECODE_LIMIT`].
    pub fn new(pyramids: PyramidStore) -> Self {
        let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
        ServiceOptions {
            workers: cpus.min(4),
            cache_budget: DEFAULT_BUDGET,
            pyramids,
            build_threads: (cpus / 2).max(1),
            build_chunk_len: None,
            mean_decode_limit: DEFAULT_MEAN_DECODE_LIMIT,
        }
    }
}

/// A tile service could not start.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ServiceError {
    #[error("cannot start a thread: {0}")]
    Thread(#[source] io::Error),
}

/// How far the pyramid build has got.
#[derive(Clone, Debug)]
pub struct BuildProgress {
    /// Samples built so far, summed over all grids.
    pub done: u64,
    /// Samples of all grids.
    pub total: u64,
    /// Whether every grid is built (and a sidecar is in place for the next open).
    pub complete: bool,
    /// Why the build stopped early; pyramid tiles past the watermark then fail.
    pub error: Option<Arc<SidecarError>>,
}

impl BuildProgress {
    /// Share of the samples built, from 0 to 1 (1 for an empty recording).
    pub fn fraction(&self) -> f64 {
        if self.total == 0 {
            1.0
        } else {
            self.done as f64 / self.total as f64
        }
    }
}

/// The overview of a filtered signal, as far as it is built: the levels too coarse to be
/// filtered when they are looked at.
#[derive(Clone, Debug)]
pub struct FilteredOverview {
    pub version: SignalVersion,
    /// Its build. Nothing is done while the recording's own pyramids are built, which go first.
    pub progress: BuildProgress,
    /// Its sidecar's file, if it lives in one: a temporary name while it builds.
    pub sidecar_path: Option<PathBuf>,
    /// Why it is in memory although a sidecar was asked for.
    pub sidecar_error: Option<Arc<SidecarError>>,
}

/// A channel's mean over a window of its grid, in physical units.
#[derive(Clone, Debug, PartialEq)]
pub struct Mean {
    pub range: Range<u64>,
    pub value: f64,
}

/// Owns a recording's tile cache and pyramid, the pyramid's background build, and the
/// workers that fill the cache.
///
/// Dropping it stops the workers after their current tile and the build after its current
/// step, and joins every thread. An unfinished sidecar is deleted then.
pub struct TileService {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
}

impl std::fmt::Debug for TileService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TileService")
            .field("threads", &self.threads.len())
            .field("progress", &self.progress())
            .finish_non_exhaustive()
    }
}

struct Shared {
    recording: Arc<Recording>,
    cache: TileCache,
    /// One per grid.
    pyramids: Vec<Pyramid>,
    sidecar: Option<Sidecar>,
    /// Why there is no sidecar, if one was asked for.
    sidecar_error: Option<SidecarError>,
    queue: Mutex<Queue>,
    /// Signalled when keys are queued, the build progresses, or the service stops.
    work: Condvar,
    build: Mutex<BuildEnd>,
    stop: AtomicBool,
    notify: Box<dyn Fn() + Send + Sync>,
    mean_decode_limit: u64,
    /// The last mean computed per channel that had a value.
    means: Mutex<HashMap<ChannelId, Mean>>,
    /// The filtered signals asked for so far; the first is version 1.
    filtered: Mutex<Vec<Arc<Filtering>>>,
    /// Where the pyramids of filtered signals go.
    store: PyramidStore,
    overview: Mutex<Overview>,
    /// Signalled when another overview is asked for, or the service stops.
    overview_work: Condvar,
}

/// The overview of a filtered signal. Locked after the queue where both are.
#[derive(Default)]
struct Overview {
    /// The signal it is asked for.
    wanted: Option<SignalVersion>,
    /// The one there is, finished or being built: `wanted`'s, or one before it until the
    /// build thread turns to `wanted`.
    current: Option<Arc<FilteredPyramids>>,
}

/// The pyramids of a filtered signal.
struct FilteredPyramids {
    version: SignalVersion,
    /// One per grid, empty forever where the signal has none.
    pyramids: Vec<Pyramid>,
    /// The grids that have one.
    needed: Vec<bool>,
    sidecar: Option<Sidecar>,
    sidecar_error: Option<Arc<SidecarError>>,
    end: Mutex<BuildEnd>,
}

/// What a worker can do for a filtered tile that comes from a pyramid.
enum Coarse {
    /// Nothing yet.
    Wait,
    /// Take it from these pyramids; if it isn't there, it never will be.
    Take(Arc<FilteredPyramids>),
}

#[derive(Default)]
struct Queue {
    generation: u64,
    /// Keys to compute, most urgent first.
    pending: Vec<TileKey>,
    /// The keys in `pending`.
    queued: HashSet<TileKey>,
    /// Keys a worker is computing.
    running: HashSet<TileKey>,
    failed: HashMap<TileKey, Arc<TileError>>,
    /// Means of the newest request still to compute, in its order.
    means: Vec<(ChannelId, Range<u64>)>,
    /// Whether a worker is filtering a stretch of [`HEAVY_STRETCH`] samples or more.
    heavy_running: bool,
    /// The mean a worker is computing.
    mean_running: Option<(ChannelId, Range<u64>)>,
    /// The window of each channel's last computed mean, whatever came of it.
    mean_done: HashMap<ChannelId, Range<u64>>,
    /// The pyramids won't grow any more, so a pyramid key is ready or never will be.
    build_ended: bool,
    shutdown: bool,
}

#[derive(Default)]
struct BuildEnd {
    complete: bool,
    error: Option<Arc<SidecarError>>,
}

impl TileService {
    /// Starts the workers and the pyramid build for `recording`. `notify` runs on a worker
    /// or build thread after each tile is cached or fails, and after each build step; a
    /// viewer passes its repaint request.
    ///
    /// If the sidecar asked for can't be opened or created (a full disk, a directory that
    /// can't be written), the pyramids are kept in memory: the recording is still usable.
    pub fn new(
        recording: Arc<Recording>,
        options: ServiceOptions,
        notify: impl Fn() + Send + Sync + 'static,
    ) -> Result<TileService, ServiceError> {
        let grids = (0..recording.grids().len()).map(|g| GridId(g as u32));
        let (sidecar, sidecar_error) = match &options.pyramids {
            PyramidStore::Sidecar { dir } => match Sidecar::open_or_create(dir, &recording) {
                Ok(sidecar) => (Some(sidecar), None),
                Err(error) => (None, Some(error)),
            },
            PyramidStore::Memory => (None, None),
        };
        let (pyramids, storages) = match &sidecar {
            Some(sidecar) => (grids.filter_map(|g| sidecar.pyramid(g)).collect(), None),
            None => {
                let mut pyramids = Vec::new();
                let mut storages = Vec::new();
                for g in grids {
                    let storage: Arc<dyn PyramidStorage> = Arc::new(MemStorage::new());
                    let grid = recording.grid(g).clone();
                    pyramids.push(Pyramid::new(g, grid, Arc::clone(&storage)));
                    storages.push(storage);
                }
                (pyramids, Some(storages))
            }
        };
        // A complete sidecar has nothing left to build: complete from the start, not once
        // the build thread gets to it.
        let built = sidecar.as_ref().is_some_and(Sidecar::is_complete);
        let shared = Arc::new(Shared {
            cache: TileCache::new(options.cache_budget),
            recording,
            pyramids,
            sidecar,
            sidecar_error,
            queue: Mutex::new(Queue {
                build_ended: built,
                ..Queue::default()
            }),
            work: Condvar::new(),
            build: Mutex::new(BuildEnd {
                complete: built,
                error: None,
            }),
            stop: AtomicBool::new(false),
            notify: Box::new(notify),
            mean_decode_limit: options.mean_decode_limit,
            means: Mutex::default(),
            filtered: Mutex::default(),
            store: options.pyramids,
            overview: Mutex::default(),
            overview_work: Condvar::new(),
        });

        // Dropped on an error below, which stops the threads started so far.
        let mut service = TileService {
            shared,
            threads: Vec::new(),
        };
        let spawn = |name: String, f: Box<dyn FnOnce() + Send>| {
            std::thread::Builder::new()
                .name(name)
                .spawn(f)
                .map_err(ServiceError::Thread)
        };
        let shared = Arc::clone(&service.shared);
        let build = BuildOptions {
            storages,
            threads: options.build_threads,
            chunk_len: options.build_chunk_len,
        };
        service.threads.push(spawn(
            "kymo-build".into(),
            Box::new(move || {
                let (threads, chunk_len) = (build.threads, build.chunk_len);
                shared.run_build(build);
                shared.run_overviews(threads, chunk_len);
            }),
        )?);
        for i in 0..options.workers.max(1) {
            let shared = Arc::clone(&service.shared);
            service.threads.push(spawn(
                format!("kymo-tile-{i}"),
                Box::new(move || shared.run_worker()),
            )?);
        }
        Ok(service)
    }

    /// Queues `keys` for the workers, most urgent first.
    ///
    /// A newer `generation` than the last replaces the queue, so queued keys it doesn't
    /// contain are dropped; the same generation adds its keys behind the queued ones; an
    /// older one is ignored. Keys already cached, being computed, queued or failed are
    /// skipped, so no key is ever computed twice at once.
    pub fn submit(&self, generation: u64, keys: impl IntoIterator<Item = TileKey>) {
        let shared = &*self.shared;
        let mut queue = shared.lock_queue();
        if generation < queue.generation {
            return;
        }
        if generation > queue.generation {
            queue.generation = generation;
            queue.pending.clear();
            queue.queued.clear();
        }
        for key in keys {
            let Queue {
                queued,
                running,
                failed,
                pending,
                ..
            } = &mut *queue;
            if queued.contains(&key)
                || running.contains(&key)
                || failed.contains_key(&key)
                || shared.cache.contains(&key)
            {
                continue;
            }
            queued.insert(key);
            pending.push(key);
        }
        drop(queue);
        shared.work.notify_all();
    }

    /// Asks for the mean of each channel over its window (samples of the channel's grid),
    /// in order. Replaces the previous request: its means not started yet are dropped.
    /// Windows whose mean is the channel's last computed one (or is being computed) are
    /// skipped.
    pub fn request_means(&self, windows: impl IntoIterator<Item = (ChannelId, Range<u64>)>) {
        let mut queue = self.shared.lock_queue();
        let Queue {
            means,
            mean_running,
            mean_done,
            ..
        } = &mut *queue;
        means.clear();
        for (channel, range) in windows {
            // One that is running will replace the one computed before.
            let last = match mean_running {
                Some((c, r)) if *c == channel => Some(&*r),
                _ => mean_done.get(&channel),
            };
            if last != Some(&range) {
                means.push((channel, range));
            }
        }
        drop(queue);
        self.shared.work.notify_all();
    }

    /// Whether the mean of each of `windows` was computed, whatever came of it (a window in
    /// a gap has no value and leaves [`TileService::mean`] as it was).
    pub fn means_done(&self, windows: &[(ChannelId, Range<u64>)]) -> bool {
        let queue = self.shared.lock_queue();
        windows
            .iter()
            .all(|(channel, range)| queue.mean_done.get(channel) == Some(range))
    }

    /// The last mean computed for `channel` that had a value: a window entirely in a gap,
    /// or one that could not be read, leaves the one before.
    pub fn mean(&self, channel: ChannelId) -> Option<Mean> {
        lock(&self.shared.means).get(&channel).cloned()
    }

    /// The version of the signal `filtering` gives, for the keys of its tiles: the same for an
    /// equal one, and [`SignalVersion::RAW`] if it filters no channel. `filtering` must be
    /// made for this service's recording.
    pub fn filtered(&self, filtering: Filtering) -> SignalVersion {
        if filtering.is_empty() {
            return SignalVersion::RAW;
        }
        let mut all = lock(&self.shared.filtered);
        let index = all
            .iter()
            .position(|f| **f == filtering)
            .unwrap_or_else(|| {
                all.push(Arc::new(filtering));
                all.len() - 1
            });
        SignalVersion(index as u32 + 1)
    }

    /// What makes the signal `version`; `None` for the recording as stored.
    pub fn filtering(&self, version: SignalVersion) -> Option<Arc<Filtering>> {
        self.shared.filtering(version)
    }

    /// Asks for the overview of the filtered signal `version`, which tiles above
    /// [`MAX_FILTERED_LEVEL`] wait for: once the recording's own pyramids are built, it is
    /// opened from its sidecar or built. There is one at a time: another version cancels an
    /// unfinished build and replaces a finished overview, whose sidecar stays for later.
    /// `None` cancels an unfinished build but keeps a finished overview.
    pub fn build_overview(&self, version: Option<SignalVersion>) {
        let version = version.filter(|&v| self.shared.filtering(v).is_some());
        lock(&self.shared.overview).wanted = version;
        self.shared.overview_work.notify_all();
    }

    /// The overview asked for last (see [`build_overview`](Self::build_overview)), or the
    /// finished one kept.
    pub fn overview(&self) -> Option<FilteredOverview> {
        let (wanted, current) = {
            let overview = lock(&self.shared.overview);
            (overview.wanted, overview.current.clone())
        };
        match (wanted, current) {
            (Some(version), Some(current)) if current.version != version => {
                Some(self.shared.waiting(version))
            }
            (Some(version), None) => Some(self.shared.waiting(version)),
            (Some(_), Some(current)) => Some(self.shared.overview_of(&current)),
            (None, current) => current
                .map(|current| self.shared.overview_of(&current))
                .filter(|overview| overview.progress.complete),
        }
    }

    pub fn recording(&self) -> &Arc<Recording> {
        &self.shared.recording
    }

    /// The cache the workers fill; [`crate::tile::query`] reads it.
    pub fn cache(&self) -> &TileCache {
        &self.shared.cache
    }

    /// The sidecar's file, if the pyramids live in one: a temporary name while it builds.
    pub fn sidecar_path(&self) -> Option<std::path::PathBuf> {
        self.shared.sidecar.as_ref().map(Sidecar::path)
    }

    /// Why the pyramids are in memory although a sidecar was asked for.
    pub fn sidecar_error(&self) -> Option<&SidecarError> {
        self.shared.sidecar_error.as_ref()
    }

    /// The pyramid of `grid`, readable while it builds.
    pub fn pyramid(&self, grid: GridId) -> Option<&Pyramid> {
        self.shared.pyramids.get(grid.0 as usize)
    }

    /// The pyramids of the filtered signal `version` by grid, `None` for a grid without one
    /// (none of its channels is filtered, or it is too short to need any); `None` unless its
    /// overview (see [`build_overview`](Self::build_overview)) is complete.
    pub fn filtered_pyramids(&self, version: SignalVersion) -> Option<Vec<Option<Pyramid>>> {
        let filtered = lock(&self.shared.overview).current.clone()?;
        if filtered.version != version || !lock(&filtered.end).complete {
            return None;
        }
        let pyramids = filtered.pyramids.iter().zip(&filtered.needed);
        Some(pyramids.map(|(p, n)| n.then(|| p.clone())).collect())
    }

    pub fn progress(&self) -> BuildProgress {
        let shared = &*self.shared;
        let build = lock(&shared.build);
        BuildProgress {
            done: shared.pyramids.iter().map(Pyramid::done).sum(),
            total: shared.recording.grids().iter().map(|g| g.len()).sum(),
            complete: build.complete,
            error: build.error.clone(),
        }
    }

    /// Keys that could not be computed, sorted; they are never tried again.
    pub fn failures(&self) -> Vec<(TileKey, Arc<TileError>)> {
        let queue = self.shared.lock_queue();
        let mut failures: Vec<_> = queue
            .failed
            .iter()
            .map(|(key, error)| (*key, Arc::clone(error)))
            .collect();
        failures.sort_by_key(|(key, _)| *key);
        failures
    }
}

impl Drop for TileService {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.shared.lock_queue().shutdown = true;
        self.shared.work.notify_all();
        // Under the lock, so the build thread can't miss it between looking and waiting.
        drop(lock(&self.shared.overview));
        self.shared.overview_work.notify_all();
        for thread in self.threads.drain(..) {
            // A thread that panicked has nothing left to clean up.
            let _ = thread.join();
        }
    }
}

struct BuildOptions {
    /// Per grid, for an in-memory pyramid.
    storages: Option<Vec<Arc<dyn PyramidStorage>>>,
    threads: usize,
    chunk_len: Option<u64>,
}

impl Shared {
    fn lock_queue(&self) -> MutexGuard<'_, Queue> {
        lock(&self.queue)
    }

    fn run_worker(&self) {
        loop {
            let job = {
                let mut queue = self.lock_queue();
                loop {
                    if queue.shutdown {
                        return;
                    }
                    let ended = queue.build_ended;
                    // Means first: they are quick, and each moves a whole trace.
                    if queue.mean_running.is_none()
                        && let Some(i) = queue
                            .means
                            .iter()
                            .position(|(c, r)| self.mean_ready(*c, r, ended))
                    {
                        let mean = queue.means.remove(i);
                        queue.mean_running = Some(mean.clone());
                        break Job::Mean(mean.0, mean.1);
                    }
                    let heavy = queue.heavy_running;
                    if let Some(i) = queue.pending.iter().position(|k| {
                        self.ready(k, ended) && !(heavy && self.stretch(k).is_some_and(|s| s.heavy))
                    }) {
                        let key = queue.pending[i];
                        let coarse = match self.coarse(&key) {
                            None => None,
                            Some(Coarse::Take(pyramids)) => Some(pyramids),
                            // Another overview was asked for since it was found ready.
                            Some(Coarse::Wait) => continue,
                        };
                        let Some(stretch) = self.stretch(&key) else {
                            queue.pending.remove(i);
                            queue.queued.remove(&key);
                            queue.running.insert(key);
                            break Job::Tile(key, coarse);
                        };
                        let times = neighbors(&queue.queued, key, stretch.tiles);
                        let taken = |k: &TileKey| {
                            TileKey {
                                time: key.time,
                                ..*k
                            } == key
                                && times.contains(&k.time)
                        };
                        queue.pending.retain(|k| !taken(k));
                        for time in times.clone() {
                            let key = TileKey { time, ..key };
                            queue.queued.remove(&key);
                            queue.running.insert(key);
                        }
                        queue.heavy_running |= stretch.heavy;
                        break Job::Filtered(key, times, stretch.heavy);
                    }
                    queue = self
                        .work
                        .wait(queue)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            };
            let (key, coarse) = match job {
                Job::Tile(key, coarse) => (key, coarse),
                Job::Mean(channel, range) => {
                    self.compute_mean(channel, range);
                    continue;
                }
                Job::Filtered(key, times, heavy) => {
                    self.compute_stretch(key, times, heavy);
                    continue;
                }
            };
            let tile = match coarse {
                Some(filtered) => filtered.tile(key),
                None => self.compute(key),
            };
            let failure = match tile {
                Ok(tile) => {
                    // Cached before it stops running, so no submit in between queues it again.
                    self.cache.insert(Arc::new(tile));
                    None
                }
                Err(error) => Some(Arc::new(error)),
            };
            let mut queue = self.lock_queue();
            queue.running.remove(&key);
            if let Some(error) = failure {
                queue.failed.insert(key, error);
            }
            drop(queue);
            (self.notify)();
        }
    }

    fn filtering(&self, version: SignalVersion) -> Option<Arc<Filtering>> {
        let index = version.0.checked_sub(1)?;
        lock(&self.filtered).get(index as usize).cloned()
    }

    /// How `key`'s tile is computed if it is filtered from the recording: with up to so many
    /// neighbors that what is filtered for each tile is at most half padding; `None` for
    /// other tiles, and for keys that will fail.
    fn stretch(&self, key: &TileKey) -> Option<Stretch> {
        if key.version == SignalVersion::RAW || key.level > MAX_FILTERED_LEVEL {
            return None;
        }
        let filtering = self.filtering(key.version)?;
        let grid = self.recording.grids().get(key.block.grid.0 as usize)?;
        if key.block.index >= ChannelBlock::count(grid) || key.sample_range().start >= grid.len() {
            return None;
        }
        let padding = filtering.padding(key.block.channels(grid));
        let tile = key.level.tile_samples();
        let tiles = (2 * padding).div_ceil(tile).max(1);
        let samples = (tiles * tile + 2 * padding).min(grid.len());
        Some(Stretch {
            tiles,
            heavy: samples >= HEAVY_STRETCH,
        })
    }

    /// Computes and caches the tiles `times` of `key`'s version, level and block in one go,
    /// then tells the viewer. If that fails, each on its own, so only those that can't be
    /// read fail.
    fn compute_stretch(&self, key: TileKey, times: Range<u64>, heavy: bool) {
        let compute = |times: Range<u64>| match self.filtering(key.version) {
            Some(filtering) => compute_filtered(&self.recording, &filtering, key, times),
            None => Err(TileError::UnknownVersion(key)),
        };
        let mut failed = Vec::new();
        match compute(times.clone()) {
            Ok(tiles) => {
                for tile in tiles {
                    self.cache.insert(Arc::new(tile));
                }
            }
            Err(_) => {
                for time in times.clone() {
                    match compute(time..time + 1) {
                        Ok(tiles) => {
                            for tile in tiles {
                                self.cache.insert(Arc::new(tile));
                            }
                        }
                        Err(error) => failed.push((TileKey { time, ..key }, Arc::new(error))),
                    }
                }
            }
        }
        let mut queue = self.lock_queue();
        for time in times {
            queue.running.remove(&TileKey { time, ..key });
        }
        queue.failed.extend(failed);
        if heavy {
            queue.heavy_running = false;
        }
        drop(queue);
        if heavy {
            self.work.notify_all();
        }
        (self.notify)();
    }

    /// Computes and stores one mean, then tells the viewer.
    fn compute_mean(&self, channel: ChannelId, range: Range<u64>) {
        let value = self
            .recording
            .channels()
            .get(channel.0 as usize)
            .and_then(|c| self.pyramids.get(c.grid.0 as usize))
            .and_then(|p| p.window_mean(&self.recording, channel, range.clone()).ok())
            .flatten();
        if let Some(value) = value {
            let mean = Mean {
                range: range.clone(),
                value,
            };
            lock(&self.means).insert(channel, mean);
        }
        let mut queue = self.lock_queue();
        queue.mean_running = None;
        queue.mean_done.insert(channel, range);
        drop(queue);
        (self.notify)();
    }

    /// Whether a worker can compute the mean of `channel` over `range` now: once it decodes
    /// no more than the limit, or the build has ended. Bad requests are ready, to fail.
    fn mean_ready(&self, channel: ChannelId, range: &Range<u64>, build_ended: bool) -> bool {
        if build_ended {
            return true;
        }
        let pyramid = self
            .recording
            .channels()
            .get(channel.0 as usize)
            .and_then(|c| self.pyramids.get(c.grid.0 as usize));
        pyramid.is_none_or(|p| p.window_mean_decodes(range.clone()) <= self.mean_decode_limit)
    }

    /// Whether a worker can compute `key` now: level-0 tiles always, pyramid tiles once the
    /// build has passed them or has ended. Keys outside the recording are ready, to fail.
    /// Filtered tiles are ready at the levels computed from the recording, and above once
    /// their overview has passed them.
    fn ready(&self, key: &TileKey, build_ended: bool) -> bool {
        match self.coarse(key) {
            Some(Coarse::Wait) => return false,
            Some(Coarse::Take(_)) => return true,
            None if key.version != SignalVersion::RAW => return true,
            None => {}
        }
        if key.level == Level::RAW || build_ended {
            return true;
        }
        let g = key.block.grid.0 as usize;
        match (self.recording.grids().get(g), self.pyramids.get(g)) {
            (Some(grid), Some(pyramid)) => key.sample_range().end.min(grid.len()) <= pyramid.done(),
            _ => true,
        }
    }

    /// Where `key`'s tile comes from if that is a filtered signal's pyramid; `None` for other
    /// tiles.
    fn coarse(&self, key: &TileKey) -> Option<Coarse> {
        if key.version == SignalVersion::RAW
            || key.level <= MAX_FILTERED_LEVEL
            || self.filtering(key.version).is_none()
        {
            return None;
        }
        let overview = lock(&self.overview);
        let current = overview
            .current
            .as_ref()
            .filter(|c| c.version == key.version);
        Some(match current {
            Some(current) if current.settled(key) => Coarse::Take(Arc::clone(current)),
            _ => Coarse::Wait,
        })
    }

    fn compute(&self, key: TileKey) -> Result<Tile, TileError> {
        if key.version != SignalVersion::RAW {
            // Filtered tiles are computed as stretches, but for keys outside the recording.
            let grid = self.recording.grids().get(key.block.grid.0 as usize);
            return Err(match (self.filtering(key.version), grid) {
                (None, _) => TileError::UnknownVersion(key),
                (Some(_), Some(grid)) if key.block.index < ChannelBlock::count(grid) => {
                    let len = grid.len();
                    TileError::PastEnd { key, len }
                }
                (Some(_), _) => TileError::UnknownBlock(key),
            });
        }
        if key.level == Level::RAW {
            return compute_raw(&self.recording, key);
        }
        self.pyramids
            .get(key.block.grid.0 as usize)
            .and_then(|p| p.tile(key))
            .ok_or(TileError::NotInPyramid(key))
    }

    fn run_build(&self, options: BuildOptions) {
        let result = self.build(options);
        let stopped = self.stop.load(Ordering::Acquire);
        {
            let mut end = lock(&self.build);
            end.complete = result.is_ok() && !stopped;
            end.error = result.err().map(Arc::new);
        }
        self.lock_queue().build_ended = true;
        self.wake();
    }

    /// Steps every grid's builder in turn, always the one furthest behind in time, so
    /// grids of different rates fill in together. Returns early, unfinished, on stop.
    fn build(&self, options: BuildOptions) -> Result<(), SidecarError> {
        let recording = &*self.recording;
        let mut builders = Vec::new();
        for (g, grid) in recording.grids().iter().enumerate() {
            let id = GridId(g as u32);
            let builder = match (&options.storages, &self.sidecar) {
                (Some(storages), _) => {
                    Some(PyramidBuilder::new(recording, id)?.with_storage(Arc::clone(&storages[g])))
                }
                (None, Some(sidecar)) => sidecar.builder(recording, id),
                (None, None) => None,
            };
            let Some(mut builder) = builder else {
                continue;
            };
            builder = builder.with_threads(options.threads);
            if let Some(len) = options.chunk_len {
                builder = builder.with_chunk_len(len);
            }
            builders.push((grid.rate(), builder));
        }
        loop {
            if self.stop.load(Ordering::Acquire) {
                return Ok(());
            }
            let behind = builders
                .iter_mut()
                .filter(|(_, b)| b.done() < b.len())
                .min_by(|(ra, a), (rb, b)| {
                    (a.done() as f64 / ra).total_cmp(&(b.done() as f64 / rb))
                });
            let Some((_, builder)) = behind else {
                break;
            };
            builder.step()?;
            self.wake();
        }
        drop(builders);
        if let Some(sidecar) = &self.sidecar {
            sidecar.finish()?;
        }
        Ok(())
    }

    /// Builds the overviews of filtered signals as they are asked for, until the service
    /// stops.
    fn run_overviews(&self, threads: usize, chunk_len: Option<u64>) {
        loop {
            let version = {
                let mut overview = lock(&self.overview);
                loop {
                    if self.stop.load(Ordering::Acquire) {
                        return;
                    }
                    let current = overview.current.as_ref().map(|c| c.version);
                    match overview.wanted {
                        Some(version) if current != Some(version) => break version,
                        _ => {}
                    }
                    overview = self
                        .overview_work
                        .wait(overview)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            };
            // The one before goes first, and with it its memory.
            lock(&self.overview).current = None;
            let Some(filtering) = self.filtering(version) else {
                return;
            };
            let (filtered, storages) =
                FilteredPyramids::open(&self.recording, &self.store, &filtering, version);
            let filtered = Arc::new(filtered);
            {
                // Keys that failed with an earlier build of this signal get another chance.
                let mut queue = self.lock_queue();
                queue
                    .failed
                    .retain(|k, _| k.version != version || k.level <= MAX_FILTERED_LEVEL);
                lock(&self.overview).current = Some(Arc::clone(&filtered));
            }
            self.wake();
            let canceled = || {
                self.stop.load(Ordering::Acquire) || lock(&self.overview).wanted != Some(version)
            };
            let result = self.build_filtered(
                &filtered, &filtering, storages, threads, chunk_len, &canceled,
            );
            match result {
                Ok(false) => lock(&self.overview).current = None,
                Ok(true) => lock(&filtered.end).complete = true,
                Err(error) => lock(&filtered.end).error = Some(Arc::new(error)),
            }
            self.wake();
        }
    }

    /// Steps the builders of a filtered signal like [`build`](Self::build); false if
    /// canceled.
    fn build_filtered(
        &self,
        filtered: &FilteredPyramids,
        filtering: &Arc<Filtering>,
        storages: Option<Vec<Arc<dyn PyramidStorage>>>,
        threads: usize,
        chunk_len: Option<u64>,
        canceled: &(dyn Fn() -> bool + Sync),
    ) -> Result<bool, SidecarError> {
        let recording = &*self.recording;
        let mut builders = Vec::new();
        for (g, grid) in recording.grids().iter().enumerate() {
            if !filtered.needed[g] {
                continue;
            }
            let id = GridId(g as u32);
            let builder = match (&storages, &filtered.sidecar) {
                (Some(storages), _) => Some(
                    FilteredBuilder::new(recording, id, Arc::clone(filtering), filtered.version)?
                        .with_storage(Arc::clone(&storages[g])),
                ),
                (None, Some(sidecar)) => sidecar.filtered_builder(recording, id),
                (None, None) => None,
            };
            let Some(mut builder) = builder else {
                continue;
            };
            builder = builder.with_threads(threads);
            if let Some(len) = chunk_len {
                builder = builder.with_chunk_len(len);
            }
            builders.push((grid.rate(), builder));
        }
        loop {
            if canceled() {
                return Ok(false);
            }
            let behind = builders
                .iter_mut()
                .filter(|(_, b)| b.done() < b.len())
                .min_by(|(ra, a), (rb, b)| {
                    (a.done() as f64 / ra).total_cmp(&(b.done() as f64 / rb))
                });
            let Some((_, builder)) = behind else {
                break;
            };
            builder.step(canceled)?;
            self.wake();
        }
        drop(builders);
        if let Some(sidecar) = &filtered.sidecar {
            sidecar.finish()?;
        }
        Ok(true)
    }

    /// An overview asked for that the build thread hasn't turned to yet.
    fn waiting(&self, version: SignalVersion) -> FilteredOverview {
        let filtering = self.filtering(version);
        let total = self
            .recording
            .grids()
            .iter()
            .filter(|g| {
                filtering
                    .as_ref()
                    .is_some_and(|f| FilteredBuilder::needed(g, f))
            })
            .map(|g| g.len())
            .sum();
        FilteredOverview {
            version,
            progress: BuildProgress {
                done: 0,
                total,
                complete: false,
                error: None,
            },
            sidecar_path: None,
            sidecar_error: None,
        }
    }

    fn overview_of(&self, filtered: &FilteredPyramids) -> FilteredOverview {
        let waiting = self.waiting(filtered.version);
        let end = lock(&filtered.end);
        let pyramids = filtered.pyramids.iter().zip(&filtered.needed);
        FilteredOverview {
            progress: BuildProgress {
                done: pyramids.filter(|(_, n)| **n).map(|(p, _)| p.done()).sum(),
                complete: end.complete,
                error: end.error.clone(),
                ..waiting.progress
            },
            sidecar_path: filtered.sidecar.as_ref().map(Sidecar::path),
            sidecar_error: filtered.sidecar_error.clone(),
            ..waiting
        }
    }

    /// Lets waiting workers recheck the queue, then tells the viewer.
    fn wake(&self) {
        // Taking the lock orders this after any worker's readiness check, so a worker
        // that just found nothing ready is already waiting and gets the signal.
        drop(self.lock_queue());
        self.work.notify_all();
        (self.notify)();
    }
}

impl FilteredPyramids {
    /// Those of `filtering`'s signal, from their sidecar if it is complete, otherwise empty;
    /// with the storages to build them into if they are kept in memory, as `store` says or
    /// because there can't be a sidecar.
    fn open(
        recording: &Recording,
        store: &PyramidStore,
        filtering: &Arc<Filtering>,
        version: SignalVersion,
    ) -> (FilteredPyramids, Option<Vec<Arc<dyn PyramidStorage>>>) {
        let grids = recording.grids();
        let needed: Vec<bool> = grids
            .iter()
            .map(|g| FilteredBuilder::needed(g, filtering))
            .collect();
        // Nothing to keep for short recordings.
        let (sidecar, sidecar_error) = match store {
            PyramidStore::Sidecar { dir } if needed.contains(&true) => {
                match Sidecar::filtered(dir, recording, Arc::clone(filtering), version) {
                    Ok(sidecar) => (Some(sidecar), None),
                    Err(error) => (None, Some(Arc::new(error))),
                }
            }
            _ => (None, None),
        };
        let ids = (0..grids.len()).map(|g| GridId(g as u32));
        let (pyramids, storages) = match &sidecar {
            Some(sidecar) => (ids.filter_map(|g| sidecar.pyramid(g)).collect(), None),
            None => {
                let storages: Vec<Arc<dyn PyramidStorage>> = grids
                    .iter()
                    .map(|_| Arc::new(MemStorage::new()) as Arc<dyn PyramidStorage>)
                    .collect();
                let pyramids = ids
                    .zip(&storages)
                    .map(|(g, storage)| {
                        let grid = recording.grid(g).clone();
                        Pyramid::filtered(g, grid, version, Arc::clone(storage))
                    })
                    .collect();
                (pyramids, Some(storages))
            }
        };
        let filtered = FilteredPyramids {
            version,
            pyramids,
            needed,
            sidecar,
            sidecar_error,
            end: Mutex::default(),
        };
        (filtered, storages)
    }

    /// Whether `key`'s tile is there or never will be.
    fn settled(&self, key: &TileKey) -> bool {
        let g = key.block.grid.0 as usize;
        let (Some(pyramid), Some(true)) = (self.pyramids.get(g), self.needed.get(g)) else {
            return true;
        };
        pyramid.ready(key.sample_range().end) || lock(&self.end).error.is_some()
    }

    fn tile(&self, key: TileKey) -> Result<Tile, TileError> {
        self.pyramids
            .get(key.block.grid.0 as usize)
            .and_then(|p| p.tile(key))
            .ok_or(TileError::NotInPyramid(key))
    }
}

/// How a filtered tile is computed.
struct Stretch {
    /// Tiles computed in one go at most.
    tiles: u64,
    heavy: bool,
}

/// The time indices of up to `most` tiles around `key` that follow each other in `queued`,
/// `key`'s among them.
fn neighbors(queued: &HashSet<TileKey>, key: TileKey, most: u64) -> Range<u64> {
    let mut times = key.time..key.time + 1;
    let is_queued = |time: u64| queued.contains(&TileKey { time, ..key });
    loop {
        let before = times.clone();
        if times.end - times.start < most && is_queued(times.end) {
            times.end += 1;
        }
        if times.end - times.start < most && times.start > 0 && is_queued(times.start - 1) {
            times.start -= 1;
        }
        if times == before {
            return times;
        }
    }
}

enum Job {
    /// A tile, and the pyramids it comes from if it is a filtered signal's.
    Tile(TileKey, Option<Arc<FilteredPyramids>>),
    /// Filtered tiles: one of them, all their time indices, and whether it is a heavy job.
    Filtered(TileKey, Range<u64>, bool),
    Mean(ChannelId, Range<u64>),
}
