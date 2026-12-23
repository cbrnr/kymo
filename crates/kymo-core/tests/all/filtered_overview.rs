//! The overview of a filtered signal: its pyramid against every run filtered whole, its
//! sidecar, and how the tile service builds, switches and cancels it.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use crate::common::{Probe, TempDir, probed, sample_types, values, wait_until};
use crate::filtered_tiles::{FILTERED, band, data, key, recording, reference, signal};
use kymo_core::cache;
use kymo_core::filter::{Band, Filtering};
use kymo_core::pyramid::{FilteredBuilder, Pyramid, Sidecar};
use kymo_core::service::{FilteredOverview, PyramidStore, ServiceOptions, TileService};
use kymo_core::testing::{opened, single_grid};
use kymo_core::tile::{CHANNEL_BLOCK, Level, SignalVersion, Tile, TileKey, max_level};
use kymo_core::{
    Channel, ChannelId, Grid, GridId, Opened, Piece, Recording, SampleType, TileError, Timebase,
};
use proptest::prelude::*;

/// Checks row `row` of `tile` against the least and greatest of `want` in each bucket.
fn check(tile: &Tile, row: usize, want: &[f64], tolerance: f64) -> Result<(), TestCaseError> {
    let got = values(tile.data());
    let bucket = tile.key().level.bucket_len() as usize;
    let first = tile.key().sample_range().start as usize;
    for i in 0..tile.len() {
        let samples = &want[first + bucket * i..(first + bucket * (i + 1)).min(want.len())];
        let (lo, hi) = samples
            .iter()
            .filter(|x| !x.is_nan())
            .fold((f64::MAX, f64::MIN), |(l, h), &x| (l.min(x), h.max(x)));
        let at = 2 * (row * tile.len() + i);
        let (a, b) = (got[at], got[at + 1]);
        prop_assert!(
            if lo > hi {
                a > b
            } else {
                (a - lo).abs() <= tolerance && (b - hi).abs() <= tolerance
            },
            "{:?}, row {}, bucket {}: {}..{} not {}..{}",
            tile.key(),
            row,
            i,
            a,
            b,
            lo,
            hi
        );
    }
    Ok(())
}

/// The keys of all tiles of `pyramid` from level 2 on, for a grid of `len` samples in one
/// block.
fn keys(version: SignalVersion, len: u64) -> Vec<TileKey> {
    (2..=max_level(len).get())
        .flat_map(|l| {
            let tiles = len.div_ceil(Level::new(l).unwrap().tile_samples());
            (0..tiles).map(move |time| key(version, l, 0, time))
        })
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(12))]

    /// The pyramid holds the least and greatest filtered values of every bucket, as from
    /// whole runs filtered in one go, whatever its chunks and threads: with gaps, missing
    /// samples, breaks of the time base and channels with other filters, or none.
    #[test]
    fn overviews_match_whole_runs(
        sample_type in sample_types(),
        len in 135_000u64..620_000,
        gaps in proptest::collection::vec((0.0f64..1.0, 1u64..40_000), 0..3),
        piece in 0.0f64..1.0,
        missing in proptest::collection::vec((0.0f64..1.0, 1u64..900), 0..5),
        n in 1usize..7,
        cutoffs in (0.2f64..5.0, 6.0f64..45.0),
        chunk in 1u64..200_000,
        threads in 1usize..4,
        seed in any::<u64>(),
    ) {
        let rate = 100.0;
        let at = |share: f64| (share * len as f64) as u64;
        let mut segments = vec![0..len];
        for (start, n) in gaps {
            let gap = at(start)..(at(start) + n).min(len);
            segments = segments
                .into_iter()
                .flat_map(|s| [s.start..s.end.min(gap.start), s.start.max(gap.end)..s.end])
                .filter(|s| s.start < s.end)
                .collect();
        }
        let missing: Vec<Range<u64>> = missing.into_iter().map(|(a, n)| at(a)..at(a) + n).collect();
        let rows: Vec<Vec<f64>> = (0..n).map(|c| signal(seed, c, len)).collect();
        let data = data(sample_type, &rows, &missing);
        let break_at = at(piece).max(1);
        let timebase = Timebase::Segmented {
            rate,
            pieces: vec![
                Piece { first: 0, start: 0.0, rate },
                Piece { first: break_at, start: break_at as f64 / rate + 1.0, rate },
            ],
        };
        let ids: Vec<ChannelId> = (0..n as u32).map(ChannelId).collect();
        let channels = ids.iter().map(|id| Channel::new(format!("ch{}", id.0), GridId(0))).collect();
        let grid = Grid::new(timebase, len, segments.clone(), sample_type, ids).unwrap();
        let rec = Recording::new(opened(channels, vec![grid], vec![data.clone()])).unwrap().0;
        let runs: Vec<Range<u64>> = segments
            .iter()
            .flat_map(|s| [s.start..s.end.min(break_at), s.start.max(break_at)..s.end])
            .filter(|r| r.start < r.end)
            .collect();

        let (high, low) = cutoffs;
        let bands = [band(Some(high), Some(low)), band(None, Some(low)), None, band(Some(high), None)];
        let filtering = Arc::new(Filtering::new(&rec, |c| bands[c.0 as usize % 4]));
        let mut builder = FilteredBuilder::new(&rec, GridId(0), Arc::clone(&filtering), FILTERED)
            .unwrap()
            .with_threads(threads);
        // Small chunks would take long.
        if chunk > 5000 {
            builder = builder.with_chunk_len(chunk);
        }
        let pyramid = builder.finish().unwrap();
        prop_assert!(pyramid.is_complete());
        prop_assert!(pyramid.tile(key(FILTERED, 1, 0, 0)).is_none());
        prop_assert!(pyramid.tile(key(SignalVersion::RAW, 2, 0, 0)).is_none());
        let tiles: Vec<Tile> = keys(FILTERED, len).iter().map(|&k| pyramid.tile(k).unwrap()).collect();
        for (row, signal) in rows.iter().enumerate() {
            let want = match filtering.filter(ChannelId(row as u32)) {
                Some(filter) => reference(filter, &data, row, &runs, len),
                None => vec![f64::NAN; len as usize],
            };
            let (lo, hi) = signal.iter().fold((f64::MAX, f64::MIN), |(l, h), &x| (l.min(x), h.max(x)));
            for tile in &tiles {
                check(tile, row, &want, 3e-4 * (hi - lo) + 0.02)?;
            }
        }
    }
}

