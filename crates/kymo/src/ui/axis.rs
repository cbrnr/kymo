//! The time axis: tick steps that leave room for their labels, and how times are written.
//!
//! Times are seconds from the recording start. A view ending before a minute writes them as
//! seconds ("12.5 s"); longer ones as minutes or hours ("2:30", "1:02:03.5"). The decimals
//! follow the tick step, so neighboring labels always differ. With Show Clock Time, they are
//! times of day instead (see [`WallClock`]).

use std::ops::Range;

/// Steps from one second up; shorter steps are 1, 2 or 5 × 10ᵏ s, longer ones whole days
/// times 1, 2 or 5 × 10ᵏ.
const STEPS: [f64; 18] = [
    1.0, 2.0, 5.0, 10.0, 15.0, 30.0, // seconds
    60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, // minutes
    3600.0, 7200.0, 10800.0, 21600.0, 43200.0, 86400.0, // hours
];

/// The most ticks [`ticks`] returns, whatever the input.
pub const MAX_TICKS: usize = 1000;

#[derive(Clone, Debug, PartialEq)]
pub struct Tick {
    /// Seconds from the recording start.
    pub time: f64,
    pub label: String,
}

/// How a view writes its times.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Clock {
    /// "12.5 s"
    Seconds,
    /// "2:30.5"
    Minutes,
    /// "1:02:03.5"
    Hours,
    /// The time of day: "23:15:30.5", or "Dec 2 01:30:00.5" for a recording over several
    /// days.
    Wall(WallClock),
}

impl Clock {
    /// The clock for a view (or recording) ending at `end` seconds.
    pub fn for_end(end: f64) -> Clock {
        if end < 60.0 {
            Clock::Seconds
        } else if end < 3600.0 {
            Clock::Minutes
        } else {
            Clock::Hours
        }
    }
}

/// The smallest round step that puts ticks at least `min_spacing` apart on an axis `width`
/// long showing `span` seconds; `None` if there is nothing to divide.
pub fn step(span: f64, width: f64, min_spacing: f64) -> Option<f64> {
    if !(span > 0.0 && width > 0.0 && span.is_finite() && width.is_finite()) {
        return None;
    }
    let least = span * min_spacing.max(0.0) / width;
    if !least.is_finite() {
        return None;
    }
    let one_two_five = |least: f64, unit: f64| {
        let decade = 10f64.powf((least / unit).log10().floor()) * unit;
        [1.0, 2.0, 5.0, 10.0]
            .into_iter()
            .map(|m| m * decade)
            .find(|&s| s >= least)
    };
    if least <= 0.0 {
        return None;
    }
    if least < 1.0 {
        return one_two_five(least, 1.0).map(|s| s.min(1.0));
    }
    STEPS
        .into_iter()
        .find(|&s| s >= least)
        .or_else(|| one_two_five(least, 86400.0))
}

/// Decimals that write every multiple of `step` exactly: none from a second up.
pub fn decimals(step: f64) -> usize {
    if step >= 1.0 || step.is_nan() || step <= 0.0 {
        0
    } else {
        // 0.1 → 1, 0.2 → 1, 0.05 → 2; the slack absorbs log10's rounding at powers of ten.
        (-step.log10() - 1e-9).ceil() as usize
    }
}

/// Ticks for the times `time` on an axis `width` long, at least `min_spacing` apart.
pub fn ticks(time: Range<f64>, width: f64, min_spacing: f64) -> Vec<Tick> {
    let span = time.end - time.start;
    let Some(step) = step(span, width, min_spacing) else {
        return Vec::new();
    };
    let clock = Clock::for_end(time.end);
    let decimals = decimals(step);
    let first = (time.start / step).ceil();
    let last = (time.end / step).floor();
    if !(first.is_finite() && last.is_finite()) || last < first {
        return Vec::new();
    }
    let count = ((last - first) as usize + 1).min(MAX_TICKS);
    (0..count)
        .map(|k| {
            let time = (first + k as f64) * step;
            Tick {
                time,
                label: format_time(time, decimals, clock),
            }
        })
        .collect()
}

