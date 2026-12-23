//! Shared test helpers and proptest strategies.

use std::ops::Range;
use std::sync::atomic::Ordering;

use kymo_core::testing::{MemData, NoReader, opened};
use kymo_core::tile::{SignalVersion, TileData, View};
use kymo_core::{
    AnnotationData, BlockReader, Channel, ChannelId, Grid, GridId, Header, Opened, ReadError,
    Recording, SampleType, SamplesMut, Timebase,
};
use proptest::prelude::*;

/// A grid length up to `max_len` and random gap structure: sorted, disjoint, non-touching
/// segments (possibly none, possibly covering everything).
pub fn len_and_segments(max_len: u64) -> impl Strategy<Value = (u64, Vec<Range<u64>>)> {
    (0..=max_len)
        .prop_flat_map(|len| (Just(len), proptest::collection::btree_set(0..=len, 0..12)))
        .prop_map(|(len, cuts)| {
            let cuts: Vec<u64> = cuts.into_iter().collect();
            let segments = cuts.as_chunks::<2>().0.iter().map(|c| c[0]..c[1]).collect();
            (len, segments)
        })
}

/// A range inside `0..=len`, possibly empty.
pub fn sub_range(len: u64) -> impl Strategy<Value = Range<u64>> {
    (0..=len, 0..=len).prop_map(|(a, b)| a.min(b)..a.max(b))
}

/// Whether sample `i` lies in one of `segments`.
pub fn is_present(segments: &[Range<u64>], i: u64) -> bool {
    segments.iter().any(|s| s.contains(&i))
}

pub use kymo_testgen::{TempDir, TempFile};

