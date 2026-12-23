//! Filtered traces: what a frame is made of, against every channel filtered whole, and the
//! viewer's readings, centering, waiting and switching.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use std::path::PathBuf;
use std::time::Duration;

use crate::common::{Fixture, HATCH, Rng, WHITE, channel, f32_rows, grid, i32_rows, walk};
use crate::render::gpu;
use crate::ui::{
    SIZE, at_time, builder, change_type, channel_named, command, first_row, measured_numbers,
    options, ready, samples_of, settled_details, settled_measurement, shift_drag, step_until,
    typed_preset, viewer, window,
};
use eframe::egui::{Key, Modifiers};
use egui_kittest::Harness;
use kymo::app::{KymoApp, Options};
use kymo::filters::TypeFilters;
use kymo::render::{Frame, Native, Row, Scene};
use kymo::scale::{fit, window_edges};
use kymo::settings::{OFF, Settings};
use kymo::signal::{Picture, Signal};
use kymo::types::TypeSettings;
use kymo::ui::gpu::Gpu;
use kymo::ui::minimap;
use kymo::view::ViewState;
use kymo::viewer::{OVERVIEW_WAIT, SWITCH_WAIT};
use kymo_core::filter::{Band, Filter, Filtering};
use kymo_core::pyramid::{FilteredBuilder, Spread};
use kymo_core::tile::{Level, SignalVersion, TileCache, TileData, View, compute_filtered};
use kymo_core::tile::{MAX_FILTERED_LEVEL, max_level, query, tiles_for_view};
use kymo_core::{ChannelId, ChannelKind, Recording, SampleType};
use kymo_testgen::{ChannelSpec, Format, Spec, TempDir, TempFile};
use proptest::prelude::*;

fn band(high_pass: Option<f64>, low_pass: Option<f64>) -> Band {
    Band::new(high_pass, low_pass).unwrap()
}

const RATE: f64 = 250.0;
const LEN: u64 = 40_000;

/// 34 channels in two blocks far off 0: EEG, but every fifth is EOG, every seventh misc, and
/// one stim.
struct Filtered {
    fx: Fixture,
    filtering: Arc<Filtering>,
    signal: Signal,
    /// By channel, its values as shown: filtered whole where it is filtered.
    values: Vec<Vec<f64>>,
    /// By channel, about the middle of what is recorded.
    means: Vec<f64>,
}

fn filtered() -> &'static Filtered {
    static FILTERED: OnceLock<Filtered> = OnceLock::new();
    FILTERED.get_or_init(|| {
        let mut rng = Rng::new(11);
        let rows: Vec<Vec<f64>> = (0..34)
            .map(|c| {
                let at = 1e6 + 1e5 * f64::from(c);
                walk(&mut rng, LEN as usize, 300.0, at - 3e4, at + 3e4)
            })
            .collect();
        let channels = (0..34)
            .map(|c| {
                let mut ch = channel(&format!("C{c}"), 0, 0.1, 5000.0);
                ch.kind = match c {
                    3 => ChannelKind::STIM,
                    c if c % 5 == 0 => ChannelKind::EOG,
                    c if c % 7 == 0 => ChannelKind::MISC,
                    _ => ChannelKind::EEG,
                };
                ch
            })
            .collect();
        let whole = 0..LEN;
        let grids = vec![grid(RATE, LEN, vec![whole], SampleType::I32, 0..34)];
        let fx = Fixture::new(channels, grids, vec![i32_rows(rows)]);
        let rec = &fx.recording;
        let bands = |c: ChannelId| match &rec.channel(c).kind {
            k if *k == ChannelKind::EEG => Some(band(Some(1.0), Some(40.0))),
            // Keeps the offset.
            k if *k == ChannelKind::EOG => Some(band(None, Some(10.0))),
            _ => None,
        };
        let filtering = Arc::new(Filtering::new(rec, bands));
        let values = (0..34)
            .map(|c| {
                let id = ChannelId(c);
                let raw: Vec<f64> = (0..LEN).map(|i| fx.physical(id, i).unwrap()).collect();
                let filter = bands(id)
                    .filter(|_| rec.channel(id).kind != ChannelKind::STIM)
                    .and_then(|b| Filter::new(b, RATE));
                match filter {
                    Some(filter) => {
                        let samples: Vec<[f64; 1]> = raw.iter().map(|&x| [x]).collect();
                        let out = filter.apply(LEN, 0..LEN, &samples);
                        out.into_iter().map(|[x]| x).collect()
                    }
                    None => raw,
                }
            })
            .collect();
        let means = (0..34)
            .map(|c| {
                let (lo, hi) = fx.extent(ChannelId(c));
                (lo + hi) / 2.0 + 7.0
            })
            .collect();
        let signal = Signal::new(SignalVersion(1), Arc::clone(&filtering));
        Filtered {
            fx,
            filtering,
            signal,
            values,
            means,
        }
    })
}