/// More channels than one block of tiles or one thread takes at once, and a chunk canceled
/// halfway: it isn't served, and done again it is as if nothing had happened.
#[test]
fn many_channels_and_a_canceled_chunk() {
    let (n, len) = (40, 140_000);
    let rows: Vec<Vec<f64>> = (0..n).map(|c| signal(2, c, len)).collect();
    let data = data(SampleType::I32, &rows, &[]);
    let rec = Recording::new(single_grid(100.0, data.clone())).unwrap().0;
    let filtering = Arc::new(Filtering::new(&rec, |_| band(Some(1.0), Some(30.0))));
    let mut builder = FilteredBuilder::new(&rec, GridId(0), Arc::clone(&filtering), FILTERED)
        .unwrap()
        .with_chunk_len(len)
        .with_threads(3);
    let looks = AtomicUsize::new(0);
    let done = builder.step(&|| looks.fetch_add(1, Ordering::Relaxed) >= 2);
    assert!(!done.unwrap());
    let pyramid = builder.pyramid();
    assert_eq!((builder.done(), pyramid.done()), (0, 0));
    assert!(pyramid.tile(key(FILTERED, 2, 0, 0)).is_none());

    assert!(builder.finish().unwrap().is_complete());
    let run = 0..len;
    for row in 0..n {
        let filter = filtering.filter(ChannelId(row as u32)).unwrap();
        let want = reference(filter, &data, row, std::slice::from_ref(&run), len);
        let (block, row) = (row / CHANNEL_BLOCK, row % CHANNEL_BLOCK);
        let tile = pyramid.tile(key(FILTERED, 2, block as u32, 0)).unwrap();
        check(&tile, row, &want, 1.0).unwrap();
    }
}

/// [`recording`] as if read from `source`.
fn with_source(source: &Path) -> Opened {
    // Written once: a changed file is another recording.
    if !source.exists() {
        std::fs::write(source, b"recording").unwrap();
    }
    let mut opened = recording();
    opened.sources = vec![source.to_path_buf()];
    opened
}

fn filtering(rec: &Recording, band: Option<Band>) -> Arc<Filtering> {
    Arc::new(Filtering::new(rec, |c| band.filter(|_| c.0 < 2)))
}

