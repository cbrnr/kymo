//! The drum below the channel names: where it is, and how it turns with the traces.

use std::f32::consts::TAU;

use eframe::egui::{Key, Rect, pos2, vec2};
use kymo::action::Action;
use kymo::settings::Settings;
use kymo::ui::drum::{Drum, place};
use kymo_testgen::TempFile;

use crate::ui::{ready, viewer, window_with_short_frames};

const FRAME: f32 = 1.0 / 60.0;

/// How far a drum 40 points wide turns, in points of its surface, from the window `from` to
/// `to` on 1000 points.
fn turned(from: (f64, f64), to: (f64, f64)) -> f32 {
    let mut drum = Drum::default();
    for (start, end) in [from, to] {
        drum.follow(start..end, 1000.0, FRAME, 20.0);
    }
    let angle = drum.turned();
    20.0 * if angle > TAU / 2.0 {
        angle - TAU
    } else {
        angle
    }
}

#[test]
fn turns_as_far_as_the_traces_move() {
    // 0.04 s of 20 s on 1000 points.
    assert!((turned((5.0, 25.0), (5.04, 25.04)) - 2.0).abs() < 1e-3);
    assert!((turned((5.0, 25.0), (4.96, 24.96)) + 2.0).abs() < 1e-3);
    assert_eq!(turned((5.0, 25.0), (5.0, 25.0)), 0.0);
    // Not by a zoom, and by a jump only as fast as it can be followed.
    assert_eq!(turned((5.0, 25.0), (10.0, 20.0)), 0.0);
    let jump = turned((5.0, 25.0), (500.0, 520.0));
    assert!(jump > 2.0 && jump < 10.0, "{jump}");
}

#[test]
fn fits_the_corner_or_is_left_out() {
    let corner = |width, height| Rect::from_min_size(pos2(10.0, 600.0), vec2(width, height));
    for (width, height) in [(35.0, 31.0), (60.0, 31.0), (60.0, 46.0), (300.0, 200.0)] {
        let drum = place(corner(width, height), 6.0).unwrap();
        assert!(
            corner(width, height).contains_rect(drum),
            "{width} {height}"
        );
        assert_eq!(drum.left(), 16.0);
        // A taller minimap makes it taller, not wider.
        let taller = place(corner(width, height + 50.0), 6.0).unwrap();
        assert_eq!(taller.size(), drum.size() + vec2(0.0, 50.0));
    }
    assert_eq!(place(corner(20.0, 46.0), 6.0), None);
    assert_eq!(place(corner(60.0, 20.0), 6.0), None);
}

/// It is there with and without the minimap, turns while the recording plays and rests
/// otherwise.
#[test]
fn turns_while_playing() {
    let file = TempFile::preset("bdf+c-small");
    let mut harness = window_with_short_frames(file.path());
    ready(&mut harness);
    for minimap in [false, true] {
        let settings = Settings {
            minimap,
            ..harness.state().settings().clone()
        };
        harness.state_mut().set_settings(settings);
        harness.run_steps(3);
        assert!(viewer(&harness).layout().unwrap().drum.is_some());
    }
    let ctx = harness.ctx.clone();
    harness.state_mut().perform(&ctx, Action::ZoomIn);
    harness.run_steps(30);
    let rest = viewer(&harness).drum_turned();
    harness.run_steps(10);
    assert_eq!(viewer(&harness).drum_turned(), rest);
    harness.key_press(Key::Space);
    harness.run_steps(20);
    assert_ne!(viewer(&harness).drum_turned(), rest);
}