/// What a frame draws of one item of a channel: the y range, and whether it is faded.
type Item = (f64, f64, bool);

/// Every item `frame` draws, by channel, level and index within the recording.
fn items(fx: &Fixture, frame: &Frame) -> BTreeMap<(ChannelId, u8, u64), Vec<Item>> {
    let mut items: BTreeMap<_, Vec<Item>> = BTreeMap::new();
    for draw in &frame.draws {
        let tile = &draw.part.tile;
        let key = tile.key();
        let block = key.block.channels(fx.recording.grid(key.block.grid));
        for ch in &draw.channels {
            for item in draw.part.items.clone() {
                let (lo, hi) = tile.extremes(ch.row as usize, item as usize);
                let native = |v: f64| match tile.data() {
                    TileData::F32(_) => Native::Float(v as f32),
                    _ => Native::Int(v as i32),
                };
                let y = |v: f64| f64::from(ch.coefficients.y(native(v)).unwrap());
                let index = key.sample_range().start / key.level.bucket_len() + u64::from(item);
                items
                    .entry((block[ch.row as usize], key.level.get(), index))
                    .or_default()
                    .push((y(lo), y(hi), ch.color != WHITE));
            }
        }
    }
    items
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// Whatever tiles there are: filtered channels are drawn filtered where their tiles are,
    /// and as recorded, faded and around their own mean, where only the recorded ones are.
    /// The other channels, in the same blocks, are drawn as recorded.
    #[test]
    fn frames_show_filtered_values_or_faded_ones(
        seed in any::<u64>(),
        start in 0.0..100.0f64,
        span in prop_oneof![2.0..20.0f64, 100.0..160.0f64],
        have in 0.0..=1.0f64,
    ) {
        let Filtered { fx, filtering, signal, values, means } = filtered();
        let rec = &fx.recording;
        let channels: Vec<ChannelId> = (0..34).map(ChannelId).collect();
        let time = start.min(160.0 - span)..start.min(160.0 - span) + span;
        let view = View { version: SignalVersion::RAW, time: time.clone(), width_px: 1000, channels };
        // Each tile is there or not.
        let mut rng = Rng::new(seed);
        let cache = TileCache::new(usize::MAX);
        for (k, view) in signal.views(&view).iter().enumerate() {
            for key in tiles_for_view(rec, view) {
                prop_assert!(key.level <= Level::new(1).unwrap());
                if k == 1 && rng.uniform() < have {
                    let times = key.time..key.time + 1;
                    let tile = compute_filtered(rec, filtering, key, times).unwrap().remove(0);
                    cache.insert(Arc::new(tile));
                }
                let raw = kymo_core::tile::TileKey { version: SignalVersion::RAW, ..key };
                cache.insert(fx.tile(raw).unwrap());
            }
        }

        let mean = |c: ChannelId| means[c.0 as usize];
        let scene = Scene {
            rows: view.channels.iter().map(|&c| Row {
                channel: c,
                center: 100.0,
                height: 200.0,
                px_per_unit: 0.05,
                baseline: if signal.high_passed(c) { 0.0 } else { mean(c) },
                offset_removed: false,
                color: WHITE,
                clip: false,
            }).collect(),
            time: time.clone(),
            size: [1000, 200],
            hatch: HATCH,
            antialias: false,
            trace_width: 1.0,
        };
        let picture = Picture::of(rec, &view, signal, &cache);
        let frame = picture.frame(rec, &scene, signal, mean);
        let drawn = items(fx, &frame);

        let level = kymo_core::tile::level_for(rec.grid(kymo_core::GridId(0)), &view);
        let samples = kymo_core::tile::drawn_samples(rec.grid(kymo_core::GridId(0)), level, &time);
        let bucket = level.bucket_len();
        for &c in &view.channels {
            for index in samples.start / bucket..samples.end.div_ceil(bucket) {
                let found = drawn.get(&(c, level.get(), index));
                // The line to a sample left of the screen isn't drawn where the filtered and
                // the faded signal meet, and a tile that starts in the last column leaves it
                // to the tile before.
                let at = (index * bucket) as f64 / RATE;
                let left = level == Level::RAW && at < time.start;
                let beyond = left || at >= time.end - span / 1000.0;
                if beyond && found.is_none() {
                    continue;
                }
                prop_assert_eq!(found.map(Vec::len), Some(1), "{:?} {}", c, index);
                let (a, b, faded) = found.unwrap()[0];
                let there = signal.filters(c) && {
                    let tile = index / kymo_core::tile::TILE_LEN;
                    cache.contains(&kymo_core::tile::TileKey {
                        version: signal.version_of(c),
                        level,
                        block: kymo_core::tile::ChannelBlock {
                            grid: kymo_core::GridId(0),
                            index: c.0 / 32,
                        },
                        time: tile,
                    })
                };
                prop_assert_eq!(faded, signal.filters(c) && !there);
                let samples = index * bucket..((index + 1) * bucket).min(LEN);
                let shown = samples.map(|i| if faded {
                    fx.physical(c, i).unwrap() - mean(c)
                } else {
                    let zero = if signal.high_passed(c) { 0.0 } else { mean(c) };
                    values[c.0 as usize][i as usize] - zero
                });
                let (lo, hi) = shown.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| (l.min(v), h.max(v)));
                let y = |v: f64| 100.0 - 0.05 * v;
                prop_assert!((a - y(lo)).abs() < 0.02 && (b - y(hi)).abs() < 0.02,
                    "{:?} {}: {} {} for {} {}", c, index, a, b, y(lo), y(hi));
            }
        }
        // Everything is drawn from something, so nothing is hatched as loading.
        prop_assert!(frame.hatches.is_empty());
        prop_assert_eq!(picture.missing() == 0, picture.faded.draw.is_empty());
    }
}

