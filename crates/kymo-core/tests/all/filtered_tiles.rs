//! Filtered tiles: against every run filtered whole, and as the tile service computes them.

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use crate::common::{len_and_segments, probed, sample_types, value, values, wait_until};
use kymo_core::filter::{Band, Filter, Filtering};
use kymo_core::service::{PyramidStore, ServiceOptions, TileService};
use kymo_core::testing::{MemData, opened, single_grid};
use kymo_core::tile::{
    ChannelBlock, Level, SignalVersion, TILE_LEN, Tile, TileKey, compute_filtered, compute_raw,
};
use kymo_core::{
    Channel, ChannelId, ChannelKind, Grid, GridId, Opened, Piece, Recording, SampleType, TileError,
    TimeTable, Timebase,
};
use proptest::prelude::*;

pub const FILTERED: SignalVersion = SignalVersion(1);

pub fn band(high_pass: Option<f64>, low_pass: Option<f64>) -> Option<Band> {
    Some(Band::new(high_pass, low_pass).unwrap())
}

pub fn key(version: SignalVersion, level: u8, block: u32, time: u64) -> TileKey {
    TileKey {
        version,
        level: Level::new(level).unwrap(),
        block: ChannelBlock {
            grid: GridId(0),
            index: block,
        },
        time,
    }
}

/// A drifting signal with noise and steps around an offset, about ±3000 in size.
pub fn signal(seed: u64, c: usize, len: u64) -> Vec<f64> {
    let unit = |i: u64| (value(seed, c, i) >> 8) as f64 / 2f64.powi(55);
    let mut walk = 5000.0 * c as f64;
    (0..len)
        .map(|i| {
            walk += 20.0 * unit(3 * i);
            if unit(3 * i + 1) > 0.999 {
                walk += 1500.0;
            }
            (walk + 100.0 * unit(3 * i + 2)).round()
        })
        .collect()
}

/// `rows` as samples of `sample_type`; in floats, those at `missing` are NaN or infinite.
pub fn data(sample_type: SampleType, rows: &[Vec<f64>], missing: &[Range<u64>]) -> MemData {
    let cut = |x: f64, lo: f64, hi: f64| x.clamp(lo, hi);
    match sample_type {
        SampleType::I16 => MemData::I16(
            rows.iter()
                .map(|r| r.iter().map(|&x| cut(x, -3e4, 3e4) as i16).collect())
                .collect(),
        ),
        SampleType::I32 => MemData::I32(
            rows.iter()
                .map(|r| r.iter().map(|&x| x as i32).collect())
                .collect(),
        ),
        _ => MemData::F32(
            rows.iter()
                .enumerate()
                .map(|(c, r)| {
                    let mut row: Vec<f32> = r.iter().map(|&x| x as f32).collect();
                    // Channels 4 to 7 have all of their samples.
                    for m in missing.iter().filter(|_| c / 4 % 2 == 0) {
                        let bad = if m.start % 3 == 0 {
                            f32::INFINITY
                        } else {
                            f32::NAN
                        };
                        for x in row.iter_mut().take(m.end as usize).skip(m.start as usize) {
                            *x = bad;
                        }
                    }
                    row
                })
                .collect(),
        ),
    }
}

/// The filtered values of row `row`, NaN where there are none: every one of `runs` filtered
/// whole, with short stretches of missing samples replaced by a line and longer ones ending it.
pub fn reference(
    filter: &Filter,
    data: &MemData,
    row: usize,
    runs: &[Range<u64>],
    len: u64,
) -> Vec<f64> {
    let mut out = vec![f64::NAN; len as usize];
    for run in runs {
        let there: Vec<u64> = run
            .clone()
            .filter(|&i| data.get(row, i as usize).is_finite())
            .collect();
        for part in there.chunk_by(|a, b| b - a - 1 <= filter.padding() / 2) {
            let (start, end) = (part[0], part[part.len() - 1] + 1);
            let mut x = Vec::new();
            for pair in part.windows(2) {
                let (a, b) = (
                    data.get(row, pair[0] as usize),
                    data.get(row, pair[1] as usize),
                );
                let steps = pair[1] - pair[0];
                x.extend((0..steps).map(|k| [a + (b - a) * k as f64 / steps as f64]));
            }
            x.push([data.get(row, end as usize - 1)]);
            let y = filter.apply(end - start, 0..end - start, &x);
            for &i in part {
                out[i as usize] = y[(i - start) as usize][0];
            }
        }
    }
    out
}

