//! The values beside each row: round values in the scale bar's unit, the baseline alone
//! far from 0, a zero line, and room for labels.

use kymo::row_values::{Edge, RowLabel, RowValues, edge, format_number, row_values};
use proptest::prelude::*;

fn label(offset: f64, text: &str) -> RowLabel {
    RowLabel {
        offset,
        text: text.into(),
    }
}

fn assert_labels(got: &RowValues, want: &[RowLabel]) {
    assert_eq!(got.labels.len(), want.len(), "{got:?}");
    for (g, w) in got.labels.iter().zip(want) {
        assert_eq!(g.text, w.text, "{got:?}");
        assert!((g.offset - w.offset).abs() < 1e-9, "{got:?}");
    }
}

/// A pressure around 5 cmH2O, ±2.5: round values 2 apart, the unit on the top one, no zero
/// line as 0 is outside the row.
#[test]
fn round_values_with_the_unit_on_top() {
    let values = row_values(5.0, 2.5, 1.0, "cmH2O", 0.1);
    assert_labels(&values, &[label(0.4, "6 cmH2O"), label(-0.4, "4")]);
    assert_eq!(values.zero, None);
}

/// A temperature around 35 °C, ±0.6: as many decimals as the step needs.
#[test]
fn decimals_follow_the_step() {
    let values = row_values(35.0, 0.6, 1.0, "\u{b0}C", 0.1);
    let third = 0.5 / 0.6;
    assert_labels(
        &values,
        &[
            label(third, "35.5 \u{b0}C"),
            label(0.0, "35.0"),
            label(-third, "34.5"),
        ],
    );
}

/// In the scale bar's unit, `factor` times the channel's: volts shown in µV, negative
/// values with a minus sign.
#[test]
fn values_are_in_the_shown_unit() {
    let values = row_values(-10e-6, 20e-6, 1e6, "\u{b5}V", 0.1);
    assert_labels(
        &values,
        &[label(0.5, "0 \u{b5}V"), label(-0.5, "\u{2212}20")],
    );
}

/// A DC-coupled channel at −21 mV, ±20 µV: its baseline once, with the prefix that suits
/// it and decimals down to the step.
#[test]
fn far_from_zero_the_baseline_alone() {
    let values = row_values(-0.021, 20e-6, 1e6, "\u{b5}V", 0.1);
    assert_labels(&values, &[label(0.0, "\u{2212}21.00 mV")]);
    assert_eq!(values.zero, None);
}

/// A line where 0 falls inside the row.
#[test]
fn a_zero_line_where_zero_falls() {
    assert_eq!(row_values(0.5, 2.0, 1.0, "L/s", 0.1).zero, Some(-0.25));
    assert_eq!(row_values(3.0, 2.0, 1.0, "L/s", 0.1).zero, None);
}

/// Rows lower than three labels get none, their zero line still.
#[test]
fn low_rows_get_no_labels() {
    let values = row_values(0.5, 2.0, 1.0, "L/s", 0.4);
    assert!(values.labels.is_empty());
    assert_eq!(values.zero, Some(-0.25));
}

/// Round values too close for their labels give way to the next round step.
#[test]
fn labels_keep_apart() {
    let values = row_values(0.0, 1.9, 1.0, "V", 1.0 / 3.0);
    assert_labels(&values, &[label(0.0, "0 V")]);
}

/// A trace leaves its row only when all it draws lies beyond one edge.
#[test]
fn the_edge_a_trace_left_by() {
    // The row spans 4 to 6.
    assert_eq!(edge(5.0, 1.0, (6.5, 9.0)), Some(Edge::Above));
    assert_eq!(edge(5.0, 1.0, (1.0, 3.9)), Some(Edge::Below));
    assert_eq!(edge(5.0, 1.0, (5.9, 9.0)), None);
    assert_eq!(edge(5.0, 1.0, (0.0, 9.0)), None);
    assert_eq!(edge(5.0, 0.0, (7.0, 9.0)), None);
    assert_eq!(edge(f64::NAN, 1.0, (7.0, 9.0)), None);
}

#[test]
fn nothing_without_a_finite_scale() {
    for (baseline, amplitude) in [(f64::NAN, 1.0), (0.0, 0.0), (0.0, f64::INFINITY)] {
        assert_eq!(
            row_values(baseline, amplitude, 1.0, "V", 0.1),
            RowValues::default()
        );
    }
}

#[test]
fn numbers_have_a_minus_sign_and_no_negative_zero() {
    assert_eq!(format_number(-1.5, 1), "\u{2212}1.5");
    assert_eq!(format_number(-0.0001, 2), "0.00");
    assert_eq!(format_number(2.0, 0), "2");
}

/// The number a label reads, without its unit.
fn number(text: &str) -> f64 {
    text.split(' ')
        .next()
        .unwrap()
        .replace('\u{2212}', "-")
        .parse()
        .unwrap()
}

proptest! {
    /// Rows with room get at least one label, inside the row, a little more than a label
    /// apart, each reading the value at its place (to the decimals it shows).
    #[test]
    fn labels_fit_and_read_their_place(
        half in 1e-6..1e6f64,
        steps in -2000.0..2000.0f64,
        room in 0.01..(1.0 / 3.0),
    ) {
        let center = steps * half;
        let values = row_values(center, half, 1.0, "u", room);
        prop_assert!(!values.labels.is_empty());
        for pair in values.labels.windows(2) {
            prop_assert!(pair[0].offset - pair[1].offset >= 2.2 * room - 1e-9, "{values:?}");
        }
        for l in &values.labels {
            prop_assert!(l.offset.abs() <= 1.0 - room + 1e-9, "{values:?}");
            if values.labels.len() > 1 {
                let value = center + l.offset * half;
                let decimals = l.text.split(' ').next().unwrap().split('.').nth(1).map_or(0, str::len);
                let tolerance = 0.5 * 10f64.powi(-(decimals as i32)) + 1e-9 * value.abs().max(1.0);
                prop_assert!((number(&l.text) - value).abs() <= tolerance, "{values:?}");
            }
        }
        prop_assert!(values.labels[0].text.ends_with(" u"));
    }
}