/// A recording like `rec` whose samples are `values`, in floats.
fn holding(rec: &Recording, values: &[Vec<f64>]) -> Fixture {
    let channels: Vec<_> = (0..34)
        .map(|c| {
            let mut ch = channel(&format!("C{c}"), 0, 1.0, 0.0);
            ch.kind = rec.channel(ChannelId(c)).kind.clone();
            ch
        })
        .collect();
    let whole = 0..LEN;
    let grids = vec![grid(RATE, LEN, vec![whole], SampleType::F32, 0..34)];
    Fixture::new(channels, grids, vec![f32_rows(values.to_vec())])
}

/// The tiles `view` needs of `signal`, recorded and filtered.
fn tiles_of(filtered: &Filtered, view: &View) -> TileCache {
    let Filtered {
        fx,
        filtering,
        signal,
        ..
    } = filtered;
    let [raw, wanted] = signal.views(view);
    let cache = fx.cache(tiles_for_view(&fx.recording, &raw));
    for key in tiles_for_view(&fx.recording, &wanted) {
        let times = key.time..key.time + 1;
        let tile = compute_filtered(&fx.recording, filtering, key, times).unwrap();
        cache.insert(Arc::new(tile.into_iter().next().unwrap()));
    }
    cache
}

/// On screen, filtered channels of an integer recording look as if the file held their
/// filtered values, lines and envelopes, and the others as recorded.
#[test]
fn filtered_traces_are_drawn_as_their_values() {
    let Some(gpu) = gpu() else {
        return;
    };
    let filtered = filtered();
    let Filtered {
        fx, signal, values, ..
    } = filtered;
    let rec = &fx.recording;
    let holding = holding(rec, values);
    let mut renderer = gpu.renderer();
    for (id, span) in [(1, 0.5), (1, 60.0), (5, 2.0), (5, 150.0), (7, 60.0)] {
        let c = ChannelId(id);
        let mut scene = holding.scene(c, 3.0..3.0 + span, [600, 200]);
        scene.antialias = true;
        let view = View {
            version: SignalVersion::RAW,
            time: scene.time.clone(),
            width_px: 600,
            channels: vec![c],
        };
        let picture = Picture::of(rec, &view, signal, &tiles_of(filtered, &view));
        assert_eq!(picture.missing(), 0);
        let got = gpu.render(&mut renderer, &picture.frame(rec, &scene, signal, |_| 0.0));
        renderer.clear();
        let cache = holding.cache(tiles_for_view(&holding.recording, &view));
        let truth = query(&holding.recording, &view, &cache);
        let frame = Frame::new(&holding.recording, &scene, &truth);
        let want = gpu.render(&mut renderer, &frame);
        renderer.clear();
        let mut lit = 0;
        for (x, y) in (0..600).flat_map(|x| (0..200).map(move |y| (x, y))) {
            let (a, b) = (got.at(x, y), want.at(x, y));
            lit += usize::from(b[3] > 0);
            let off = a.iter().zip(b).map(|(a, b)| a.abs_diff(b)).max().unwrap();
            assert!(
                off <= 6,
                "{c:?} over {span} s at {x}, {y}: {a:?}, not {b:?}"
            );
        }
        assert!(lit > 600, "{lit}");
    }
}

