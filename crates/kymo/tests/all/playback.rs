//! Playback: how far the window moves by itself, and Space in the app.

use std::collections::BTreeSet;

use eframe::egui::Key;
use egui_kittest::kittest::Queryable;
use kymo::action::Action;
use kymo::playback::{LONGEST_FRAME, Playback, Speed};

use kymo_testgen::TempFile;

use crate::ui::{choose, ready, viewer, window_with_short_frames};

const FRAME: f64 = 1.0 / 60.0;

/// How far playback at `speed` moves a window in each of the frames that take `intervals`,
/// in seconds, at `pixel` seconds per pixel.
fn steps(playback: &mut Playback, speed: f64, pixel: f64, intervals: &[f64]) -> Vec<f64> {
    let (mut now, mut start) = (5.0, 4.2);
    playback.advance(now, speed, false, start, pixel);
    (intervals.iter())
        .map(|interval| {
            now += interval;
            let next = playback.advance(now, speed, false, start, pixel);
            let step = next.map_or(0.0, |next| next - start);
            start += step;
            step
        })
        .collect()
}

/// So small that whole pixels don't show in the steps.
const FINE: f64 = 1e-9;

fn playing() -> Playback {
    let mut playback = Playback::default();
    playback.play();
    playback
}

#[test]
fn moves_at_the_speed_but_not_while_paused_or_held() {
    let mut playback = Playback::default();
    assert_eq!(steps(&mut playback, 2.0, FINE, &[FRAME; 9]), [0.0; 9]);
    playback.play();
    for step in &steps(&mut playback, 2.0, FINE, &[FRAME; 200])[100..] {
        assert!((step - 2.0 * FRAME).abs() < 1e-5, "{step}");
    }
    // The time it is held for isn't made up for.
    assert_eq!(playback.advance(20.0, 2.0, true, 0.0, FINE), None);
    assert_eq!(playback.advance(80.0, 2.0, false, 0.0, FINE), None);
    let next = playback.advance(80.0 + FRAME, 2.0, false, 0.0, FINE);
    assert!(next.is_some_and(|n| n <= 2.0 * FRAME), "{next:?}");
}

/// Frames that start early or late, or wait for another refresh, hardly change how far the
/// window moves in each, and no time is lost.
#[test]
fn uneven_frames_move_evenly() {
    let mut intervals = vec![FRAME; 400];
    intervals[150] = 1.3 * FRAME;
    intervals[151] = 0.7 * FRAME;
    intervals[220] = 2.0 * FRAME;
    let steps = steps(&mut playing(), 1.0, FINE, &intervals);
    for (i, step) in steps.iter().enumerate().skip(100) {
        assert!((step / FRAME - 1.0).abs() < 0.11, "frame {i}: {step}");
    }
    let moved: f64 = steps[100..].iter().sum();
    let passed: f64 = intervals[100..].iter().sum();
    assert!((moved - passed).abs() < 1e-3, "{moved} of {passed}");
}

/// Whatever the display's rate becomes, playback keeps up with the time; after a stall it
/// doesn't rush.
#[test]
fn playback_follows_the_display() {
    for (from, to) in [(120.0, 60.0), (60.0, 120.0), (60.0, 24.0)] {
        let mut intervals = vec![1.0 / from; 200];
        intervals.extend(vec![1.0 / to; 200]);
        for step in &steps(&mut playing(), 1.0, FINE, &intervals)[300..] {
            assert!((step * to - 1.0).abs() < 0.01, "{from} to {to}: {step}");
        }
    }
    let mut intervals = vec![FRAME; 200];
    intervals[100] = 60.0;
    let steps = steps(&mut playing(), 1.0, FINE, &intervals);
    assert!(steps.iter().all(|&s| s < 2.0 * FRAME), "{steps:?}");
    assert!(steps.iter().sum::<f64>() < 200.0 * FRAME + LONGEST_FRAME);
}

/// The window moves by whole pixels, however few or many a frame, and all the same by the
/// time that passes.
#[test]
fn the_window_moves_by_whole_pixels() {
    for pixel in [20.0 / 2272.0, 0.0125, 0.1, 0.003] {
        let steps = steps(&mut playing(), 1.0, pixel, &[FRAME; 700]);
        // The first aligns the window.
        let first = steps.iter().position(|&s| s > 0.0).unwrap();
        for step in &steps[first + 1..] {
            let pixels = step / pixel;
            assert!((pixels - pixels.round()).abs() < 1e-6, "{pixels}");
        }
        let moved: f64 = steps[100..].iter().sum();
        assert!((moved - 10.0).abs() <= 1.01 * pixel, "{pixel}: {moved}");
    }
}

