//! The value under the pointer against brute force over the samples.

use std::sync::OnceLock;

use crate::common::{Fixture, Rng, channel, f32_rows, grid, i16_rows, i32_rows, walk};
use kymo::signal::Signal;
use kymo::ui::readout::{Extremes, Reading, extremes, read};
use kymo_core::tile::{
    Level, SignalVersion, TileCache, TileKey, View, level_for, max_level, tiles_for_view,
};
use kymo_core::{ChannelId, ChannelKind, SampleType};

const FAST: u64 = 150_000;
const SLOW: u64 = 40_000;

/// 34 int16 channels at 1000 Hz (two channel blocks) with a gap, and two float channels at
/// 250 Hz with NaNs, one with a negative gain.
fn fixture() -> &'static Fixture {
    static FIXTURE: OnceLock<Fixture> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let mut rng = Rng::new(7);
        let fast: Vec<Vec<f64>> = (0..34)
            .map(|_| walk(&mut rng, FAST as usize, 300.0, -30000.0, 30000.0))
            .collect();
        let mut slow: Vec<Vec<f64>> = (0..2)
            .map(|_| walk(&mut rng, SLOW as usize, 0.5, -100.0, 100.0))
            .collect();
        for row in &mut slow {
            for i in (0..SLOW as usize).step_by(997) {
                row[i] = f64::NAN;
            }
        }
        let mut channels: Vec<_> = (0..34)
            .map(|i| channel(&format!("f{i}"), 0, 0.25 + f64::from(i) * 0.01, 10.0))
            .collect();
        channels.push(channel("float", 1, 1.5, -2.0));
        channels.push(channel("flipped", 1, -0.5, 100.0));
        Fixture::new(
            channels,
            vec![
                grid(
                    1000.0,
                    FAST,
                    vec![0..60_000, 70_000..FAST],
                    SampleType::I16,
                    0..34,
                ),
                grid(250.0, SLOW, vec![0..SLOW], SampleType::F32, 34..36),
            ],
            vec![i16_rows(fast), f32_rows(slow)],
        )
    })
}

fn view(time: std::ops::Range<f64>, width_px: u32, channels: &[ChannelId]) -> View {
    View {
        version: SignalVersion::RAW,
        time,
        width_px,
        channels: channels.to_vec(),
    }
}

/// What the channel shows at `time`, from the samples: the nearest sample at level 0
/// (the earlier one on a tie), else the extremes of the bucket of `level` holding `time`.
fn expected(fx: &Fixture, id: ChannelId, level: Level, time: f64) -> Option<Reading> {
    let grid = fx.grid_of(id);
    let last = grid.len() - 1;
    if level == Level::RAW {
        if time < grid.time_of(0) || time > grid.time_of(last) {
            return None;
        }
        let nearest = (0..=last)
            .min_by(|&a, &b| {
                let (da, db) = (
                    (grid.time_of(a) - time).abs(),
                    (grid.time_of(b) - time).abs(),
                );
                da.total_cmp(&db)
            })
            .unwrap();
        return fx.physical(id, nearest).map(Reading::Value);
    }
    let s = grid.sample_at(time);
    if s > last || time < grid.time_of(0) {
        return None;
    }
    let bucket = level.bucket_len();
    let first = s / bucket * bucket;
    let values: Vec<f64> = (first..(first + bucket).min(grid.len()))
        .filter_map(|i| fx.physical(id, i))
        .collect();
    (!values.is_empty()).then(|| Reading::Range {
        min: values.iter().copied().fold(f64::INFINITY, f64::min),
        max: values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
    })
}

#[test]
fn readings_match_the_samples_at_every_zoom() {
    let fx = fixture();
    let mut rng = Rng::new(11);
    let duration = fx.recording.duration();
    let mut levels = std::collections::BTreeSet::new();
    for case in 0..400 {
        let id = ChannelId((rng.next() % 36) as u32);
        let span = (duration * 10f64.powf(-4.0 * rng.uniform())).max(0.01);
        let start = rng.uniform() * (duration - span);
        let width = 200 + (rng.next() % 2000) as u32;
        let v = view(start..start + span, width, &[id]);
        // As in the viewer, finer tiles are cached too (the prefetch's level below, and
        // level 0 from earlier views); the reading still comes from the view's level.
        let finer = |w: u32| tiles_for_view(&fx.recording, &view(v.time.clone(), w, &[id]));
        let cache = fx.cache(
            tiles_for_view(&fx.recording, &v)
                .into_iter()
                .chain(finer(width * 4))
                .chain(finer(1_000_000)),
        );
        let level = level_for(fx.grid_of(id), &v);
        levels.insert(level);
        // Times on screen, a sample's own time, and a little outside the recording.
        let time = match case % 4 {
            0 => {
                let grid = fx.grid_of(id);
                let first = grid.sample_at(start) + 1;
                let n = grid.sample_at(start + span).saturating_sub(first).max(1);
                grid.time_of(first + rng.next() % n).min(start + span)
            }
            3 if case % 40 == 3 => duration + 1.0,
            _ => start + rng.uniform() * span,
        };
        let got = read(&fx.recording, &cache, &Signal::default(), &v, id, time);
        let want = expected(fx, id, level, time);
        assert_eq!(
            got, want,
            "channel {id:?} at {time} s in {:?}, level {level:?}",
            v.time
        );
    }
    assert!(levels.len() >= 3, "levels {levels:?}");
}