/// Checks a filtered tile's row against the reference values of the whole grid.
fn check(tile: &Tile, row: usize, want: &[f64], tolerance: f64) -> Result<(), TestCaseError> {
    let got = values(tile.data());
    let first = tile.key().sample_range().start as usize;
    let len = tile.len();
    let close = |got: f64, want: f64| (got - want).abs() <= tolerance;
    for i in 0..len {
        if tile.key().level == Level::RAW {
            let (got, want) = (got[row * len + i], want[first + i]);
            prop_assert_eq!(
                got.is_nan(),
                want.is_nan(),
                "row {}, sample {}",
                row,
                first + i
            );
            prop_assert!(
                got.is_nan() || close(got, want),
                "row {}, sample {}: {} not {}",
                row,
                first + i,
                got,
                want
            );
            continue;
        }
        let bucket = &want[first + 32 * i..(first + 32 * (i + 1)).min(want.len())];
        let there = || bucket.iter().copied().filter(|x| !x.is_nan());
        let (lo, hi) = (got[2 * (row * len + i)], got[2 * (row * len + i) + 1]);
        if there().next().is_none() {
            prop_assert!(
                lo > hi,
                "row {}, bucket {} is empty: {}, {}",
                row,
                i,
                lo,
                hi
            );
            continue;
        }
        let want = (
            there().fold(f64::MAX, f64::min),
            there().fold(f64::MIN, f64::max),
        );
        prop_assert!(
            close(lo, want.0) && close(hi, want.1),
            "row {}, bucket {}: {}..{} not {:?}",
            row,
            i,
            lo,
            hi,
            want
        );
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// Tiles at both levels, alone or as one stretch, hold the values of whole runs filtered
    /// in one go: with gaps, missing samples, breaks of the time base, any sample type and
    /// channels with other filters, or none, in between.
    #[test]
    fn tiles_match_whole_runs(
        sample_type in sample_types(),
        (len, segments) in len_and_segments(30_000),
        pieces in proptest::collection::btree_set(1u64..30_000, 0..3),
        missing in proptest::collection::vec((0u64..30_000, prop_oneof![1u64..60, 60u64..900]), 0..6),
        n in 1usize..12,
        cutoffs in (0.5f64..5.0, 6.0f64..45.0),
        level in 0u8..2,
        together in any::<bool>(),
        seed in any::<u64>(),
    ) {
        prop_assume!(len > 0);
        let rate = 100.0;
        let missing: Vec<Range<u64>> = missing.into_iter().map(|(a, n)| a..a + n).collect();
        let rows: Vec<Vec<f64>> = (0..n).map(|c| signal(seed, c, len)).collect();
        let data = data(sample_type, &rows, &missing);
        let starts: Vec<u64> = std::iter::once(0).chain(pieces.into_iter().filter(|&p| p < len)).collect();
        let timebase = Timebase::Segmented {
            rate,
            pieces: starts
                .iter()
                .enumerate()
                .map(|(k, &first)| Piece { first, start: first as f64 / rate + k as f64, rate })
                .collect(),
        };
        let ids: Vec<ChannelId> = (0..n as u32).map(ChannelId).collect();
        let channels = ids.iter().map(|id| Channel::new(format!("ch{}", id.0), GridId(0))).collect();
        let grid = Grid::new(timebase, len, segments.clone(), sample_type, ids).unwrap();
        let rec = Recording::new(opened(channels, vec![grid], vec![data.clone()])).unwrap().0;

        // Segments cut at the pieces.
        let runs: Vec<Range<u64>> = segments
            .iter()
            .flat_map(|s| {
                let mut cuts = vec![s.start];
                cuts.extend(starts.iter().copied().filter(|p| s.start < *p && *p < s.end));
                cuts.push(s.end);
                cuts.windows(2).map(|c| c[0]..c[1]).collect::<Vec<_>>()
            })
            .collect();

        let (high, low) = cutoffs;
        let bands = [band(Some(high), None), band(None, Some(low)), None, band(Some(high), Some(low))];
        let filtering = Filtering::new(&rec, |c| bands[c.0 as usize % 4]);
        let first = key(FILTERED, level, 0, 0);
        let count = len.div_ceil(first.level.tile_samples());
        let tiles = if together {
            compute_filtered(&rec, &filtering, first, 0..count).unwrap()
        } else {
            (0..count)
                .flat_map(|t| compute_filtered(&rec, &filtering, first, t..t + 1).unwrap())
                .collect()
        };
        prop_assert_eq!(tiles.len() as u64, count);
        for (t, tile) in tiles.iter().enumerate() {
            prop_assert_eq!(tile.key(), TileKey { time: t as u64, ..first });
            prop_assert_eq!(tile.channels(), n);
        }
        if level == 0 {
            for tile in &tiles {
                let raw = compute_raw(&rec, TileKey { version: SignalVersion::RAW, ..tile.key() }).unwrap();
                prop_assert_eq!(tile.valid(), raw.valid());
            }
        }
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

/// A few clipped (missing) samples don't cut the signal between them into pieces: a slow
/// wave stays through a high-pass, and only the clipped samples are missing.
#[test]
fn short_missing_stretches_are_bridged() {
    let wave = |i: usize| 100.0 * (i as f32 * 0.02 * std::f32::consts::TAU).sin();
    let clean: Vec<f32> = (0..8000).map(wave).collect();
    let mut clipped = clean.clone();
    for i in (3000..5000).step_by(10) {
        clipped[i..i + 5].fill(f32::NAN);
    }
    let rec = Recording::new(single_grid(100.0, MemData::F32(vec![clean, clipped])))
        .unwrap()
        .0;
    let filtering = Filtering::new(&rec, |_| band(Some(0.5), None));
    let tiles = compute_filtered(&rec, &filtering, key(FILTERED, 0, 0, 0), 0..2).unwrap();
    for tile in &tiles {
        let v = values(tile.data());
        for i in 0..tile.len() {
            let sample = tile.key().sample_range().start as usize + i;
            let (clean, clipped) = (v[i], v[tile.len() + i]);
            if (3000..5000).contains(&sample) && sample % 10 < 5 {
                assert!(clipped.is_nan(), "{sample}");
            } else {
                assert!(
                    (clean - clipped).abs() < 5.0,
                    "{sample}: {clipped} not {clean}"
                );
            }
        }
    }
}

/// Up to half a filter's padding of missing samples is bridged, one more ends the run, also
/// where the samples a tile is computed from start or end within them.
#[test]
fn bridges_end_at_half_the_padding() {
    let filter = Filter::new(band(Some(0.5), None).unwrap(), 100.0).unwrap();
    let (padding, half) = (filter.padding(), filter.padding() / 2);
    let tile = TILE_LEN..2 * TILE_LEN;
    let gaps: Vec<Range<u64>> = [half, half + 1]
        .into_iter()
        .flat_map(|n| {
            [
                tile.start - padding - 1,
                tile.start - padding - n + 1,
                tile.start - n / 2,
                tile.start + 1000,
                tile.end - n / 2,
                tile.end + padding - n + 1,
                tile.end + padding - 1,
            ]
            .map(|start| start..start + n)
        })
        .collect();
    let len = 3 * TILE_LEN;
    // The first channel is complete.
    let rows: Vec<Vec<f32>> = (0..=gaps.len())
        .map(|c| {
            let mut row: Vec<f32> = signal(3, c, len).iter().map(|&x| x as f32).collect();
            if let Some(gap) = c.checked_sub(1).map(|k| &gaps[k]) {
                row[gap.start as usize..gap.end as usize].fill(f32::NAN);
            }
            row
        })
        .collect();
    let data = MemData::F32(rows);
    let rec = Recording::new(single_grid(100.0, data.clone())).unwrap().0;
    let filtering = Filtering::new(&rec, |_| band(Some(0.5), None));
    let tile = compute_filtered(&rec, &filtering, key(FILTERED, 0, 0, 1), 1..2)
        .unwrap()
        .remove(0);
    for row in 0..=gaps.len() {
        let want = reference(&filter, &data, row, std::slice::from_ref(&(0..len)), len);
        check(&tile, row, &want, 1.0).unwrap();
    }
}

/// Stim channels, irregular grids and rates too low for the band stay unfiltered, and equal
/// bands make equal filterings.
#[test]
fn channels_that_cannot_be_filtered() {
    let times: Vec<f64> = (0..100).map(|i| f64::from(i * i)).collect();
    let table = TimeTable::new(&times, 10_000.0).unwrap();
    let rate = |rate| Timebase::Regular { rate, start: 0.0 };
    let one = |timebase, id| {
        Grid::continuous(timebase, 100, SampleType::I16, vec![ChannelId(id)]).unwrap()
    };
    let grids = vec![
        Grid::continuous(
            rate(250.0),
            100,
            SampleType::I16,
            vec![ChannelId(0), ChannelId(1)],
        )
        .unwrap(),
        one(rate(50.0), 2),
        one(
            Timebase::Irregular {
                rate: 1.0,
                hold: false,
                times: Arc::new(table),
            },
            3,
        ),
    ];
    let mut channels: Vec<Channel> = [0, 0, 1, 2]
        .iter()
        .enumerate()
        .map(|(c, &g)| Channel::new(format!("ch{c}"), GridId(g)))
        .collect();
    channels[1].kind = ChannelKind::STIM;
    channels[0].gain = 0.5;
    channels[0].offset = 1e6;
    let row = |n| MemData::I16(vec![vec![0; 100]; n]);
    let rec = Recording::new(opened(channels, grids, vec![row(2), row(1), row(1)]))
        .unwrap()
        .0;

    let low = Filtering::new(&rec, |_| band(None, Some(40.0)));
    let filtered: Vec<bool> = (0..4).map(|c| low.filter(ChannelId(c)).is_some()).collect();
    assert_eq!(filtered, [true, false, false, false]);
    let first = ChannelId(0);
    assert_eq!(low.tile_scaling(first, rec.channel(first)), (0.5, 1e6));
    // Above half of the second grid's rate: only the high-pass is left there.
    let both = Filtering::new(&rec, |_| band(Some(1.0), Some(40.0)));
    assert_eq!(
        both.filter(ChannelId(2)).unwrap().band(),
        Band::new(Some(1.0), None).unwrap()
    );
    assert_eq!(both.tile_scaling(first, rec.channel(first)), (0.5, 0.0));
    let stim = ChannelId(1);
    assert_eq!(
        both.tile_scaling(stim, rec.channel(stim)),
        rec.channel(stim).tile_scaling()
    );

    assert_eq!(
        low,
        Filtering::new(&rec, |c| (c.0 != 1)
            .then(|| Band::new(None, Some(40.0)).unwrap()))
    );
    assert_ne!(low, both);
    assert!(Filtering::new(&rec, |_| None).is_empty() && !low.is_empty());
}

/// 3 int32 channels at 1 kHz with a gap, about 20 min.
pub fn recording() -> Opened {
    let len = 300 * TILE_LEN;
    let ids: Vec<ChannelId> = (0..3).map(ChannelId).collect();
    let channels = (0..3)
        .map(|c| Channel::new(format!("ch{c}"), GridId(0)))
        .collect();
    let grid = Grid::new(
        Timebase::Regular {
            rate: 1000.0,
            start: 0.0,
        },
        len,
        vec![0..50_000, 60_000..len],
        SampleType::I32,
        ids,
    )
    .unwrap();
    let rows: Vec<Vec<f64>> = (0..3).map(|c| signal(9, c, len)).collect();
    opened(
        channels,
        vec![grid],
        vec![data(SampleType::I32, &rows, &[])],
    )
}

fn service(opened: Opened, workers: usize) -> TileService {
    let rec = Arc::new(Recording::new(opened).unwrap().0);
    let options = ServiceOptions {
        workers,
        ..ServiceOptions::new(PyramidStore::Memory)
    };
    TileService::new(rec, options, || {}).unwrap()
}

/// The service computes filtered tiles beside raw ones, neighbors from one read, and leaves
/// levels too coarse queued without failing them.
#[test]
fn the_service_filters_neighbors_in_one_go() {
    let (opened, probe) = probed(recording());
    let service = service(opened, 1);
    let rec = Arc::clone(service.recording());
    let filtering = || Filtering::new(&rec, |c| band(Some(0.5), Some(40.0)).filter(|_| c.0 < 2));
    let version = service.filtered(filtering());
    assert_ne!(version, SignalVersion::RAW);
    assert_eq!(service.filtered(filtering()), version);
    let other = service.filtered(Filtering::new(&rec, |_| band(Some(1.0), None)));
    assert!(other != version && other != SignalVersion::RAW);
    assert_eq!(
        service.filtered(Filtering::new(&rec, |_| None)),
        SignalVersion::RAW
    );
    assert_eq!(*service.filtering(version).unwrap(), filtering());
    assert!(service.filtering(SignalVersion::RAW).is_none());

    wait_until("the build", || service.progress().complete);
    let fine: Vec<TileKey> = (20..28)
        .map(|t| key(version, 0, 0, t))
        .chain([
            key(version, 1, 0, 0),
            key(version, 1, 0, 1),
            key(SignalVersion::RAW, 0, 0, 20),
        ])
        .collect();
    let coarse = key(version, 2, 0, 0);
    service.submit(1, std::iter::once(coarse).chain(fine.iter().copied()));
    wait_until("the tiles", || {
        fine.iter().all(|k| service.cache().contains(k))
    });
    assert!(!service.cache().contains(&coarse));
    assert!(service.failures().is_empty());
    for &k in &fine {
        let want = if k.version == SignalVersion::RAW {
            compute_raw(&rec, k).unwrap()
        } else {
            compute_filtered(&rec, &filtering(), k, k.time..k.time + 1)
                .unwrap()
                .remove(0)
        };
        let got = service.cache().get(&k).unwrap();
        assert_eq!(got.valid(), want.valid());
        for (a, b) in values(got.data()).into_iter().zip(values(want.data())) {
            assert!(
                a == b || (a - b).abs() < 2.0 || (a.is_nan() && b.is_nan()),
                "{k:?}: {a} not {b}"
            );
        }
    }
    // 8 level-0 tiles in stretches of 4 (16 s at 1 kHz).
    let reads = probe.worker_reads();
    let level0 = reads
        .iter()
        .filter(|r| r.range.end - r.range.start < 50_000)
        .count();
    assert!(level0 <= 4, "{reads:?}");

    let past = key(version, 0, 0, 300);
    let (block, unknown) = (key(version, 0, 1, 0), key(SignalVersion(9), 0, 0, 0));
    service.submit(2, [past, block, unknown]);
    wait_until("the failures", || service.failures().len() == 3);
    for (k, error) in service.failures() {
        let expected = match *error {
            TileError::PastEnd { .. } => past,
            TileError::UnknownBlock(_) => block,
            TileError::UnknownVersion(_) => unknown,
            ref other => panic!("{other}"),
        };
        assert_eq!(k, expected);
    }
}

/// With a cutoff so low that a stretch takes much memory, one worker filters at a time,
/// while the others go on with the rest.
#[test]
fn heavy_filters_run_one_at_a_time() {
    let (opened, probe) = probed(recording());
    let service = service(opened, 3);
    let rec = Arc::clone(service.recording());
    wait_until("the build", || service.progress().complete);
    let versions = [0.01, 0.011].map(|f| {
        service.filtered(Filtering::new(&rec, |c| {
            band(Some(f), None).filter(|_| c.0 == 0)
        }))
    });
    probe.hold();
    let keys = [
        key(versions[0], 0, 0, 150),
        key(versions[1], 0, 0, 150),
        key(SignalVersion::RAW, 0, 0, 150),
    ];
    service.submit(1, keys);
    probe.wait_held(2);
    std::thread::sleep(Duration::from_millis(50));
    let raw_and_one = probe.held();
    probe.release();
    assert_eq!(raw_and_one, 2);
    wait_until("the tiles", || {
        keys.iter().all(|k| service.cache().contains(k))
    });
}