fn assert_same(got: &Pyramid, want: &Pyramid, keys: &[TileKey]) {
    for &k in keys {
        assert!(got.tile(k).is_some(), "{k:?}");
        assert_eq!(got.tile(k), want.tile(k), "{k:?}");
    }
}

/// A sidecar per setting: reopened it serves what was built, and neither another setting nor
/// the raw signal ever gets it.
#[test]
fn every_setting_has_its_own_sidecar() {
    let dir = TempDir::new();
    let source = TempDir::new();
    let rec = Recording::new(with_source(&source.path().join("a")))
        .unwrap()
        .0;
    let len = rec.grid(GridId(0)).len();
    let only = |channel| {
        let band = band(Some(0.5), None);
        Arc::new(Filtering::new(&rec, |c| band.filter(|_| c.0 == channel)))
    };
    let settings = [
        filtering(&rec, band(Some(0.5), Some(40.0))),
        filtering(&rec, band(Some(0.5), None)),
        filtering(&rec, band(None, Some(40.0))),
        // The same band on other channels.
        only(1),
        only(0),
    ];
    let open = |f: &Arc<Filtering>, version| {
        Sidecar::filtered(dir.path(), &rec, Arc::clone(f), version).unwrap()
    };
    let raw = Sidecar::open_or_create(dir.path(), &rec).unwrap();
    assert!(raw.build(&rec).unwrap());
    for (i, f) in settings.iter().enumerate() {
        let sidecar = open(f, FILTERED);
        assert!(!sidecar.is_complete(), "{i}");
        assert!(sidecar.builder(&rec, GridId(0)).is_none());
        assert!(sidecar.build(&rec).unwrap());
        assert_eq!(dir.files().len(), i + 2);
    }
    assert!(raw.filtered_builder(&rec, GridId(0)).is_none());
    for f in &settings {
        let version = SignalVersion(5);
        let sidecar = open(f, version);
        assert!(sidecar.is_complete());
        let want = FilteredBuilder::new(&rec, GridId(0), Arc::clone(f), version)
            .unwrap()
            .finish()
            .unwrap();
        assert_same(
            &sidecar.pyramid(GridId(0)).unwrap(),
            &want,
            &keys(version, len),
        );
        // Without the finest level it is much smaller than the raw one.
        let size = |s: &Sidecar| std::fs::metadata(s.path()).unwrap().len();
        assert!(3 * size(&sidecar) < size(&raw));
    }

    // Trimmed like any other, but for the open recording's.
    let open = raw.path();
    let cleared = cache::trim(dir.path(), 0, std::slice::from_ref(&open)).unwrap();
    assert_eq!(cleared.removed.files, settings.len());
    assert!(open.exists());
}

/// A service on [`with_source`] keeping its pyramids in `store`.
fn service(source: &Path, store: PyramidStore) -> (TileService, Arc<Probe>) {
    let (opened, probe) = probed(with_source(source));
    let options = ServiceOptions {
        workers: 2,
        build_threads: 2,
        ..ServiceOptions::new(store)
    };
    let rec = Arc::new(Recording::new(opened).unwrap().0);
    (TileService::new(rec, options, || {}).unwrap(), probe)
}

fn version(service: &TileService, band: Option<Band>) -> SignalVersion {
    let filtering = filtering(service.recording(), band);
    service.filtered(Arc::unwrap_or_clone(filtering))
}

fn overview(service: &TileService) -> FilteredOverview {
    service.overview().unwrap()
}

fn wait_built(service: &TileService, version: SignalVersion) {
    wait_until("the overview", || {
        let overview = overview(service);
        assert_eq!(overview.version, version);
        assert!(overview.progress.error.is_none());
        overview.progress.complete
    });
    assert_eq!(overview(service).progress.fraction(), 1.0);
}

/// Asks for all of `version`'s overview tiles and checks them against a pyramid built alone.
fn check_served(service: &TileService, version: SignalVersion, generation: u64) {
    let rec = service.recording();
    let filtering = service.filtering(version).unwrap();
    let want = FilteredBuilder::new(rec, GridId(0), filtering, version)
        .unwrap()
        .finish()
        .unwrap();
    let keys = keys(version, rec.grid(GridId(0)).len());
    service.submit(generation, keys.iter().copied());
    wait_until("the tiles", || {
        keys.iter().all(|k| service.cache().contains(k))
    });
    for k in &keys {
        assert_eq!(
            *service.cache().get(k).unwrap(),
            want.tile(*k).unwrap(),
            "{k:?}"
        );
    }
}

