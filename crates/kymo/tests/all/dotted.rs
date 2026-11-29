//! Dotted grid lines: one pixel in three, on whole pixels, counted from the area's corner.

use eframe::egui::{Color32, Rangef, Rect, TextureId, pos2};
use kymo::ui::dotted::{Dots, PERIOD, pixels};

#[test]
fn every_third_pixel_counted_from_the_origin() {
    // From pixel 10 to 20, counted from 4: 10, 13, 16, 19.
    let got: Vec<i32> = pixels(4, Rangef::new(10.0, 20.0), 1.0).collect();
    assert_eq!(got, [10, 13, 16, 19]);
    // From 11: the next one counted from 4 is 13.
    let got: Vec<i32> = pixels(4, Rangef::new(11.0, 20.0), 1.0).collect();
    assert_eq!(got, [13, 16, 19]);
    // Before the origin too.
    let got: Vec<i32> = pixels(4, Rangef::new(0.0, 5.0), 1.0).collect();
    assert_eq!(got, [1, 4]);
}

#[test]
fn dots_are_physical_pixels() {
    // At 2 pixels per point, 10 points are 20 pixels.
    let got: Vec<i32> = pixels(0, Rangef::new(0.0, 10.0), 2.0).collect();
    assert_eq!(got, (0..20).step_by(PERIOD as usize).collect::<Vec<_>>());
}

/// Parallel lines have their dots in the same columns or rows, wherever they start, and
/// each line keeps to the pixel column or row nearest it, as the GPU samples the repeated
/// pattern.
#[test]
fn parallel_lines_line_up() {
    let area = Rect::from_min_max(pos2(10.0, 20.0), pos2(110.0, 120.0));
    let mut dots = Dots::new(area, 2.0, TextureId::default());
    let gray = Color32::GRAY;
    dots.hline(30.2, Rangef::new(10.0, 110.0), gray);
    dots.hline(55.0, Rangef::new(40.3, 110.0), gray);
    dots.vline(70.26, Rangef::new(20.0, 120.0), gray);
    let lit = dots.pixels();
    let row = |r: i32| -> Vec<i32> { lit.iter().filter(|p| p.1 == r).map(|p| p.0).collect() };
    let (a, b) = (row(60), row(110));
    assert!(!a.is_empty() && !b.is_empty());
    assert!(a.iter().chain(&b).all(|c| (c - 20).rem_euclid(PERIOD) == 0));
    let column: Vec<i32> = lit.iter().filter(|p| p.0 == 141).map(|p| p.1).collect();
    assert_eq!(column.len(), 200 / PERIOD as usize + 1);
    assert!(column.iter().all(|r| (r - 40).rem_euclid(PERIOD) == 0));
}

/// One quad a line, whose sampled pattern lights exactly the pixels of [`pixels`].
#[test]
fn the_pattern_lights_the_dot_pixels() {
    let area = Rect::from_min_max(pos2(3.3, 7.1), pos2(203.3, 107.1));
    for ppp in [1.0, 1.5, 2.0] {
        let mut dots = Dots::new(area, ppp, TextureId::default());
        dots.hline(40.0, Rangef::new(12.7, 190.2), Color32::GRAY);
        let row = (40.0 * ppp).round() as i32;
        let want: Vec<(i32, i32)> =
            pixels((3.3 * ppp).round() as i32, Rangef::new(12.7, 190.2), ppp)
                .map(|c| (c, row))
                .collect();
        assert_eq!(dots.pixels(), want, "{ppp}");
        dots.vline(50.0, Rangef::new(9.9, 101.0), Color32::GRAY);
        let column = (50.0 * ppp).round() as i32;
        let want_v: Vec<(i32, i32)> =
            pixels((7.1 * ppp).round() as i32, Rangef::new(9.9, 101.0), ppp)
                .map(|r| (column, r))
                .collect();
        assert_eq!(dots.pixels()[want.len()..], want_v[..], "{ppp}");
    }
}