/// Deterministic sample values: hashed, with the type's extremes mixed in.
pub fn value(seed: u64, c: usize, i: u64) -> i64 {
    let mut z = seed ^ (c as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ i.wrapping_mul(0xBF58_476D);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    match z % 64 {
        0 => i64::MIN,
        1 => i64::MAX,
        _ => z as i64,
    }
}

pub fn mem_data(sample_type: SampleType, n: usize, len: u64, seed: u64) -> MemData {
    fn rows<T>(n: usize, len: u64, seed: u64, f: impl Fn(i64) -> T) -> Vec<Vec<T>> {
        (0..n)
            .map(|c| (0..len).map(|i| f(value(seed, c, i))).collect())
            .collect()
    }
    match sample_type {
        SampleType::I16 => MemData::I16(rows(n, len, seed, clamp_i16)),
        SampleType::I32 => MemData::I32(rows(n, len, seed, clamp_i32)),
        _ => MemData::F32(rows(n, len, seed, |v| clamp_i32(v) as f32 * 0.37)),
    }
}

/// `data` with missing samples in its float rows: NaN, as a float channel's missing samples
/// are, in about a sixteenth of the samples and a run of up to three blocks, which can cover
/// whole blocks; and infinities (values beyond float32's range) in about a sixtyfourth.
/// Integer data stays as it is.
pub fn with_nan(data: MemData, seed: u64) -> MemData {
    let MemData::F32(mut rows) = data else {
        return data;
    };
    for (c, row) in rows.iter_mut().enumerate() {
        let len = row.len() as u64;
        for (i, x) in row.iter_mut().enumerate() {
            match value(seed ^ 0x6e61_6e00, c, i as u64).rem_euclid(128) {
                0..8 => *x = f32::NAN,
                8 => *x = f32::INFINITY,
                9 => *x = f32::NEG_INFINITY,
                _ => {}
            }
        }
        if len > 0 {
            let start = value(seed, c, len).unsigned_abs() % len;
            let run = value(seed, c, len + 1).unsigned_abs() % (3 * kymo_core::tile::TILE_LEN);
            for x in &mut row[start as usize..(start + run).min(len) as usize] {
                *x = f32::NAN;
            }
        }
    }
    MemData::F32(rows)
}

fn clamp_i16(v: i64) -> i16 {
    v.clamp(i16::MIN.into(), i16::MAX.into()) as i16
}

fn clamp_i32(v: i64) -> i32 {
    v.clamp(i32::MIN.into(), i32::MAX.into()) as i32
}

/// A one-grid recording at 100 Hz with `n` channels and the given gaps, plus its data.
pub fn mem_recording(
    sample_type: SampleType,
    n: usize,
    len: u64,
    segments: Vec<Range<u64>>,
    seed: u64,
) -> (Recording, MemData) {
    let (opened, data) = mem_opened(sample_type, n, len, segments, seed);
    (Recording::new(opened).unwrap().0, data)
}

/// As [`mem_recording`], before validation, so tests can change the header.
pub fn mem_opened(
    sample_type: SampleType,
    n: usize,
    len: u64,
    segments: Vec<Range<u64>>,
    seed: u64,
) -> (Opened, MemData) {
    let data = mem_data(sample_type, n, len, seed);
    mem_opened_with(sample_type, n, len, segments, data)
}

/// As [`mem_opened`], with float rows holding NaN (see [`with_nan`]) where `nan` is set.
pub fn mem_opened_nan(
    sample_type: SampleType,
    n: usize,
    len: u64,
    segments: Vec<Range<u64>>,
    seed: u64,
    nan: bool,
) -> (Opened, MemData) {
    let data = mem_data(sample_type, n, len, seed);
    let data = if nan { with_nan(data, seed) } else { data };
    mem_opened_with(sample_type, n, len, segments, data)
}

fn mem_opened_with(
    sample_type: SampleType,
    n: usize,
    len: u64,
    segments: Vec<Range<u64>>,
    data: MemData,
) -> (Opened, MemData) {
    let ids: Vec<ChannelId> = (0..n as u32).map(ChannelId).collect();
    let channels = ids
        .iter()
        .map(|id| Channel::new(format!("ch{}", id.0), GridId(0)))
        .collect();
    let timebase = Timebase::Regular {
        rate: 100.0,
        start: 0.0,
    };
    let grid = Grid::new(timebase, len, segments, sample_type, ids).unwrap();
    (opened(channels, vec![grid], vec![data.clone()]), data)
}

pub fn values(data: &TileData) -> Vec<f64> {
    match data {
        TileData::I16(d) => d.iter().map(|&x| f64::from(x)).collect(),
        TileData::I32(d) => d.iter().map(|&x| f64::from(x)).collect(),
        TileData::F32(d) => d.iter().map(|&x| f64::from(x)).collect(),
    }
}

pub fn sample_types() -> impl Strategy<Value = SampleType> {
    prop_oneof![
        Just(SampleType::I16),
        Just(SampleType::I32),
        Just(SampleType::F32)
    ]
}

/// A recording of grids given as (rate, start, len, channel count), without data.
pub fn shape_recording(grids: &[(f64, f64, u64, usize)]) -> Recording {
    let mut channels = Vec::new();
    let mut built = Vec::new();
    for (g, &(rate, start, len, n)) in grids.iter().enumerate() {
        let ids: Vec<ChannelId> = (channels.len()..channels.len() + n)
            .map(|i| ChannelId(i as u32))
            .collect();
        for id in &ids {
            channels.push(Channel::new(format!("ch{}", id.0), GridId(g as u32)));
        }
        let timebase = Timebase::Regular { rate, start };
        built.push(Grid::continuous(timebase, len, SampleType::I16, ids).unwrap());
    }
    let opened = Opened {
        header: Header {
            format: "TEST",
            start_time: None,
            channels,
            grids: built,
            extra: vec![],
            bad_channels: Vec::new(),
            streams: Vec::new(),
            utc_offset: None,
        },
        annotations: vec![],
        warnings: vec![],
        sources: vec![],
        reader: Box::new(NoReader),
    };
    Recording::new(opened).unwrap().0
}

pub fn view(time: Range<f64>, width_px: u32, channels: Vec<u32>) -> View {
    View {
        version: SignalVersion(0),
        time,
        width_px,
        channels: channels.into_iter().map(ChannelId).collect(),
    }
}

/// 1 to 3 grids of different rates, starts, lengths up to 10^9 and up to 80 channels.
pub fn grids() -> impl Strategy<Value = Vec<(f64, f64, u64, usize)>> {
    let grid = (
        proptest::sample::select(vec![100.0, 256.0, 512.0, 2048.0, 1000.0 / 3.0]),
        proptest::sample::select(vec![0.0, 0.25]),
        prop_oneof![0u64..10_000, 0u64..1_000_000_000],
        1usize..80,
    );
    proptest::collection::vec(grid, 1..4)
}

/// A view somewhere around the recording of `grids`, at any zoom, with random channels.
pub fn view_of(grids: &[(f64, f64, u64, usize)]) -> impl Strategy<Value = View> + use<> {
    let duration = grids
        .iter()
        .map(|&(rate, start, len, _)| start + len as f64 / rate)
        .fold(0.0, f64::max);
    let n: u32 = grids.iter().map(|g| g.3 as u32).sum();
    (
        -10.0..duration + 10.0,
        (-10.0f64..18.0).prop_map(|e| 2f64.powf(e)),
        1u32..4000,
        proptest::collection::vec(0..n, 0..10),
    )
        .prop_map(|(t0, length, width, channels)| view(t0..t0 + length, width, channels))
}

/// What a [`ProbeReader`] logged about one read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadLog {
    /// Name of the reading thread.
    pub thread: String,
    pub grid: GridId,
    pub first: ChannelId,
    pub range: Range<u64>,
}

