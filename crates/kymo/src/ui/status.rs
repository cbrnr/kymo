//! The status line's texts: build progress and the reading under the pointer.

use std::collections::HashMap;

use kymo_core::filter::Band;
use kymo_core::service::BuildProgress;

use super::axis::{Clock, decimals, format_time};
use super::readout::{Reading, format_sensitivity, per_mm};
#[cfg(doc)]
use crate::filters::OFF;
use crate::filters::cutoff_text;

/// Significant digits of values under the pointer.
const DIGITS: i32 = 4;

/// The pyramid build's state, or `None` once it is complete.
pub fn build_text(progress: &BuildProgress) -> Option<String> {
    if let Some(error) = &progress.error {
        return Some(format!("Overview stopped: {error}"));
    }
    if progress.complete {
        return None;
    }
    Some(format!("Building overview {:.0}%", percent(progress)))
}

/// The build of a filtered signal's overview, or `None` once it is complete.
pub fn filtering_text(progress: &BuildProgress) -> Option<String> {
    if let Some(error) = &progress.error {
        return Some(format!("Filtering stopped: {error}"));
    }
    (!progress.complete).then(|| format!("Filtering {:.0}%", percent(progress)))
}

/// How much of a build is done, rounded down, so 100% only shows when it is complete.
fn percent(progress: &BuildProgress) -> f64 {
    (progress.fraction() * 100.0).floor().clamp(0.0, 99.0)
}

/// The cutoffs channels on screen are filtered with, for the status line: "EEG, EOG
/// 0.5–40 Hz · EMG ≥ 10 Hz", without the types' names if every type on screen has the same.
/// `types` are the types on screen with their cutoffs, [`OFF`] for those not filtered, which
/// are left out.
pub fn filters_text(types: &[(String, Band)]) -> String {
    let mut groups: Vec<(Band, Vec<&str>)> = Vec::new();
    for (name, band) in types {
        match groups.iter_mut().find(|(b, _)| b == band) {
            Some((_, names)) => names.push(name),
            None => groups.push((*band, vec![name])),
        }
    }
    let named = groups.len() > 1;
    let parts = groups.iter().filter_map(|(band, names)| {
        let cutoffs = match (band.high_pass(), band.low_pass()) {
            (Some(high), Some(low)) => format!("{}–{} Hz", cutoff_text(high), cutoff_text(low)),
            (Some(high), None) => format!("≥ {} Hz", cutoff_text(high)),
            (None, Some(low)) => format!("≤ {} Hz", cutoff_text(low)),
            (None, None) => return None,
        };
        Some(if named {
            format!("{} {cutoffs}", names.join(", "))
        } else {
            cutoffs
        })
    });
    parts.collect::<Vec<_>>().join(" · ")
}

/// `value` with [`DIGITS`] significant digits (whole numbers in full), and its unit.
pub fn format_value(value: f64, unit: &str) -> String {
    format_significant(value, DIGITS, unit)
}

/// `value` with `digits` significant digits (whole numbers in full), and its unit.
pub fn format_significant(value: f64, digits: i32, unit: &str) -> String {
    let number = format_number(value, digits);
    if unit.is_empty() {
        number
    } else {
        format!("{number} {unit}")
    }
}

fn format_number(value: f64, digits: i32) -> String {
    if !value.is_finite() {
        return format!("{value}");
    }
    let decimals = if value == 0.0 {
        0
    } else {
        (digits - 1 - value.abs().log10().floor() as i32).clamp(0, 12) as usize
    };
    let text = format!("{:.decimals$}", value.abs());
    // A rounded zero has no sign.
    if value < 0.0 && text.bytes().any(|b| (b'1'..=b'9').contains(&b)) {
        format!("−{text}")
    } else {
        text
    }
}

/// A type's sensitivity with a paper scale, for [`paper_text`]: its name, and its value
/// per millimeter in `unit`, a unit of its readings ("µV", "fT/cm").
#[derive(Clone, Debug, PartialEq)]
pub struct Sensitivity {
    pub name: String,
    pub value: f64,
    pub unit: String,
}

