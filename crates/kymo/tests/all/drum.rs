//! The drum left of the minimap: where it is, and what it shows.

use eframe::egui::{Rect, pos2, vec2};
use kymo::action::Action;
use kymo::settings::Settings;
use kymo::ui::drum::place;
use kymo_testgen::TempFile;

use crate::ui::{ready, viewer, window_with_short_frames};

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