/// Coarse filtered tiles wait until their overview is asked for and has passed them; the
/// next service finds it in its sidecar.
#[test]
fn the_service_builds_the_overview_asked_for() {
    let (dir, source) = (TempDir::new(), TempDir::new());
    let source = source.path().join("a");
    let store = || PyramidStore::Sidecar {
        dir: dir.path().to_path_buf(),
    };
    let (run, _) = service(&source, store());
    let v = version(&run, band(Some(0.5), None));
    let coarse = key(v, 2, 0, 0);
    let bad = [key(v, 9, 0, 0), key(v, 2, 0, 99), key(v, 2, 1, 0)];
    run.submit(1, bad.into_iter().chain([coarse]));
    wait_until("the build", || run.progress().complete);
    std::thread::sleep(Duration::from_millis(20));
    assert!(run.overview().is_none());
    assert!(!run.cache().contains(&coarse) && run.failures().is_empty());

    // Not a filtered signal.
    run.build_overview(Some(SignalVersion(7)));
    assert!(run.overview().is_none());

    run.build_overview(Some(v));
    wait_built(&run, v);
    wait_until("the tile", || run.cache().contains(&coarse));
    wait_until("the failures", || run.failures().len() == bad.len());
    for (k, error) in run.failures() {
        assert!(bad.contains(&k) && matches!(*error, TileError::NotInPyramid(_)));
    }
    check_served(&run, v, 2);
    assert!(overview(&run).sidecar_error.is_none());
    let path = overview(&run).sidecar_path.unwrap();
    assert!(path.exists() && Some(&path) != run.sidecar_path().as_ref());

    // Kept with the filters off.
    run.build_overview(None);
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(overview(&run).version, v);
    assert!(overview(&run).progress.complete);
    drop(run);
    assert_eq!(dir.files().len(), 2);

    let (run, probe) = service(&source, store());
    let v = version(&run, band(Some(0.5), None));
    run.build_overview(Some(v));
    wait_built(&run, v);
    assert_eq!(overview(&run).sidecar_path, Some(path));
    assert_eq!(probe.build_reads(), 0);
    check_served(&run, v, 1);
}

/// Another setting, or none, during a build ends it and leaves no file; the tiles are always
/// those of the setting asked for.
#[test]
fn changing_the_setting_cancels_the_build() {
    let (dir, source) = (TempDir::new(), TempDir::new());
    let store = PyramidStore::Sidecar {
        dir: dir.path().to_path_buf(),
    };
    let (run, probe) = service(&source.path().join("a"), store);
    wait_until("the build", || run.progress().complete);
    let [a, b, c] = [0.5, 1.0, 2.0].map(|f| version(&run, band(Some(f), None)));
    let building = |v| {
        wait_until("a start", || overview(&run).sidecar_path.is_some());
        let overview = overview(&run);
        assert_eq!(overview.version, v);
        assert!(!overview.progress.complete);
        overview.sidecar_path.unwrap()
    };

    probe.slow_build(Duration::from_millis(300));
    run.build_overview(Some(a));
    let first = building(a);
    assert!(first.exists());
    // Tiles of both are queued; `a`'s never come.
    run.submit(1, [key(a, 2, 0, 0), key(b, 2, 0, 0)]);
    run.build_overview(Some(b));
    assert_eq!(overview(&run).version, b);
    assert_eq!(overview(&run).progress.done, 0);
    let second = building(b);
    assert!(!first.exists());

    run.build_overview(None);
    assert!(run.overview().is_none());
    wait_until("the file to go", || !second.exists());
    assert_eq!(dir.files().len(), 1);

    probe.slow_build(Duration::ZERO);
    run.build_overview(Some(b));
    wait_built(&run, b);
    check_served(&run, b, 1);
    assert!(!run.cache().contains(&key(a, 2, 0, 0)) && run.failures().is_empty());
    let finished = overview(&run).sidecar_path.unwrap();

    // A finished one is replaced, its file kept.
    run.build_overview(Some(c));
    wait_built(&run, c);
    check_served(&run, c, 2);
    assert!(finished.exists());
    assert_eq!(dir.files().len(), 3);

    // The service can end during a build.
    probe.slow_build(Duration::from_millis(50));
    run.build_overview(Some(a));
    building(a);
    drop(run);
    assert_eq!(dir.files().len(), 3);
}