/// `t` seconds written with `decimals` decimals on `clock`.
pub fn format_time(t: f64, decimals: usize, clock: Clock) -> String {
    if !t.is_finite() {
        return format!("{t}");
    }
    if let Clock::Wall(wall) = clock {
        return wall.format(t, decimals);
    }
    let sign = if t < 0.0 { "−" } else { "" };
    let decimals = decimals.min(9);
    let scale = 10u64.pow(decimals as u32);
    // Rounded once, in whole units of the last decimal, so 59.99 never shows as "0:60".
    let units = (t.abs() * scale as f64).round() as u64;
    let (whole, fraction) = (units / scale, units % scale);
    let fraction = if decimals == 0 {
        String::new()
    } else {
        format!(".{fraction:0decimals$}")
    };
    match clock {
        Clock::Seconds => format!("{sign}{whole}{fraction} s"),
        Clock::Minutes => format!("{sign}{}:{:02}{fraction}", whole / 60, whole % 60),
        Clock::Hours | Clock::Wall(_) => format!(
            "{sign}{}:{:02}:{:02}{fraction}",
            whole / 3600,
            whole / 60 % 60,
            whole % 60
        ),
    }
}

/// The times from `start` to `end` on `clock`: "0:12.5 to 0:32.5", the date once where
/// both have the same ("Dec 2 01:30:00 to 01:30:20").
pub fn range_text(start: f64, end: f64, decimals: usize, clock: Clock) -> String {
    let (start, end) = (
        format_time(start, decimals, clock),
        format_time(end, decimals, clock),
    );
    let same_day = match (start.rsplit_once(' '), end.rsplit_once(' ')) {
        (Some((day, _)), Some((other, time))) if day == other => Some(time),
        _ => None,
    };
    match same_day.filter(|_| matches!(clock, Clock::Wall(_))) {
        Some(time) => format!("{start} to {time}"),
        None => format!("{start} to {end}"),
    }
}

/// Seconds in a day.
const DAY: f64 = 86400.0;

/// Times of day: the recording's start time (as the file has it, without a time zone)
/// plus the seconds from it, on round times of day on the axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallClock {
    /// The start's date.
    date: jiff::civil::Date,
    /// Seconds from that date's midnight to the start.
    origin: f64,
    /// Seconds the recording lasts.
    duration: f64,
}

/// Why a written time of day isn't one to go to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unreadable {
    /// The text isn't a time.
    NotATime,
    /// The recording doesn't have the time.
    Outside,
}

impl WallClock {
    /// The clock of a recording starting at `start` that lasts `duration` seconds.
    pub fn new(start: jiff::civil::DateTime, duration: f64) -> WallClock {
        let time = start.time();
        let origin = f64::from(time.hour()) * 3600.0
            + f64::from(time.minute()) * 60.0
            + f64::from(time.second())
            + f64::from(time.subsec_nanosecond()) * 1e-9;
        WallClock {
            date: start.date(),
            origin,
            duration: if duration.is_finite() {
                duration.max(0.0)
            } else {
                0.0
            },
        }
    }

    /// Whether the recording goes on past the midnight after its start, so its times
    /// carry their date.
    pub fn dated(&self) -> bool {
        self.origin + self.duration >= DAY
    }

    /// The date `days` after the start's, as "Dec 2"; `None` beyond the calendar.
    fn date_text(&self, days: i64) -> Option<String> {
        let date = self
            .date
            .checked_add(jiff::Span::new().try_days(days).ok()?)
            .ok()?;
        Some(date.strftime("%b %-d").to_string())
    }