#[test]
fn a_coarser_tile_stands_in_and_nothing_cached_reads_nothing() {
    let fx = fixture();
    let id = ChannelId(3);
    let grid = fx.grid_of(id);
    let v = view(10.0..12.0, 1000, &[id]);
    assert_eq!(level_for(grid, &v), Level::RAW);
    let time = 11.0;
    assert_eq!(
        read(
            &fx.recording,
            &TileCache::new(1 << 30),
            &Signal::default(),
            &v,
            id,
            time
        ),
        None
    );

    // Only the top level is cached: its bucket is what the trace area shows.
    let top = max_level(grid.len());
    let key = TileKey {
        level: top,
        time: 0,
        ..tiles_for_view(&fx.recording, &v)[0]
    };
    let cache = fx.cache([key]);
    let got = read(&fx.recording, &cache, &Signal::default(), &v, id, time);
    assert_eq!(got, expected(fx, id, top, time));
    assert!(matches!(got, Some(Reading::Range { .. })), "{got:?}");
}

#[test]
fn gaps_and_nans_read_nothing() {
    let fx = fixture();
    let gap = ChannelId(0);
    let v = view(64.0..66.0, 1000, &[gap]);
    let cache = fx.cache(tiles_for_view(&fx.recording, &v));
    assert_eq!(
        read(&fx.recording, &cache, &Signal::default(), &v, gap, 65.0),
        None
    );

    let float = ChannelId(34);
    let grid = fx.grid_of(float);
    let nan = grid.time_of(997 * 5);
    let v = view(nan - 0.5..nan + 0.5, 1000, &[float]);
    let cache = fx.cache(tiles_for_view(&fx.recording, &v));
    assert_eq!(
        read(&fx.recording, &cache, &Signal::default(), &v, float, nan),
        None
    );
    assert!(
        read(
            &fx.recording,
            &cache,
            &Signal::default(),
            &v,
            float,
            nan + 1.0 / 250.0
        )
        .is_some()
    );
}

/// The extremes of `range` from the samples, gaps and NaN left out.
fn brute_extremes(fx: &Fixture, id: ChannelId, range: std::ops::Range<u64>) -> Option<(f64, f64)> {
    range
        .filter_map(|i| fx.physical(id, i))
        .fold(None, |acc, v| {
            Some(acc.map_or((v, v), |(lo, hi): (f64, f64)| (lo.min(v), hi.max(v))))
        })
}

#[test]
fn extremes_match_the_samples_and_wait_for_every_tile() {
    let fx = fixture();
    let mut rng = Rng::new(23);
    for case in 0..300 {
        let id = ChannelId((rng.next() % 36) as u32);
        let len = fx.grid_of(id).len();
        // Short and long ranges, at the edges too, some past the end.
        let n = (len as f64 * 10f64.powf(-5.0 * rng.uniform())) as u64;
        let start = match case % 5 {
            0 => 0,
            1 => len.saturating_sub(n),
            _ => rng.next() % len,
        };
        let range = start..start + n + u64::from(case % 7 == 0) * 10;
        let none = TileCache::new(1 << 30);
        let Extremes::Missing(keys) =
            extremes(&fx.recording, &none, &Signal::default(), id, range.clone())
        else {
            // Nothing to read: an empty range.
            assert!(range.start.min(len) >= range.end.min(len), "{range:?}");
            continue;
        };
        // Every tile asked for once; with all but one cached, still missing.
        let unique: std::collections::BTreeSet<_> = keys.iter().collect();
        assert_eq!(unique.len(), keys.len(), "{keys:?}");
        if keys.len() > 1 {
            let partial = fx.cache(keys[1..].iter().copied());
            let got = extremes(
                &fx.recording,
                &partial,
                &Signal::default(),
                id,
                range.clone(),
            );
            assert_eq!(got, Extremes::Missing(vec![keys[0]]), "{range:?}");
        }
        let cache = fx.cache(keys.iter().copied());
        let got = extremes(&fx.recording, &cache, &Signal::default(), id, range.clone());
        let want = brute_extremes(fx, id, range.start..range.end.min(len));
        assert_eq!(got, Extremes::Ready(want), "channel {id:?} over {range:?}");
    }
    // Within a gap: no value, once its tiles are there.
    let gap = ChannelId(0);
    let range = 61_000..69_000;
    let Extremes::Missing(keys) = extremes(
        &fx.recording,
        &TileCache::new(1 << 30),
        &Signal::default(),
        gap,
        range.clone(),
    ) else {
        panic!("tiles needed");
    };
    let cache = fx.cache(keys);
    assert_eq!(
        extremes(&fx.recording, &cache, &Signal::default(), gap, range),
        Extremes::Ready(None)
    );
}