/// Auto Scale and the edge markers go by the filtered values: as for a recording that holds
/// them.
#[test]
fn scale_and_edges_go_by_filtered_values() {
    let filtered = filtered();
    let Filtered {
        fx, signal, values, ..
    } = filtered;
    let rec = &fx.recording;
    let holding = holding(rec, values);

    for span in [8.0, 150.0] {
        let mut view = ViewState::with_defaults(rec, span, 34);
        view.set_amplitudes(Default::default(), false);
        let tiles = view.tile_view(1000);
        let cache = tiles_of(filtered, &tiles);
        let picture = Picture::of(rec, &tiles, signal, &cache);
        assert_eq!(picture.missing(), 0);
        let raw = Signal::default();
        let truth = holding.cache(tiles_for_view(&holding.recording, &tiles));
        let truth = query(&holding.recording, &tiles, &truth);

        let got = fit(rec, &view, signal, &picture.drawn(), 1000);
        let want = fit(&holding.recording, &view, &raw, &truth, 1000);
        assert!(got.len() >= 3 && got.len() == want.len());
        for (group, amplitude) in &got {
            let want = want[group];
            assert!(
                (amplitude - want).abs() <= 1e-3 * want,
                "{group:?} at {span} s: {amplitude}, not {want}"
            );
        }

        // Rows centered on, above and below what each channel shows.
        let shown = 0..(span * RATE) as usize;
        let mut sides = Vec::new();
        for shift in [-1.0, 0.0, 1.0] {
            let rows = (0..34)
                .map(|c| {
                    let part = &values[c][shown.clone()];
                    let lo = part.iter().copied().fold(f64::INFINITY, f64::min);
                    let hi = part.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                    let size = (hi - lo).max(1.0);
                    let center = (lo + hi) / 2.0 + shift * 2.0 * size;
                    (ChannelId(c as u32), (center, size))
                })
                .collect();
            let got = window_edges(rec, &view, signal, &picture.drawn(), &rows);
            let want = window_edges(&holding.recording, &view, &raw, &truth, &rows);
            assert_eq!(got, want);
            sides.push(got.len());
        }
        assert_eq!(sides, [34, 0, 34]);
    }
}

/// EEG filtered from 1 to 40 Hz, and EOG not.
fn eeg() -> TypeFilters {
    let mut filters = TypeFilters::default();
    filters.set(&ChannelKind::EEG, band(Some(1.0), Some(40.0)));
    filters.set(&ChannelKind::EOG, band(None, None));
    filters
}

/// Sets the cutoffs `filters` and applies them, or turns filters off without.
fn set(harness: &mut Harness<'_, KymoApp>, filters: Option<TypeFilters>) {
    let app = harness.state_mut();
    if let Some(filters) = &filters {
        let mut settings = app.settings().clone();
        settings.filters = filters.clone();
        app.set_settings(settings);
    }
    app.set_filters_on(filters.is_some());
}

/// Sets `filters` and waits until the traces show them.
fn filter(harness: &mut Harness<'_, KymoApp>, filters: Option<TypeFilters>) {
    set(harness, filters);
    harness.step();
    step_until(harness, "the filtered traces", |app| {
        app.viewer().unwrap().settled()
    });
}

/// The samples of a channel without gaps, filtered whole from 1 to 40 Hz.
fn filtered_whole(harness: &Harness<'_, KymoApp>, id: ChannelId) -> Vec<f64> {
    let rec = &viewer(harness).document().recording;
    let grid = rec.grid(rec.channel(id).grid);
    let (rate, len) = (grid.rate(), grid.len());
    let filter = Filter::new(band(Some(1.0), Some(40.0)), rate).unwrap();
    let samples: Vec<[f64; 1]> = samples_of(harness, id, 0..len)
        .into_iter()
        .map(|x| [x])
        .collect();
    let out = filter.apply(len, 0..len, &samples);
    out.into_iter().map(|[x]| x).collect()
}