    /// Seconds `t` from the start rounded once to `decimals` decimals: the days from the
    /// start's date, the whole seconds of that day, and the decimals as digits.
    fn split(&self, t: f64, decimals: usize) -> (i64, i64, String) {
        let decimals = decimals.min(9);
        let scale = 10i64.pow(decimals as u32);
        // Rounded once, in whole units of the last decimal, so 23:59:59.99 never shows as
        // "23:59:60".
        let units = ((self.origin + t) * scale as f64).round() as i64;
        let (whole, fraction) = (units.div_euclid(scale), units.rem_euclid(scale));
        let fraction = if decimals == 0 {
            String::new()
        } else {
            format!(".{fraction:0decimals$}")
        };
        (whole.div_euclid(86400), whole.rem_euclid(86400), fraction)
    }

    /// `t` seconds from the start as a time of day, with `decimals` decimals, after its
    /// date where the recording goes on past midnight: "23:15:30.5", "Dec 2 01:30:00".
    pub fn format(&self, t: f64, decimals: usize) -> String {
        let (days, seconds, fraction) = self.split(t, decimals);
        let time = format!(
            "{:02}:{:02}:{:02}{fraction}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        );
        match self.dated().then(|| self.date_text(days)).flatten() {
            Some(date) => format!("{date} {time}"),
            None => time,
        }
    }

    /// `t` seconds from the start as [`WallClock::format`] writes it to the millisecond,
    /// trailing zeros dropped: "23:15:30.5", "Dec 2 01:30:00".
    pub fn text(&self, t: f64) -> String {
        let text = self.format(t, 3);
        let trimmed = text.trim_end_matches('0');
        trimmed.strip_suffix('.').unwrap_or(trimmed).to_owned()
    }

    /// Ticks for the times `time` (from the start) on an axis `width` long, at least
    /// `min_spacing` apart, on round times of day: "23:15" from minute steps on, "23:15:30"
    /// below, "23:15:30.25" below a second; the date at midnight ("Dec 2").
    pub fn ticks(&self, time: Range<f64>, width: f64, min_spacing: f64) -> Vec<Tick> {
        let span = time.end - time.start;
        let Some(step) = step(span, width, min_spacing) else {
            return Vec::new();
        };
        let decimals = decimals(step);
        // Counted from the start date's midnight, so steps fall on round times of day.
        let first = ((self.origin + time.start) / step).ceil();
        let last = ((self.origin + time.end) / step).floor();
        if !(first.is_finite() && last.is_finite()) || last < first {
            return Vec::new();
        }
        let count = ((last - first) as usize + 1).min(MAX_TICKS);
        (0..count)
            .map(|k| {
                let clock = (first + k as f64) * step;
                let time = clock - self.origin;
                let (days, seconds, fraction) = self.split(time, decimals);
                let midnight = seconds == 0 && fraction.bytes().all(|b| b == b'.' || b == b'0');
                let label = match midnight.then(|| self.date_text(days)).flatten() {
                    Some(date) => date,
                    None if step >= 60.0 => {
                        format!("{:02}:{:02}", seconds / 3600, seconds / 60 % 60)
                    }
                    None => format!(
                        "{:02}:{:02}:{:02}{fraction}",
                        seconds / 3600,
                        seconds / 60 % 60,
                        seconds % 60
                    ),
                };
                Tick { time, label }
            })
            .collect()
    }

    /// The seconds from the start of a time of day as people write it: hours and minutes
    /// ("23:15") or hours, minutes and seconds ("23:15:30.5", with a decimal point or
    /// comma), after a date as [`WallClock::format`] writes it ("Dec 2 01:30") for that
    /// day. Without a date, the first time it is at or after the start; a time less than a
    /// second before the start (the start time's fraction left out) is the start.
    pub fn parse(&self, text: &str) -> Result<f64, Unreadable> {
        let text = text.trim();
        let (date, time) = match text.rsplit_once(char::is_whitespace) {
            Some((date, time)) => (Some(date.trim()), time),
            None => (None, text),
        };
        let seconds = parse_time_of_day(time).ok_or(Unreadable::NotATime)?;
        let from_start = seconds - self.origin;
        let days = match date {
            Some(date) => {
                let date = parse_date(date).ok_or(Unreadable::NotATime)?;
                // The recording's first day with that month and day.
                let last = ((self.origin + self.duration) / DAY).floor() as i64;
                (0..=last)
                    .find(|&days| self.date_text(days).is_some_and(|d| d == date))
                    .ok_or(Unreadable::Outside)? as f64
            }
            None if from_start > -1.0 => 0.0,
            None => 1.0,
        };
        let t = days * DAY + from_start;
        if t > -1.0 && t <= self.duration {
            Ok(t.max(0.0))
        } else {
            Err(Unreadable::Outside)
        }
    }
}

/// Seconds from midnight of a time of day: "23:15" or "23:15:30.5" (also "7:05" and
/// "23:15:30,5"); `None` for anything else.
fn parse_time_of_day(text: &str) -> Option<f64> {
    let text = text.replace(',', ".");
    let parts: Vec<&str> = text.split(':').collect();
    let two_digits = |part: &str, below: u32| {
        let value: u32 = part.parse().ok()?;
        (part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit()) && value < below)
            .then_some(f64::from(value))
    };
    let (hours, minutes, seconds) = match parts[..] {
        [h, m] => (h, m, None),
        [h, m, s] => (h, m, Some(s)),
        _ => return None,
    };
    let hours = if hours.len() == 1 {
        two_digits(&format!("0{hours}"), 24)?
    } else {
        two_digits(hours, 24)?
    };
    let mut total = hours * 3600.0 + two_digits(minutes, 60)? * 60.0;
    if let Some(seconds) = seconds {
        let (whole, fraction) = seconds.split_once('.').unwrap_or((seconds, ""));
        total += two_digits(whole, 60)?;
        if !fraction.is_empty() {
            if !fraction.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            total += format!("0.{fraction}").parse::<f64>().ok()?;
        }
    }
    Some(total)
}

