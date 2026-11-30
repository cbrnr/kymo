//! Rubber banding: pulls beyond the recording's edges, springing back and bouncing.

use kymo::elastic::{Elastic, MAX_BOUNCE, resisted, unresisted};
use proptest::prelude::*;

/// Moves `elastic`'s spring on from `from` seconds in frames of `dt` until it rests, with
/// the offsets it went through.
fn settle(elastic: &mut Elastic, from: f64, dt: f64) -> Vec<f64> {
    let mut offsets = Vec::new();
    let mut now = from;
    while elastic.advance(now) {
        offsets.push(elastic.offset());
        now += dt;
        assert!(now - from < 3.0, "still moving after 3 s");
    }
    offsets
}

proptest! {
    #[test]
    fn pulls_resist_ever_more_and_never_reach_a_whole_area(a in 0.0..50.0f64, b in 0.0..50.0f64) {
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        prop_assert!(resisted(lo) <= resisted(hi));
        prop_assert!(resisted(hi) < 1.0);
        prop_assert!(resisted(hi) <= hi);
        prop_assert_eq!(resisted(-hi), -resisted(hi));
        prop_assert!((unresisted(resisted(hi)) - hi).abs() <= 1e-6 * hi.max(1.0));
    }
}

#[test]
fn a_pull_springs_back_once_the_fingers_lift() {
    let mut elastic = Elastic::new();
    // The view took the whole move, nothing to pull.
    assert_eq!(elastic.drag(0.05, 0.0), 0.05);
    assert!(elastic.at_rest());
    // The edge stopped a fifth of the area: drawn beyond it, less than pulled.
    elastic.stopped(0.2);
    let pulled = elastic.offset();
    assert!(pulled > 0.0 && pulled < 0.2, "{pulled}");
    // Pulling on takes the move, adding less and less.
    assert_eq!(elastic.drag(0.2, 0.1), 0.0);
    assert!(elastic.offset() > pulled && elastic.offset() - pulled < pulled);
    // Held while the fingers stay on.
    assert!(!elastic.advance(1.0));
    let held = elastic.offset();

    elastic.release(1.0);
    let offsets = settle(&mut elastic, 1.0, 1.0 / 120.0);
    assert!(!offsets.is_empty());
    // Back steadily, never past the edge: nearly there after 0.3 s, at rest by 0.6 s.
    assert!(offsets.windows(2).all(|w| w[1] <= w[0]), "{offsets:?}");
    assert!(offsets.iter().all(|&o| o > 0.0 && o <= held));
    assert!(offsets[36] < 0.02 * held, "{} of {held}", offsets[36]);
    assert!(offsets.len() < 72, "{} frames", offsets.len());
    assert_eq!(elastic.offset(), 0.0);
    assert!(elastic.at_rest());
}

#[test]
fn moving_back_takes_back_the_pull_then_moves_the_view() {
    let mut elastic = Elastic::new();
    elastic.stopped(-0.1);
    assert!(elastic.offset() < 0.0);
    // Halfway back: still beyond the edge, the view stays.
    assert_eq!(elastic.drag(0.05, 0.0), 0.0);
    assert!((elastic.offset() - resisted(-0.05)).abs() < 1e-12);
    // On past the edge: the rest moves the view.
    assert!((elastic.drag(0.08, 0.0) - 0.03).abs() < 1e-12);
    assert_eq!(elastic.offset(), 0.0);
    assert!(elastic.at_rest());
}

#[test]
fn fingers_catch_a_spring_where_it_is() {
    let mut elastic = Elastic::new();
    elastic.stopped(0.3);
    elastic.release(0.0);
    assert!(elastic.advance(0.05));
    let caught = elastic.offset();
    // A move of nothing holds it there, and the fingers pull on from there.
    assert_eq!(elastic.drag(0.0, 0.05), 0.0);
    assert!((elastic.offset() - caught).abs() < 1e-9);
    assert!(!elastic.advance(1.0));
    assert!((elastic.offset() - caught).abs() < 1e-9);
}

#[test]
fn coasting_into_an_edge_bounces_off_it_once() {
    for velocity in [0.5, -2.0, 1e6] {
        let mut elastic = Elastic::new();
        assert!(elastic.coasts());
        elastic.bounce(velocity, 0.0);
        assert!(!elastic.coasts());
        let offsets = settle(&mut elastic, 0.0, 1.0 / 120.0);
        let peak = offsets.iter().fold(0.0f64, |m, &o| m.max(o.abs()));
        // Out beyond the edge, no farther than the farthest bounce, and back, never
        // past the edge into the recording.
        assert!(
            peak > 0.0 && peak <= MAX_BOUNCE + 1e-9,
            "{velocity}: {peak}"
        );
        assert!(offsets.iter().all(|&o| o * velocity >= 0.0), "{offsets:?}");
        assert_eq!(elastic.offset(), 0.0);
        // What coasts on after the bounce is dropped until the fingers scroll again.
        assert!(!elastic.coasts());
        elastic.drag(0.01, 1.0);
        assert!(elastic.coasts());
    }
    // Faster bounces go farther.
    let peak = |velocity: f64| {
        let mut elastic = Elastic::new();
        elastic.bounce(velocity, 0.0);
        settle(&mut elastic, 0.0, 1.0 / 240.0)
            .into_iter()
            .fold(0.0f64, f64::max)
    };
    assert!(peak(0.5) < peak(2.0));
}

#[test]
fn letting_go_of_a_pull_drops_what_coasts_on() {
    let mut elastic = Elastic::new();
    // Lifting the fingers within the recording leaves coasting alone.
    elastic.release(0.0);
    assert!(elastic.coasts());
    elastic.stopped(0.1);
    elastic.release(0.0);
    assert!(!elastic.coasts());
    settle(&mut elastic, 0.0, 1.0 / 60.0);
    assert!(!elastic.coasts());
}