/// A reading of filtered values is the filtered value, not measured from a mean, whatever
/// Remove Offset says; without filters everything is as before.
#[test]
fn readings_and_measurements_are_of_filtered_values() {
    let file = slow_eeg();
    let mut harness = window(file.path());
    ready(&mut harness);
    let id = ChannelId(0);
    let dy = first_row(&harness);
    let (from, to) = (at_time(&harness, 5.0, dy), at_time(&harness, 7.0, dy));
    shift_drag(&mut harness, from, to);
    let pos = at_time(&harness, 6.0, dy);
    let raw = (
        settled_measurement(&mut harness),
        settled_details(&mut harness, pos),
        viewer(&harness).baseline(id),
    );
    assert_ne!(raw.2, 0.0);

    let want = filtered_whole(&harness, id);
    let (a, b) = (want[500], want[700]);
    let part = &want[500..=700];
    let lo = part.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = part.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    for removes_offset in [true, false] {
        let mut settings = harness.state().settings().clone();
        settings
            .types
            .set_remove_offset(&ChannelKind::EEG, removes_offset);
        harness.state_mut().set_settings(settings);
        filter(&mut harness, Some(eeg()));
        assert!(viewer(&harness).signal().high_passed(id));
        assert_eq!(viewer(&harness).baseline(id), 0.0);
        assert!(viewer(&harness).row_values().is_empty());
        let details = settled_details(&mut harness, pos);
        let (numbers, unit) = measured_numbers(&details);
        assert_eq!(unit, "\u{b5}V");
        for (got, want) in numbers.iter().zip([a, b, b - a]) {
            assert!(
                (got - want).abs() <= 2e-3 * want.abs().max(1.0),
                "{details}: {want}"
            );
        }
        let [_, values] = settled_measurement(&mut harness);
        let ptp: f64 = values.split(' ').nth(1).unwrap().parse().unwrap();
        assert!(
            (ptp - (hi - lo)).abs() <= 1e-3 * (hi - lo),
            "{values}: {}",
            hi - lo
        );
        // The means of the recording as it is, with Remove Offset off.
        filter(&mut harness, None);
        assert_eq!(viewer(&harness).row_values().is_empty(), removes_offset);
    }
    let mut settings = harness.state().settings().clone();
    settings.types.set_remove_offset(&ChannelKind::EEG, true);
    harness.state_mut().set_settings(settings);
    filter(&mut harness, None);
    let again = (
        settled_measurement(&mut harness),
        settled_details(&mut harness, pos),
        viewer(&harness).baseline(id),
    );
    assert_eq!(again, raw);
}

/// Two channels at 100 Hz for 30 s, 21 mV below 0.
fn slow_eeg() -> TempFile {
    let mut channels = vec![
        ChannelSpec::eeg("Cz", 100, Format::Edf),
        ChannelSpec::eeg("Pz", 100, Format::Edf),
    ];
    for c in &mut channels {
        c.physical_min -= 21_000.0;
        c.physical_max -= 21_000.0;
    }
    TempFile::written(&Spec::new(Format::Edf, channels, 1.0, 30))
}

/// Two channels at 1000 Hz for 20 min, so half of it needs the overview.
fn long_eeg() -> TempFile {
    let channels = ["Cz", "Pz"].map(|label| ChannelSpec::eeg(label, 1000, Format::Edf));
    TempFile::written(&Spec::new(Format::Edf, channels.to_vec(), 1.0, 1200))
}

/// The window showing half of [`long_eeg`], centered on the mean of all of it, a frame every
/// 60th of a second.
fn zoomed_out(file: &TempFile, sidecar_dir: Option<PathBuf>) -> Harness<'static, KymoApp> {
    let path = file.path().to_owned();
    let builder = builder().with_size(SIZE).with_step_dt(1.0 / 60.0);
    let mut harness = builder.build_eframe(move |cc| {
        let mut types = TypeSettings::default();
        types.set_remove_offset(&ChannelKind::EEG, false);
        let settings = Settings {
            default_window_s: 600.0,
            types,
            ..options().settings
        };
        let options = Options {
            sidecar_dir,
            settings,
            ..options()
        };
        KymoApp::new(
            &cc.egui_ctx,
            Gpu::none("no GPU in this test"),
            options,
            Some(path),
        )
    });
    ready(&mut harness);
    harness
}