#[test]
fn readings_relative_to_a_baseline() {
    assert_eq!(
        Reading::Value(-20_990.5).relative_to(-21_000.0),
        Reading::Value(9.5)
    );
    assert_eq!(
        Reading::Range { min: 3.0, max: 7.5 }.relative_to(2.5),
        Reading::Range { min: 0.5, max: 5.0 }
    );
    assert_eq!(Reading::Value(4.0).relative_to(0.0), Reading::Value(4.0));
}

/// A stim channel with a trigger mask reads its codes as they are: without the bits above
/// the mask, and without its gain and offset.
#[test]
fn stim_channels_read_their_codes() {
    let len = 60_000u64;
    let mut stim = channel("Status", 0, 2.0, 1e6);
    stim.kind = ChannelKind::STIM;
    stim.trigger_mask = Some(0xffff);
    // Code 0, 85, 170 or 255 per second, over status bits.
    let code = |i: u64| (i / 100 % 4 * 85) as i32;
    let raw = (0..len).map(|i| f64::from((1 << 20) | code(i))).collect();
    let fx = Fixture::new(
        vec![stim],
        vec![grid(100.0, len, vec![0..len], SampleType::I32, 0..1)],
        vec![i32_rows(vec![raw])],
    );
    let id = ChannelId(0);
    // Samples, then buckets.
    for (span, width) in [(10.0, 1000), (600.0, 500)] {
        let v = view(0.0..span, width, &[id]);
        let cache = fx.cache(tiles_for_view(&fx.recording, &v));
        let time = 0.35 * span;
        let got = read(&fx.recording, &cache, &Signal::default(), &v, id, time).unwrap();
        let level = level_for(fx.grid_of(id), &v);
        let sample = (time * 100.0).round() as u64;
        let want = if level == Level::RAW {
            Reading::Value(f64::from(code(sample)))
        } else {
            let bucket = level.bucket_len();
            let first = sample / bucket * bucket;
            let codes: Vec<i32> = (first..first + bucket).map(code).collect();
            Reading::Range {
                min: f64::from(*codes.iter().min().unwrap()),
                max: f64::from(*codes.iter().max().unwrap()),
            }
        };
        assert_eq!(got, want, "{span} s");
    }
}

/// Readings show each type's unit as MNE does, converted from the channel's own unit when
/// it measures the same quantity; other channels keep their own unit.
#[test]
fn readings_show_each_types_unit() {
    use kymo::ui::readout::display_unit;
    use kymo_core::Unit;
    let cases: [(ChannelKind, &str, &str, f64); 19] = [
        (ChannelKind::MAG, "T", "fT", 1e15),
        (ChannelKind::MAG, "pT", "fT", 1e3),
        (ChannelKind::REF_MEG, "T", "fT", 1e15),
        (ChannelKind::REF_MEG, "T/m", "fT/cm", 1e13),
        (ChannelKind::GRAD, "T/m", "fT/cm", 1e13),
        (ChannelKind::GRAD, "fT/cm", "fT/cm", 1.0),
        (ChannelKind::EEG, "V", "\u{b5}V", 1e6),
        (ChannelKind::EEG, "uV", "\u{b5}V", 1.0),
        (ChannelKind::EOG, "mV", "\u{b5}V", 1e3),
        (ChannelKind::BIO, "\u{3bc}V", "\u{b5}V", 1.0),
        (ChannelKind::SEEG, "uV", "mV", 1e-3),
        // Types of their own whose own quantity is voltage.
        (ChannelKind::named("HEOG"), "mV", "\u{b5}V", 1e3),
        (ChannelKind::named("SaO2"), "V", "\u{b5}V", 1e6),
        // A type kymo doesn't know keeps its unit.
        (ChannelKind::named("Gaze"), "mV", "mV", 1.0),
        // Units of another quantity, or none MNE has for the type: kept.
        (ChannelKind::EEG, "AU", "AU", 1.0),
        (ChannelKind::BIO, "%", "%", 1.0),
        (ChannelKind::RESP, "mV", "mV", 1.0),
        (ChannelKind::MISC, "V", "V", 1.0),
        (ChannelKind::STIM, "Boolean", "", 1.0),
    ];
    for (kind, unit, label, factor) in cases {
        let (got, f) = display_unit(&kind, &Unit::from_label(unit));
        assert_eq!(got, label, "{kind:?} in {unit}");
        assert!(
            (f - factor).abs() <= 1e-9 * factor,
            "{kind:?} in {unit}: {f}"
        );
    }
}