/// Shared state of a [`ProbeReader`]: its log, and its hold on tile workers' reads.
#[derive(Default)]
pub struct Probe {
    log: std::sync::Mutex<Vec<ReadLog>>,
    hold: std::sync::Mutex<Hold>,
    changed: std::sync::Condvar,
    /// Microseconds every build read sleeps.
    build_delay_us: std::sync::atomic::AtomicU64,
    /// Every build read fails.
    build_fails: std::sync::atomic::AtomicBool,
}

#[derive(Default)]
struct Hold {
    on: bool,
    waiting: usize,
}

/// Tile workers' threads are named `kymo-tile-N`; the build runs on `kymo-build` and on
/// unnamed helpers. Test threads have names, so their reads count as neither.
fn is_worker(name: Option<&str>) -> bool {
    name.is_some_and(|n| n.starts_with("kymo-tile"))
}

fn is_build(name: Option<&str>) -> bool {
    name.is_none_or(|n| n == "kymo-build")
}

impl Probe {
    /// Reads by tile workers wait from now on, until [`release`](Self::release).
    pub fn hold(&self) {
        self.hold.lock().unwrap().on = true;
    }

    pub fn release(&self) {
        self.hold.lock().unwrap().on = false;
        self.changed.notify_all();
    }

    /// Waits until `n` worker reads are held.
    pub fn wait_held(&self, n: usize) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut hold = self.hold.lock().unwrap();
        while hold.waiting < n {
            assert!(std::time::Instant::now() < deadline, "{n} reads never held");
            hold = self
                .changed
                .wait_timeout(hold, std::time::Duration::from_millis(10))
                .unwrap()
                .0;
        }
    }

    /// How many worker reads are held now.
    pub fn held(&self) -> usize {
        self.hold.lock().unwrap().waiting
    }

    /// Slows every read of the pyramid build down by `delay`.
    pub fn slow_build(&self, delay: std::time::Duration) {
        self.build_delay_us
            .store(delay.as_micros() as u64, Ordering::Relaxed);
    }

    /// Lets every read of the pyramid build fail, or no longer.
    pub fn fail_build(&self, fail: bool) {
        self.build_fails.store(fail, Ordering::Relaxed);
    }

    /// The reads tile workers made, in the order they made them (after any hold).
    pub fn worker_reads(&self) -> Vec<ReadLog> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|r| is_worker(Some(&r.thread)))
            .cloned()
            .collect()
    }

    /// Number of reads the pyramid build made.
    pub fn build_reads(&self) -> usize {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.thread.is_empty() || r.thread == "kymo-build")
            .count()
    }
}