/// Zoomed out, a new filter needs its overview, which waits for the filters to be left
/// alone: the traces stay as they are for a moment, then show the recorded signal faded,
/// then the filtered one. Auto Scale waits for that.
#[test]
fn switching_keeps_the_traces_then_fades_them_until_they_are_filtered() {
    let file = long_eeg();
    let mut harness = zoomed_out(&file, None);
    let amplitude = |h: &Harness<'_, KymoApp>| viewer(h).view().channel_amplitude(ChannelId(0));
    let before = amplitude(&harness);
    let bytes = viewer(&harness).overview_bytes();
    let baseline = viewer(&harness).baseline(ChannelId(0));

    let now = |h: &Harness<'_, KymoApp>| h.ctx.input(|i| i.time);
    set(&mut harness, Some(eeg()));
    harness.step();
    let from = now(&harness);
    harness.key_press_modifiers(command(), Key::R);
    let mut seen = [0; 2];
    loop {
        // Time for the means and tiles asked for.
        std::thread::sleep(Duration::from_millis(5));
        harness.step();
        let seconds = now(&harness) - from;
        if seconds > OVERVIEW_WAIT - 0.02 {
            break;
        }
        if (seconds - SWITCH_WAIT).abs() < 0.02 {
            continue;
        }
        seen[usize::from(seconds > SWITCH_WAIT)] += 1;
        let viewer = viewer(&harness);
        let switched = seconds > SWITCH_WAIT;
        assert_eq!(viewer.signal().is_filtered(), switched, "{seconds}");
        assert_eq!(viewer.faded(), switched, "{seconds}");
        let centered = if switched { 0.0 } else { baseline };
        assert_eq!(viewer.baseline(ChannelId(0)), centered, "{seconds}");
        assert!(!viewer.settled(), "{seconds}");
        assert_eq!(viewer.overview_bytes(), bytes, "asked for at {seconds}");
        assert_eq!(amplitude(&harness), before, "{seconds}");
    }
    assert!(seen.iter().all(|&n| n > 5), "{seen:?}");
    // The status line says how far the overview is.
    let building = Cell::new(false);
    step_until(&mut harness, "the filtered overview", |app| {
        let viewer = app.viewer().unwrap();
        building.set(building.get() || viewer.status().right.starts_with("Filtering "));
        viewer.settled()
    });
    assert!(building.get());
    step_until(&mut harness, "the end of the build", |app| {
        app.viewer().unwrap().status().right.is_empty()
    });
    assert!(viewer(&harness).signal().is_filtered() && !viewer(&harness).faded());
    assert!(amplitude(&harness) != before);

    // Back at once, and to the filtered signal again, whose overview is still there.
    set(&mut harness, None);
    harness.step();
    step_until(&mut harness, "the recorded traces", |app| {
        let viewer = app.viewer().unwrap();
        assert!(!viewer.faded());
        viewer.settled()
    });
    assert!(!viewer(&harness).signal().is_filtered());
    assert_eq!(viewer(&harness).baseline(ChannelId(0)), baseline);
}