#[test]
fn space_plays_and_pauses() {
    let file = TempFile::preset("bdf+c-small");
    let mut harness = window_with_short_frames(file.path());
    ready(&mut harness);
    let ctx = harness.ctx.clone();
    harness.state_mut().perform(&ctx, Action::ZoomIn);
    harness.run_steps(30);
    let before = viewer(&harness).view().start();

    // The first frame sets the clock; held down, Space doesn't pause again.
    harness.key_down(Key::Space);
    harness.step();
    harness.key_down(Key::Space);
    harness.step();
    harness.key_up(Key::Space);
    // Until it is at full speed.
    harness.run_steps(60);
    assert!(viewer(&harness).playing());
    let start = viewer(&harness).view().start();
    assert!(start > before);
    harness.run_steps(60);
    let moved = viewer(&harness).view().start() - start;
    assert!((moved - 1.0).abs() < 0.03, "{moved} s in a second");

    harness.key_press(Key::Space);
    harness.run_steps(2);
    assert!(!viewer(&harness).playing());
    let paused = viewer(&harness).view().start();
    harness.run_steps(30);
    assert_eq!(viewer(&harness).view().start(), paused);
}

#[test]
fn stops_at_the_end_and_starts_over() {
    let file = TempFile::preset("bdf+c-small");
    let mut harness = window_with_short_frames(file.path());
    ready(&mut harness);
    let ctx = harness.ctx.clone();
    let end = viewer(&harness).view().duration();
    harness.state_mut().perform(&ctx, Action::ZoomIn);
    harness.run_steps(30);
    let latest = end - viewer(&harness).view().span();
    harness
        .state_mut()
        .viewer_mut()
        .unwrap()
        .go_to(latest - 0.5);
    harness.run_steps(30);

    harness.key_press(Key::Space);
    harness.run_steps(60);
    assert!(!viewer(&harness).playing());
    assert!((viewer(&harness).view().start() - latest).abs() < 1e-6);

    harness.key_press(Key::Space);
    harness.run_steps(30);
    assert!(viewer(&harness).playing());
    let start = viewer(&harness).view().start();
    assert!(start < 1.0, "{start}");
}

/// A speed chosen while playing applies at once, and is kept in the settings; the status
/// line shows it while the recording plays, and pauses with a click.
#[test]
fn speeds_and_the_status_line() {
    let file = TempFile::preset("edf+c-annotations");
    let mut harness = window_with_short_frames(file.path());
    ready(&mut harness);
    let ctx = harness.ctx.clone();
    assert_eq!(viewer(&harness).status().playback, "");
    harness.state_mut().perform(&ctx, Action::TogglePlayback);
    harness.run_steps(60);
    assert_eq!(viewer(&harness).status().playback, "Playing 1×");

    let speed = Action::PlaybackSpeed(Speed::X5);
    harness.state_mut().perform(&ctx, speed);
    assert_eq!(harness.state().settings().playback_speed, Speed::X5);
    harness.run_steps(60);
    let start = viewer(&harness).view().start();
    harness.run_steps(60);
    let moved = viewer(&harness).view().start() - start;
    assert!((moved - 5.0).abs() < 0.05, "{moved} s in a second");

    harness.get_by_label("Playing 5×").click();
    harness.run_steps(5);
    assert!(!viewer(&harness).playing());
    assert_eq!(viewer(&harness).status().playback, "");
}

#[test]
fn the_menu_item_says_what_it_does() {
    let file = TempFile::preset("edf+c-annotations");
    let mut harness = window_with_short_frames(file.path());
    ready(&mut harness);
    // With its shortcut, as Playback Speed starts the same.
    choose(&mut harness, "Go", "Play Space");
    assert!(viewer(&harness).playing());
    choose(&mut harness, "Go", "Pause Space");
    assert!(!viewer(&harness).playing());
}

/// With the whole recording on screen there is nothing to play.
#[test]
fn a_recording_shown_whole_does_not_play() {
    let file = TempFile::preset("bdf+c-small");
    let mut harness = window_with_short_frames(file.path());
    ready(&mut harness);
    let ctx = harness.ctx.clone();
    harness.state_mut().perform(&ctx, Action::Fit);
    harness.run_steps(60);
    harness.key_press(Key::Space);
    harness.step();
    assert!(!viewer(&harness).playing());
}

/// What is drawn moves as one: annotations keep their distances to the window in pixels,
/// also those that lie at the edge of one.
#[test]
fn everything_moves_together() {
    let file = TempFile::preset("edf+c-annotations");
    let mut harness = window_with_short_frames(file.path());
    ready(&mut harness);
    harness.key_press(Key::Space);
    harness.run_steps(5);
    // Where each line lies on the recording's own pixels.
    let lines = |h: &egui_kittest::Harness<'_, kymo::app::KymoApp>| {
        let viewer = viewer(h);
        let width = viewer.layout().unwrap().traces.width() * h.ctx.pixels_per_point();
        let pixel = viewer.view().span() / f64::from(width);
        let first = (viewer.view().start() / pixel).round() as i64;
        let lines: BTreeSet<i64> = (viewer.marks().lines.iter())
            .map(|m| first + i64::from(m.columns.start))
            .collect();
        (first, width as i64, lines)
    };
    let (from, width, before) = lines(&harness);
    assert!(before.len() > 5);
    let mut last = from;
    for _ in 0..90 {
        harness.step();
        let (first, _, now) = lines(&harness);
        last = first;
        // Those in both windows, clear of the edges.
        let shared = first + 1..from + width - 1;
        let within = |set: &BTreeSet<i64>| -> Vec<i64> {
            set.iter().copied().filter(|x| shared.contains(x)).collect()
        };
        assert_eq!(within(&now), within(&before));
    }
    assert!(last > from + 50);
}