/// A reader that passes everything to another one and lets a [`Probe`] watch and steer.
pub struct ProbeReader {
    inner: Box<dyn BlockReader>,
    probe: std::sync::Arc<Probe>,
}

impl BlockReader for ProbeReader {
    fn read(
        &self,
        grid: GridId,
        channels: &[ChannelId],
        range: Range<u64>,
        out: SamplesMut<'_>,
    ) -> Result<(), ReadError> {
        let thread = std::thread::current();
        let name = thread.name();
        if is_worker(name) {
            let mut hold = self.probe.hold.lock().unwrap();
            hold.waiting += 1;
            self.probe.changed.notify_all();
            while hold.on {
                hold = self.probe.changed.wait(hold).unwrap();
            }
            hold.waiting -= 1;
        } else if is_build(name) {
            let us = self.probe.build_delay_us.load(Ordering::Relaxed);
            std::thread::sleep(std::time::Duration::from_micros(us));
            if self.probe.build_fails.load(Ordering::Relaxed) {
                return Err(ReadError::UnknownGrid(grid));
            }
        }
        self.probe.log.lock().unwrap().push(ReadLog {
            thread: name.unwrap_or_default().to_owned(),
            grid,
            first: channels[0],
            range: range.clone(),
        });
        self.inner.read(grid, channels, range, out)
    }

    fn prefetch(&self, grid: GridId, range: Range<u64>) {
        self.inner.prefetch(grid, range);
    }
}

/// `opened` with its reader wrapped in a [`ProbeReader`].
pub fn probed(mut opened: Opened) -> (Opened, std::sync::Arc<Probe>) {
    let probe = std::sync::Arc::new(Probe::default());
    let inner = std::mem::replace(&mut opened.reader, Box::new(NoReader));
    opened.reader = Box::new(ProbeReader {
        inner,
        probe: std::sync::Arc::clone(&probe),
    });
    (opened, probe)
}

/// Waits until `done` holds, polling; panics after 20 s.
pub fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !done() {
        assert!(std::time::Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// Opens the recording at `path`.
pub fn open(path: &std::path::Path) -> Recording {
    open_with_annotations(path).0
}

/// Opens the recording at `path`, with the annotations its files hold.
pub fn open_with_annotations(path: &std::path::Path) -> (Recording, Vec<AnnotationData>) {
    Recording::new(kymo_core::open(path).unwrap()).unwrap()
}

/// Native samples of `channels` of `grid` as i64: the stored integers, and float values
/// (relative to a channel's reference) truncated.
pub fn read_native(
    rec: &Recording,
    grid: GridId,
    channels: &[ChannelId],
    range: Range<u64>,
) -> Vec<i64> {
    let n = channels.len() * (range.end - range.start) as usize;
    match rec.grid(grid).sample_type() {
        SampleType::I16 => {
            let mut out = vec![0i16; n];
            rec.read_native(grid, channels, range, SamplesMut::I16(&mut out))
                .unwrap();
            out.into_iter().map(i64::from).collect()
        }
        SampleType::I32 => {
            let mut out = vec![0i32; n];
            rec.read_native(grid, channels, range, SamplesMut::I32(&mut out))
                .unwrap();
            out.into_iter().map(i64::from).collect()
        }
        _ => {
            let mut out = vec![0f32; n];
            rec.read_native(grid, channels, range, SamplesMut::F32(&mut out))
                .unwrap();
            out.into_iter().map(|x| x as i64).collect()
        }
    }
}