/// The overviews of the open recording and of its filtered signal both stay in the disk
/// cache, whatever its limit.
#[test]
fn the_disk_cache_keeps_the_filtered_overview() {
    let file = long_eeg();
    let dir = TempDir::new();
    let mut harness = zoomed_out(&file, Some(dir.path().to_owned()));
    let recorded = viewer(&harness).overview_bytes();
    assert_eq!(viewer(&harness).sidecar_paths().len(), 1);
    filter(&mut harness, Some(eeg()));
    // Under a temporary name until it is finished, which may be after its last tile.
    step_until(&mut harness, "the finished sidecar", |app| {
        app.viewer()
            .unwrap()
            .sidecar_paths()
            .iter()
            .all(|p| p.extension().is_some_and(|e| e == "kymo-pyramid"))
    });
    let paths = viewer(&harness).sidecar_paths();
    assert_eq!(paths.len(), 2);
    assert!(viewer(&harness).overview_bytes() > recorded);
    let mut settings = harness.state().settings().clone();
    settings.disk_cache_mb = OFF;
    harness.state_mut().set_settings(settings);
    for _ in 0..30 {
        harness.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(paths.iter().all(|p| p.exists()), "{paths:?}");
}

/// A channel given another type is filtered as that type is.
#[test]
fn a_new_type_brings_its_filter() {
    let file = typed_preset();
    let mut harness = window(file.path());
    ready(&mut harness);
    filter(&mut harness, Some(eeg()));
    let id = channel_named(&harness, "A1");
    assert!(viewer(&harness).signal().filters(id));
    change_type(&mut harness, "A1", &["EOG"]);
    step_until(&mut harness, "the traces", |app| {
        app.viewer().unwrap().settled()
    });
    let viewer = viewer(&harness);
    assert!(!viewer.signal().filters(id));
    assert!(viewer.signal().filters(channel_named(&harness, "A2")));
}

/// A high-passed row stays centered on 0, so a trace can leave it as a whole, which a marker
/// then shows; one centered on its window mean can't.
#[test]
fn high_passed_traces_beyond_their_row_are_marked() {
    let file = slow_eeg();
    let mut harness = window(file.path());
    ready(&mut harness);
    // Away from the recording's start, where a high-passed trace starts at 0.
    harness.key_press(Key::ArrowRight);
    harness.step();
    // Slow enough to stay on one side of 0 for a few samples.
    let mut slow = TypeFilters::default();
    slow.set(&ChannelKind::EEG, band(Some(0.5), Some(2.0)));
    filter(&mut harness, Some(slow));
    let mut presses = 0;
    while viewer(&harness).edges().is_empty() {
        presses += 1;
        assert!(presses < 60, "no trace left its row");
        harness.key_press_modifiers(command(), Key::Plus);
        harness.key_press_modifiers(command() | Modifiers::ALT, Key::Plus);
        harness.step();
        step_until(&mut harness, "the traces", |app| {
            app.viewer().unwrap().settled()
        });
    }
    filter(&mut harness, None);
    assert!(viewer(&harness).edges().is_empty());
}

/// While filtered channels wait for their overview, the recorded tiles that stand in for them
/// are asked for too, after theirs; not once the overview is there, nor zoomed in.
#[test]
fn recorded_tiles_are_asked_for_while_the_overview_builds() {
    // Long enough for levels only the overview has.
    let len = 200_000;
    let mut channels = vec![channel("C0", 0, 1.0, 0.0), channel("C1", 0, 1.0, 0.0)];
    channels[1].kind = ChannelKind::MISC;
    let whole = 0..len;
    let grids = vec![grid(RATE, len, vec![whole], SampleType::I32, 0..2)];
    let fx = Fixture::new(
        channels,
        grids,
        vec![i32_rows(vec![vec![0.0; len as usize]; 2])],
    );
    let rec = &fx.recording;
    let filtering = Filtering::new(rec, |c| (c.0 == 0).then(|| band(Some(1.0), None)));
    let signal = Signal::new(SignalVersion(1), Arc::new(filtering));
    let mut view = ViewState::with_defaults(rec, 800.0, 2);
    let mut asked = |overview: bool, width: u32| {
        view.set_signal(signal.clone(), overview);
        let (_, keys) = view.request(rec, width, 0).unwrap();
        let [raw, filtered] = signal.views(&view.tile_view(width));
        let needed = tiles_for_view(rec, &raw).len() + tiles_for_view(rec, &filtered).len();
        assert!(keys[..needed].iter().any(|k| k.version == signal.version()));
        let behind = keys[needed..].to_vec();
        assert!(behind.iter().all(|k| k.version == SignalVersion::RAW));
        let recorded = View {
            version: SignalVersion::RAW,
            ..filtered
        };
        (behind, tiles_for_view(rec, &recorded))
    };
    let (behind, recorded) = asked(false, 50);
    assert_eq!(behind, recorded);
    assert!(asked(true, 50).0.is_empty());
    assert!(asked(false, 4000).0.is_empty());
}

/// Shows the minimap and waits for its rows.
fn with_minimap(harness: &mut Harness<'_, KymoApp>) {
    let mut settings = harness.state().settings().clone();
    (settings.minimap, settings.minimap_signals) = (true, true);
    harness.state_mut().set_settings(settings);
    let grids = viewer(harness).document().recording.grids().len();
    step_until(harness, "the minimap's rows", |app| {
        app.viewer().unwrap().minimap().spreads_read() == grids
    });
    harness.run_steps(2);
}

/// What the minimap shows of a channel.
fn row(harness: &Harness<'_, KymoApp>, id: ChannelId) -> Vec<f32> {
    viewer(harness).minimap().levels(id).unwrap().to_vec()
}

/// What it should show of a channel of the first grid, filtered as `filters` say.
fn filtered_row(harness: &Harness<'_, KymoApp>, filters: &TypeFilters, id: ChannelId) -> Vec<f32> {
    let rec = &viewer(harness).document().recording;
    let width = row(harness, id).len() as u32;
    let kind = &rec.channel(id).kind;
    let bands = |c| (c == id).then(|| filters.band(kind));
    let filtering = Arc::new(Filtering::new(rec, bands));
    let (grid, version) = (kymo_core::GridId(0), SignalVersion(1));
    let long = max_level(rec.grid(grid).len()) > MAX_FILTERED_LEVEL;
    let pyramid = long.then(|| {
        let builder = FilteredBuilder::new(rec, grid, Arc::clone(&filtering), version);
        builder.unwrap().finish().unwrap()
    });
    let spread = Spread::read_filtered(rec, &filtering, version, grid, pyramid.as_ref());
    minimap::levels(&spread.unwrap().unwrap().columns(rec.duration(), width))
}

/// The minimap's rows show the filtered signal once its overview is there, all at once. The
/// ones before stay until then where only the cutoffs change, but not while filters were
/// off; off, the recorded ones are back at once.
#[test]
fn the_minimap_follows_the_filters() {
    let file = long_eeg();
    let mut harness = zoomed_out(&file, None);
    with_minimap(&mut harness);
    let ids = [ChannelId(0), ChannelId(1)];
    let rows = |h: &Harness<'_, KymoApp>| ids.map(|id| row(h, id));
    let shown = |h: &Harness<'_, KymoApp>| viewer(h).minimap().filtered();
    let wanted = |h: &Harness<'_, KymoApp>| viewer(h).view().signal().version();
    let recorded = rows(&harness);
    let mut slow = eeg();
    slow.set(&ChannelKind::EEG, band(None, Some(2.0)));

    // Steps until the rows are filtered as set, checking that they are `before` until then.
    let follow = |h: &mut Harness<'_, KymoApp>, before: &[Vec<f32>; 2]| {
        let mut waited = 0;
        loop {
            h.step();
            if shown(h) == Some(wanted(h)) {
                break;
            }
            assert_eq!(rows(h), *before);
            waited += 1;
            assert!(waited < 20_000);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(waited > 0);
        rows(h)
    };
    set(&mut harness, Some(eeg()));
    let fast = follow(&mut harness, &recorded);
    assert_eq!(fast, ids.map(|id| filtered_row(&harness, &eeg(), id)));
    assert!(fast != recorded);

    set(&mut harness, Some(slow.clone()));
    let slowed = follow(&mut harness, &fast);
    assert_eq!(slowed, ids.map(|id| filtered_row(&harness, &slow, id)));
    assert!(slowed != fast && slowed != recorded);

    set(&mut harness, None);
    harness.step();
    assert_eq!((shown(&harness), rows(&harness)), (None, recorded.clone()));
    // The same again is still there; other cutoffs start from the recorded rows.
    set(&mut harness, Some(slow));
    harness.step();
    assert_eq!(rows(&harness), slowed);
    set(&mut harness, None);
    harness.step();
    set(&mut harness, Some(eeg()));
    assert_eq!(follow(&mut harness, &recorded), fast);

    // However the filters change while rows are read, the ones set last show in the end.
    let mut other = eeg();
    for high in 2..8 {
        other.set(&ChannelKind::EEG, band(Some(f64::from(high)), None));
        set(&mut harness, Some(other.clone()));
        step_until(&mut harness, "the overview", |app| {
            app.viewer().unwrap().settled()
        });
        set(&mut harness, None);
        std::thread::sleep(Duration::from_millis(5));
        harness.step();
        assert_eq!(rows(&harness), recorded);
        set(&mut harness, Some(other.clone()));
        step_until(&mut harness, "the filtered rows", |app| {
            let viewer = app.viewer().unwrap();
            viewer.minimap().filtered() == Some(viewer.view().signal().version())
        });
    }
    set(&mut harness, Some(eeg()));
    let before = rows(&harness);
    follow(&mut harness, &before);

    // At another width too.
    harness.set_size(SIZE + eframe::egui::vec2(150.0, 0.0));
    let before = fast[0].len();
    step_until(&mut harness, "the new width", |app| {
        let minimap = app.viewer().unwrap().minimap();
        minimap.levels(ids[0]).unwrap().len() != before
    });
    assert_eq!(
        rows(&harness),
        ids.map(|id| filtered_row(&harness, &eeg(), id))
    );
}

/// In a recording too short for a filtered overview, the filtered types' rows change too, and
/// only theirs.
#[test]
fn a_short_recordings_minimap_is_filtered() {
    let file = typed_preset();
    let mut harness = window(file.path());
    ready(&mut harness);
    with_minimap(&mut harness);
    let [eeg_id, eog_id] = ["A1", "EOG L"].map(|name| channel_named(&harness, name));
    let before = [eeg_id, eog_id].map(|id| row(&harness, id));
    set(&mut harness, Some(eeg()));
    step_until(&mut harness, "the filtered rows", |app| {
        app.viewer().unwrap().minimap().filtered().is_some()
    });
    let want = filtered_row(&harness, &eeg(), eeg_id);
    assert_eq!(row(&harness, eeg_id), want);
    assert!(want != before[0]);
    assert_eq!(row(&harness, eog_id), before[1]);
}