/// A date as [`WallClock::format`] writes it ("Dec 2"), in any case and with any space
/// between month and day, written that way; `None` if it isn't one.
fn parse_date(text: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut words = text.split_whitespace();
    let (month, day) = (words.next()?, words.next()?);
    if words.next().is_some() || day.len() > 2 || !day.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let month = MONTHS.into_iter().find(|m| m.eq_ignore_ascii_case(month))?;
    let day: u8 = day.parse().ok()?;
    (1..=31).contains(&day).then(|| format!("{month} {day}"))
}

/// A time as people write it, the inverse of [`format_time`]: seconds ("90", "12.5 s"),
/// minutes and seconds ("1:30"), or hours, minutes and seconds ("1:02:03.5"), with a
/// decimal point or comma. Parts after a colon have two digits below 60; the first part
/// may be any size ("75:00"). `None` for anything else, negative times included.
pub fn parse_time(text: &str) -> Option<f64> {
    let text = text.trim();
    let text = text
        .strip_suffix('s')
        .map_or(text, str::trim_end)
        .replace(',', ".");
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let number = |part: &str| {
        let digits = part.chars().all(|c| c.is_ascii_digit() || c == '.');
        let value: f64 = part.parse().ok()?;
        (digits && !part.is_empty() && part != ".").then_some(value)
    };
    let (last, leading) = parts.split_last()?;
    let mut seconds = 0.0;
    for (i, part) in leading.iter().enumerate() {
        // Whole hours or minutes; after the first, two digits below 60.
        if !part.chars().all(|c| c.is_ascii_digit()) || part.is_empty() {
            return None;
        }
        if i > 0 && (part.len() != 2 || number(part)? >= 60.0) {
            return None;
        }
        seconds = seconds * 60.0 + number(part)?;
    }
    let tail = number(last)?;
    if !leading.is_empty() {
        let whole = last.split('.').next().unwrap_or("");
        if whole.len() != 2 || tail >= 60.0 {
            return None;
        }
    }
    Some(seconds * 60f64.powi(i32::from(!leading.is_empty())) + tail).filter(|t| t.is_finite())
}