/// The paper scale in the status line: each type's sensitivity per millimeter, in the
/// prefix that suits it ("7 µV/mm", "500 nV/mm", "20 fT/cm per mm", "2 per mm" without a
/// unit), with the type's name if `named`, then the paper speed; "(not calibrated)" last
/// while the screen's size isn't calibrated.
pub fn paper_text(
    sensitivities: &[Sensitivity],
    named: bool,
    speed: f64,
    approximate: bool,
) -> String {
    let parts = sensitivities.iter().map(|s| {
        let (value, unit) = crate::scale_bar::fitted(s.value, &s.unit);
        let text = format!("{} {}", format_sensitivity(value), per_mm(&unit));
        if named {
            format!("{} {text}", s.name)
        } else {
            text
        }
    });
    let text = parts
        .chain([format!("{} mm/s", format_sensitivity(speed))])
        .collect::<Vec<_>>()
        .join(" · ");
    if approximate {
        format!("{text} (not calibrated)")
    } else {
        text
    }
}

/// A reading as text: "−12.34 µV", or "−20.1 … 15.27 µV" for an envelope.
pub fn reading_text(reading: Reading, unit: &str) -> String {
    match reading {
        Reading::Value(v) => format_value(v, unit),
        Reading::Range { min, max } => format_value(min, "") + " … " + &format_value(max, unit),
    }
}

/// Decimals of a time readout at sampling rate `rate`: enough to tell samples apart.
pub fn time_decimals(rate: f64) -> usize {
    if rate > 1.0 && rate.is_finite() {
        (rate.log10().ceil() as usize).min(6)
    } else {
        0
    }
}

/// Decimals of the window's start and end in the status line, for a window `span` seconds
/// long: tenths for 20 s, none from 100 s up, hundredths below 10 s.
pub fn range_decimals(span: f64) -> usize {
    decimals(span / 100.0)
}

/// The window from `start` to `end` on `clock`: "0:12.5 to 0:32.5".
pub fn range_text(start: f64, end: f64, decimals: usize, clock: Clock) -> String {
    super::axis::range_text(start, end, decimals, clock)
}

/// "12.345 s · Fp1 −12.34 µV": the time under the pointer, and the channel's reading
/// there if there is one.
pub fn pointer_text(
    time: f64,
    decimals: usize,
    clock: Clock,
    channel: Option<(&str, Option<String>)>,
) -> String {
    let mut text = format_time(time, decimals, clock);
    if let Some((name, reading)) = channel {
        text += " · ";
        text += name;
        if let Some(reading) = reading {
            text += " ";
            text += &reading;
        }
    }
    text
}

/// The selected annotation: "BAD at 0:12.345 for 1.500 s" ("for 1:35.000" from a minute
/// up), or "spike at 0:12.345" for an event.
pub fn selection_text(
    description: &str,
    onset: f64,
    duration: f64,
    decimals: usize,
    clock: Clock,
) -> String {
    let start = format_time(onset, decimals, clock);
    if duration > 0.0 {
        // A length, on its own clock rather than the recording's.
        let length = format_time(duration, decimals, Clock::for_end(duration));
        format!("{description} at {start} for {length}")
    } else {
        format!("{description} at {start}")
    }
}

/// Descriptions named in [`annotations_text`] before the rest are counted.
const DESCRIPTIONS: usize = 3;

/// The annotations under the pointer by description, in order of first appearance, with a
/// count if there are several: "spike ×3, sleep stage N2, +2 more".
pub fn annotations_text<'a>(descriptions: impl IntoIterator<Item = &'a str>) -> String {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    let mut index = HashMap::new();
    for description in descriptions {
        let i = *index.entry(description).or_insert_with(|| {
            counts.push((description, 0));
            counts.len() - 1
        });
        counts[i].1 += 1;
    }
    let mut parts: Vec<String> = counts
        .iter()
        .take(DESCRIPTIONS)
        .map(|&(d, n)| {
            if n > 1 {
                format!("{d} ×{n}")
            } else {
                d.to_owned()
            }
        })
        .collect();
    if counts.len() > DESCRIPTIONS {
        parts.push(format!("+{} more", counts.len() - DESCRIPTIONS));
    }
    parts.join(", ")
}
