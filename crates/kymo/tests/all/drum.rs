//! The drum left of the minimap: where it is, and what it shows.

use eframe::egui::{Rect, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use kymo::action::Action;
use kymo::app::KymoApp;
use kymo::playback::Speed;
use kymo::settings::Settings;
use kymo::ui::drum::{Coast, place, seconds_per_point};
use kymo_testgen::{Spec, Tal, TempFile};

use crate::ui::{
    click, drag, hover, ready, secondary_click, step_until, viewer, window_with_short_frames,
};

/// The minimap shown, with the drum beside it, and where the drum is.
fn with_drum(harness: &mut Harness<'_, KymoApp>) -> Rect {
    ready(harness);
    let settings = Settings {
        minimap: true,
        ..harness.state().settings().clone()
    };
    harness.state_mut().set_settings(settings);
    harness.run_steps(3);
    viewer(harness).layout().unwrap().drum.unwrap()
}

/// An hour with annotations of (onset, duration) in seconds, each with its own description.
fn with_events(annotations: &[(f64, f64)]) -> TempFile {
    let mut spec = Spec::preset("edf+c-annotations").unwrap();
    spec.annotations = annotations
        .iter()
        .enumerate()
        .map(|(i, &(onset, duration))| Tal {
            onset,
            duration: Some(duration),
            texts: vec![format!("event {i}")],
        })
        .collect();
    TempFile::written(&spec)
}

/// The colors of the drum's pixels along its middle, and down its center from a pixel above.
fn colors(file: &TempFile) -> (Vec<[u8; 4]>, Vec<[u8; 4]>) {
    let mut harness = window_with_short_frames(file.path());
    let drum = with_drum(&mut harness);
    let grids = viewer(&harness).document().recording.grids().len();
    step_until(&mut harness, "the signals", |app| {
        app.viewer().unwrap().minimap().spreads_read() == grids
    });
    harness.run_steps(30);
    let image = harness.render().unwrap();
    assert_eq!(harness.ctx.pixels_per_point(), 1.0);
    let [left, top, right, bottom] =
        [drum.left(), drum.top(), drum.right(), drum.bottom()].map(|v| v as u32);
    let (x, y) = ((left + right) / 2, (top + bottom) / 2);
    let across = (left..right).map(|x| image.get_pixel(x, y).0).collect();
    let down = (top - 1..bottom).map(|y| image.get_pixel(x, y).0).collect();
    (across, down)
}

/// However much wider than in the minimap the recording is around it.
#[test]
fn events_are_a_pixel_wide_and_longer_annotations_as_long_as_they_are() {
    let (bare, _) = colors(&with_events(&[]));
    // At the front, the middle of the 20 s on screen, a pixel is 0.37 s.
    let changed = |annotations: &[(f64, f64)]| {
        let (across, _) = colors(&with_events(annotations));
        let changed = across.iter().zip(&bare).enumerate();
        let changed = changed.filter(|(_, (a, b))| a != b).map(|(i, _)| i);
        changed.collect::<Vec<_>>()
    };
    assert_eq!(changed(&[(10.0, 0.0)]), [11]);
    assert_eq!(changed(&[(10.0, 1.0)]), [11, 12, 13]);
}

/// The minimap's topmost pixels are the line along its edge, so the drum starts below them.
#[test]
fn its_top_is_level_with_what_the_minimap_shows() {
    let (_, down) = colors(&with_events(&[(10.0, 0.0)]));
    assert_eq!(down[0], down[1]);
    assert_ne!(down[1], down[2]);
    assert!(down[2..].iter().all(|&c| c == down[2]), "{down:?}");
}

#[test]
fn stands_beside_the_minimap_as_high_or_is_left_out() {
    let minimap = |height| Rect::from_min_size(pos2(60.0, 600.0), vec2(800.0, height));
    for height in [24.0, 90.0] {
        let drum = place(minimap(height), 10.0, 6.0).unwrap();
        assert_eq!(drum.y_range(), minimap(height).y_range());
        assert!(drum.left() == 16.0 && drum.right() < 60.0);
    }
    // Narrower names make it narrower, down to where it would be hard to see.
    let narrow = place(minimap(24.0), 30.0, 6.0).unwrap();
    assert!(narrow.width() < place(minimap(24.0), 10.0, 6.0).unwrap().width());
    assert_eq!(place(minimap(24.0), 45.0, 6.0), None);
}

/// Its front shows what the minimap has at the middle of the window.
#[test]
fn its_front_is_the_middle_of_the_window() {
    // One after another, each many of the minimap's pixels long and in another color.
    let minutes: Vec<_> = (0..60).map(|i| (f64::from(i) * 60.0, 60.0)).collect();
    let file = with_events(&minutes);
    let mut harness = window_with_short_frames(file.path());
    ready(&mut harness);
    assert_eq!(viewer(&harness).layout().unwrap().drum, None);
    let ctx = harness.ctx.clone();
    let settings = Settings {
        minimap: true,
        ..harness.state().settings().clone()
    };
    harness.state_mut().set_settings(settings);
    // A window wide enough that its middle in the minimap is clear of its outline.
    for _ in 0..5 {
        harness.state_mut().perform(&ctx, Action::ZoomOut);
        harness.run_steps(30);
    }
    let mut fronts = Vec::new();
    for _ in 0..4 {
        harness.state_mut().perform(&ctx, Action::PanRight);
        harness.run_steps(30);
        let (layout, view) = {
            let viewer = viewer(&harness);
            let (time, duration) = (viewer.view().time(), viewer.view().duration());
            let middle = (time.start + time.end) / 2.0 / duration;
            (viewer.layout().unwrap(), middle as f32)
        };
        let (drum, minimap) = (layout.drum.unwrap(), layout.minimap.unwrap());
        let image = harness.render().unwrap();
        let ppp = harness.ctx.pixels_per_point();
        let y = (minimap.center().y * ppp) as u32;
        let pixel = |x: f32| image.get_pixel((x * ppp) as u32, y).0;
        let front = pixel(drum.center().x);
        let x = minimap.left() + view * minimap.width();
        let near = [-1.0, 0.0, 1.0].map(|by| pixel(x + by / ppp));
        let same = |a: [u8; 4]| a.iter().zip(front).all(|(a, b)| a.abs_diff(b) <= 3);
        assert!(near.into_iter().any(same), "{front:?} {near:?}");
        fronts.push(front);
    }
    fronts.dedup();
    assert!(fronts.len() > 1, "{fronts:?}");
}

#[test]
fn a_click_plays_and_pauses() {
    let file = TempFile::preset("edf+c-annotations");
    let mut harness = window_with_short_frames(file.path());
    let drum = with_drum(&mut harness);
    let start = viewer(&harness).view().start();
    click(&mut harness, drum.center());
    harness.run_steps(60);
    assert!(viewer(&harness).playing());
    assert!(viewer(&harness).view().start() > start);
    harness.get_by_label("Pause");
    click(&mut harness, drum.center());
    harness.run_steps(3);
    assert!(!viewer(&harness).playing());
    harness.get_by_label("Play");

    // Nothing to play with the whole recording on screen.
    let ctx = harness.ctx.clone();
    harness.state_mut().perform(&ctx, Action::Fit);
    harness.run_steps(40);
    click(&mut harness, drum.center());
    harness.run_steps(3);
    assert!(!viewer(&harness).playing());
}

/// The surface follows the pointer: dragged to the left, later times come to the front. That
/// neither plays nor pauses.
#[test]
fn a_drag_turns_it() {
    let file = TempFile::preset("edf+c-annotations");
    let mut harness = window_with_short_frames(file.path());
    let drum = with_drum(&mut harness);
    // Without animations it stops where it is let go.
    let settings = Settings {
        animations: false,
        ..harness.state().settings().clone()
    };
    harness.state_mut().set_settings(settings);
    let (from, to) = (drum.center(), drum.center() - vec2(60.0, 0.0));
    let start = viewer(&harness).view().start();
    drag(&mut harness, from, to);
    harness.run_steps(30);
    let moved = viewer(&harness).view().start() - start;
    let width = viewer(&harness).layout().unwrap().traces.width();
    let duration = viewer(&harness).view().duration() as f32;
    let want = f64::from(60.0 * seconds_per_point(duration, width));
    assert!((moved - want).abs() < 0.01 * want, "{moved}, want {want}");
    assert!(!viewer(&harness).playing());
    drag(&mut harness, to + vec2(60.0, 0.0), from + vec2(500.0, 0.0));
    assert_eq!(viewer(&harness).view().start(), 0.0);
}

#[test]
fn its_menu_has_the_speeds() {
    let file = TempFile::preset("edf+c-annotations");
    let mut harness = window_with_short_frames(file.path());
    let drum = with_drum(&mut harness);
    secondary_click(&mut harness, drum.center());
    harness.get_by_label(Speed::X10.label()).click();
    harness.run_steps(3);
    assert_eq!(harness.state().settings().playback_speed, Speed::X10);
    assert!(!viewer(&harness).playing());
}

/// However long the frames are, a drum let go turns equally far, ever slower.
#[test]
fn a_coast_slows_down_and_ends() {
    let far = |seconds: f32| {
        let (mut coast, mut far, mut last) = (Coast::new(-600.0), 0.0, f32::INFINITY);
        while let Some(now) = coast {
            let (turned, next) = now.advance(seconds);
            assert!(turned < 0.0 && turned.abs() < last, "{turned}");
            (coast, far, last) = (next, far + turned, turned.abs());
        }
        far
    };
    assert!((far(1.0 / 60.0) - far(1.0 / 120.0)).abs() < 1.0);
    assert!((-300.0..-250.0).contains(&far(1.0 / 60.0)));
    assert_eq!(Coast::new(2.0), None);
}

/// Let go while moving, the drum turns on and comes to rest; a click only stops it, and
/// playback goes on once it rests.
#[test]
fn a_flick_turns_it_on_until_a_click() {
    let file = TempFile::preset("edf+c-annotations");
    let mut harness = window_with_short_frames(file.path());
    let drum = with_drum(&mut harness);
    let start = |h: &Harness<'_, KymoApp>| viewer(h).view().start();
    let (from, to) = (drum.center(), drum.center() - vec2(40.0, 0.0));

    drag(&mut harness, from, to);
    let let_go = start(&harness);
    harness.run_steps(10);
    let on = start(&harness);
    assert!(on > let_go);
    click(&mut harness, drum.center());
    harness.run_steps(2);
    let stopped = start(&harness);
    harness.run_steps(20);
    assert_eq!(start(&harness), stopped);
    assert!(!viewer(&harness).playing());

    drag(&mut harness, from, to);
    harness.run_steps(300);
    let rest = start(&harness);
    assert!(rest > stopped);
    harness.run_steps(20);
    assert_eq!(start(&harness), rest);

    // At rest, a click plays; a flick back moves against it, then it plays on.
    click(&mut harness, drum.center());
    harness.run_steps(30);
    assert!(viewer(&harness).playing());
    let before = start(&harness);
    drag(&mut harness, from, from + vec2(20.0, 0.0));
    harness.run_steps(20);
    assert!(start(&harness) < before);
    harness.run_steps(250);
    let later = start(&harness);
    harness.run_steps(30);
    assert!(viewer(&harness).playing() && start(&harness) > later);
}

/// Held still before it is let go, the drum stays where it is.
#[test]
fn held_still_it_does_not_turn_on() {
    let file = TempFile::preset("edf+c-annotations");
    let mut harness = window_with_short_frames(file.path());
    let drum = with_drum(&mut harness);
    let start = |h: &Harness<'_, KymoApp>| viewer(h).view().start();
    let (from, to) = (drum.center(), drum.center() - vec2(40.0, 0.0));
    let before = start(&harness);

    hover(&mut harness, from);
    harness.drag_at(from);
    harness.step();
    hover(&mut harness, to);
    harness.run_steps(30);
    let held = start(&harness);
    assert!(held > before);
    harness.drop_at(to);
    harness.run_steps(30);
    assert_eq!(start(&harness), held);
}
