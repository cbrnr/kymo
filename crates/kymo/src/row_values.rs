//! The values beside a row whose values are absolute (its type doesn't remove the offset): what
//! the row spans, in the unit of its scale bar, so the trace reads as it is wherever its
//! baseline puts it. Rows that remove the offset read from their window mean, which their
//! middle shows, so their scale bar says all there is.
//!
//! A row spans its baseline ± its amplitude (see [`crate::render::Row`]). Rows tall
//! enough for a few labels get round values one round step apart (1, 2 or 5 times a power
//! of ten, at most the amplitude) while those read in a few digits ("37.1 °C", "−20 µV");
//! a row whose baseline lies so many steps from 0 that they wouldn't (a DC-coupled channel
//! at −248 mV, ±20 µV) gets its baseline once at its middle instead, as the scale bar
//! already gives the scale. Rows also get a line where 0 falls inside them, as zero means
//! something there (no flow, no pressure difference).

use crate::scale_bar::{fitted, round_below};

/// The most steps from 0 a row's round values may lie: four digits at most.
const MAX_STEPS: f64 = 1000.0;

/// The largest share of a row's height a label may take: rows get labels from three
/// label heights up.
pub const MAX_LABEL_ROOM: f64 = 1.0 / 3.0;

/// How far apart labels stand at least, in label heights.
const LABEL_SPACING: f64 = 1.1;

/// The most decimals a value is written with.
const MAX_DECIMALS: usize = 9;

/// One label beside a row.
#[derive(Clone, Debug, PartialEq)]
pub struct RowLabel {
    /// Where it stands, in half rows from the row's middle: 1 is the top edge, −1 the
    /// bottom.
    pub offset: f64,
    /// The value, the unit after the top one only ("40 cmH2O", "35", "30").
    pub text: String,
}

/// What a row shows beside its trace.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RowValues {
    /// Top to bottom; none for rows too low for them.
    pub labels: Vec<RowLabel>,
    /// Where 0 falls, in half rows from the row's middle, if the row has a zero line.
    pub zero: Option<f64>,
}

/// The values beside a row whose middle is at `baseline` and whose half height stands for
/// `amplitude` (both in the channel's own unit), shown in `unit`, `factor` times the
/// channel's unit (see [`crate::scale_bar::reading_unit`]). `room` is a label's height as a
/// share of the row's: labels need it at most a third, stay inside the row and clear of
/// each other (one at the middle where no round value fits). Nothing for amplitudes or
/// baselines that aren't finite.
pub fn row_values(baseline: f64, amplitude: f64, factor: f64, unit: &str, room: f64) -> RowValues {
    let (center, half) = (baseline * factor, amplitude * factor);
    if !(center.is_finite() && half.is_finite() && half > 0.0) {
        return RowValues::default();
    }
    let zero = (center.abs() < half).then_some(-center / half);
    let labels = if room > 0.0 && room <= MAX_LABEL_ROOM {
        labels(center, half, unit, 1.0 - room)
    } else {
        Vec::new()
    };
    RowValues { labels, zero }
}

/// The labels of a row spanning `center` ± `half` in `unit`, within `reach` half rows of
/// its middle.
fn labels(center: f64, half: f64, unit: &str, reach: f64) -> Vec<RowLabel> {
    let Some(mut step) = round_below(half) else {
        return Vec::new();
    };
    // Labels a little more than their height apart: the next round step while closer.
    let height = 2.0 * (1.0 - reach);
    while step / half < LABEL_SPACING * height {
        match round_below(step * 2.6) {
            Some(next) => step = next,
            None => return Vec::new(),
        }
    }
    let middle = || {
        vec![RowLabel {
            offset: 0.0,
            text: baseline_text(center, step, unit),
        }]
    };
    if center.abs() >= MAX_STEPS * step {
        return middle();
    }
    let decimals = decimals_for(step);
    let first = ((center - reach * half) / step).ceil() as i64;
    let last = ((center + reach * half) / step).floor() as i64;
    if first > last {
        return middle();
    }
    (first..=last)
        .rev()
        .enumerate()
        .map(|(i, k)| {
            let value = k as f64 * step;
            let number = format_number(value, decimals);
            RowLabel {
                offset: (value - center) / half,
                text: if i == 0 {
                    with_unit(number, unit)
                } else {
                    number
                },
            }
        })
        .collect()
}

/// `center`, in `unit` with the prefix that suits it ("−248.31 mV" rather than −248310 µV),
/// to the decimals `step` needs.
fn baseline_text(center: f64, step: f64, unit: &str) -> String {
    if center == 0.0 {
        return with_unit(format_number(0.0, decimals_for(step)), unit);
    }
    let (scaled, unit) = fitted(center.abs(), unit);
    let step = step * scaled / center.abs();
    with_unit(
        format_number(scaled.copysign(center), decimals_for(step)),
        &unit,
    )
}

/// The decimals that tell values `step` apart: none for 20, one for 0.5, three for 0.002.
fn decimals_for(step: f64) -> usize {
    // With a little slack, as log10 of a power of ten can miss it slightly.
    ((-step.log10() - 1e-9).ceil().max(0.0) as usize).min(MAX_DECIMALS)
}

/// `value` with `decimals` decimals and a minus sign (U+2212) where negative; never "−0".
pub fn format_number(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    match text.strip_prefix('-') {
        Some(rest) if rest.chars().any(|c| c.is_ascii_digit() && c != '0') => {
            format!("\u{2212}{rest}")
        }
        Some(rest) => rest.to_owned(),
        None => text,
    }
}

fn with_unit(number: String, unit: &str) -> String {
    if unit.is_empty() {
        number
    } else {
        format!("{number} {unit}")
    }
}

/// The edge of its row a trace has wholly left by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Above,
    Below,
}

/// Which edge of its row a trace has left by when all it draws in the window, from `low`
/// to `high`, lies beyond it: the row spans `baseline` ± `amplitude` (all in the
/// channel's own unit). `None` while any of it is in the row, or without a finite scale.
pub fn edge(baseline: f64, amplitude: f64, (low, high): (f64, f64)) -> Option<Edge> {
    if !(baseline.is_finite() && amplitude.is_finite() && amplitude > 0.0) {
        return None;
    }
    if low > baseline + amplitude {
        Some(Edge::Above)
    } else if high < baseline - amplitude {
        Some(Edge::Below)
    } else {
        None
    }
}