/// A build that can't read the recording ends with an error, which fails the tiles waiting
/// for it; asked for again after another setting, it gets another try, and so do they.
#[test]
fn a_failed_build_can_be_tried_again() {
    let dir = TempDir::new();
    let (run, probe) = service(&dir.path().join("a"), PyramidStore::Memory);
    wait_until("the build", || run.progress().complete);
    let [a, b] = [0.5, 1.0].map(|f| version(&run, band(Some(f), None)));
    let tile = key(a, 2, 0, 0);
    run.submit(1, [tile]);
    probe.fail_build(true);
    run.build_overview(Some(a));
    wait_until("the failure", || !run.failures().is_empty());
    let progress = overview(&run).progress;
    assert!(progress.error.is_some() && !progress.complete);
    assert_eq!(run.failures()[0].0, tile);

    probe.fail_build(false);
    run.build_overview(Some(b));
    wait_built(&run, b);
    run.build_overview(Some(a));
    wait_built(&run, a);
    check_served(&run, a, 2);
    assert!(run.failures().is_empty());
}

/// Without a disk cache, or one that can't be written, the overview is kept in memory.
#[test]
fn overviews_without_a_sidecar_are_kept_in_memory() {
    let dir = TempDir::new();
    // No directory can be created where a file is.
    let blocked: PathBuf = dir.path().join("file");
    std::fs::write(&blocked, "").unwrap();
    for store in [PyramidStore::Memory, PyramidStore::Sidecar { dir: blocked }] {
        let asked = matches!(store, PyramidStore::Sidecar { .. });
        let (run, _) = service(&dir.path().join("a"), store);
        for (i, f) in [0.5, 1.0].into_iter().enumerate() {
            let v = version(&run, band(Some(f), Some(40.0)));
            run.build_overview(Some(v));
            wait_built(&run, v);
            assert_eq!(overview(&run).sidecar_error.is_some(), asked);
            assert!(overview(&run).sidecar_path.is_none());
            check_served(&run, v, i as u64 + 1);
        }
    }
    assert_eq!(dir.files().len(), 2);
}

/// Grids that filter no channel, or are too short, have no overview: only the others count.
#[test]
fn grids_without_filtered_channels_have_no_overview() {
    let rows = |n: usize, len| -> Vec<Vec<f64>> { (0..n).map(|c| signal(1, c, len)).collect() };
    let lens = [600_000, 600_000, 60_000];
    let grids = lens.iter().enumerate().map(|(g, &len)| {
        let timebase = Timebase::Regular {
            rate: len as f64 / 600.0,
            start: 0.0,
        };
        Grid::continuous(timebase, len, SampleType::I32, vec![ChannelId(g as u32)]).unwrap()
    });
    let channels = (0..3)
        .map(|g| Channel::new(format!("ch{g}"), GridId(g)))
        .collect();
    let data = lens.map(|len| data(SampleType::I32, &rows(1, len), &[]));
    let mut opened = opened(channels, grids.collect(), data.to_vec());
    let (dir, source) = (TempDir::new(), TempDir::new());
    opened.sources = vec![source.path().join("a")];
    std::fs::write(&opened.sources[0], b"x").unwrap();
    let rec = Arc::new(Recording::new(opened).unwrap().0);
    let options = ServiceOptions::new(PyramidStore::Sidecar {
        dir: dir.path().to_path_buf(),
    });
    let run = TileService::new(Arc::clone(&rec), options, || {}).unwrap();
    let v = run.filtered(Filtering::new(&rec, |c| {
        band(Some(1.0), None).filter(|_| c.0 != 1)
    }));
    run.build_overview(Some(v));
    wait_built(&run, v);
    assert_eq!(overview(&run).progress.total, 600_000);
    let on_grid = |g, level| {
        let mut key = key(v, level, 0, 0);
        key.block.grid = GridId(g);
        key
    };
    run.submit(
        1,
        [on_grid(0, 2), on_grid(1, 2), on_grid(2, 2), on_grid(2, 1)],
    );
    wait_until("the tiles", || {
        run.cache().contains(&on_grid(0, 2)) && run.cache().contains(&on_grid(2, 1))
    });
    wait_until("the failures", || run.failures().len() == 2);
    // Room for the first grid's envelopes only: 8 bytes per 128 samples, and coarser ones.
    let size = std::fs::metadata(overview(&run).sidecar_path.unwrap())
        .unwrap()
        .len();
    assert!(size < 600_000 / 128 * 8 * 3 / 2 + 8192, "{size}");
}
