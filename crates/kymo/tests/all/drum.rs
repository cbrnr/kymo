//! The drum left of the minimap: where it is, and what it shows.

use eframe::egui::{Rect, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use kymo::action::Action;
use kymo::app::KymoApp;
use kymo::playback::Speed;
use kymo::settings::Settings;
use kymo::ui::drum::{place, seconds_per_point};
use kymo_testgen::TempFile;

use crate::ui::{click, drag, ready, secondary_click, viewer, window_with_short_frames};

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
    let file = TempFile::preset("edf+c-annotations");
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
    let (from, to) = (drum.center(), drum.center() - vec2(60.0, 0.0));
    let start = viewer(&harness).view().start();
    drag(&mut harness, from, to);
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
