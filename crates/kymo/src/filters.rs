//! The cutoffs channel types are filtered with for display: what each type starts with, and
//! what was set for it, by name, as [`crate::types`] has their other settings.

use std::collections::BTreeMap;

use kymo_core::filter::Band;
use kymo_core::{ChannelId, ChannelKind, Recording};

use crate::view::{Snap, snap_cutoff};

/// The lowest cutoff that can be set, in Hz.
pub const LOWEST_CUTOFF: f64 = 0.1;

/// The highest cutoff that can be set, in Hz, above half of any recording's sampling rate.
pub const HIGHEST_CUTOFF: f64 = 1e6;

/// One of a band's two cutoffs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    /// The cutoff of the high-pass, below which a filter removes the signal.
    High,
    /// The cutoff of the low-pass, above which it does.
    Low,
}

impl Side {
    pub const BOTH: [Side; 2] = [Side::High, Side::Low];

    pub fn name(self) -> &'static str {
        match self {
            Side::High => "High-Pass",
            Side::Low => "Low-Pass",
        }
    }

    /// `band`'s cutoff on this side, `None` if it is off.
    pub fn of(self, band: Band) -> Option<f64> {
        match self {
            Side::High => band.high_pass(),
            Side::Low => band.low_pass(),
        }
    }
}

/// The cutoffs `kind`'s channels start with, either of them off: what is usually looked at
/// in EEG, MEG, EOG and ECG, without slow drifts and most of the line noise; for
/// intracranial channels and EMG, whose fast activity is of interest, only the drifts (and
/// movement) are removed. Others aren't filtered, as their level or their steps matter.
pub fn starting_band(kind: &ChannelKind) -> Band {
    let (high, low) = match kind.key() {
        "eeg" | "mag" | "grad" | "ref_meg" | "eog" | "heog" | "veog" | "ecg" => {
            (Some(0.5), Some(40.0))
        }
        "seeg" | "ecog" | "dbs" => (Some(0.5), None),
        "emg" => (Some(10.0), None),
        _ => (None, None),
    };
    Band::new(high, low).unwrap_or(OFF)
}

/// Neither cutoff: nothing is filtered.
pub const OFF: Band = Band::OPEN;

/// Why cutoffs can't be set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// One is below [`LOWEST_CUTOFF`].
    TooLow,
    /// The high-pass isn't below the low-pass, so nothing would be left.
    Empty,
}

impl Refused {
    pub fn text(self) -> &'static str {
        match self {
            Refused::TooLow => "The lowest cutoff is 0.1 Hz.",
            Refused::Empty => "The high-pass must be below the low-pass.",
        }
    }
}

/// The band of two cutoffs, if they can be set.
pub fn band(high_pass: Option<f64>, low_pass: Option<f64>) -> Result<Band, Refused> {
    let too_low = |cutoff: f64| cutoff.is_nan() || cutoff < LOWEST_CUTOFF;
    if [high_pass, low_pass].into_iter().flatten().any(too_low) {
        return Err(Refused::TooLow);
    }
    Band::new(high_pass, low_pass).map_err(|_| Refused::Empty)
}

/// `band` with `cutoff` on `side`, if that can be set.
pub fn with(band_now: Band, side: Side, cutoff: Option<f64>) -> Result<Band, Refused> {
    match side {
        Side::High => band(cutoff, band_now.low_pass()),
        Side::Low => band(band_now.high_pass(), cutoff),
    }
}

/// The cutoff a step (up, or down) from `cutoff` on `side`, through 0.1, 0.2, 0.3, 0.5, 0.7
/// and 1 Hz times powers of ten: off comes below the lowest for a high-pass, and above the
/// highest below `limit` (half the sampling rate) for a low-pass.
pub fn step(side: Side, cutoff: Option<f64>, up: bool, limit: f64) -> Option<f64> {
    let snap = if up { Snap::Next } else { Snap::Previous };
    match (side, cutoff) {
        (Side::High, None) => up.then_some(LOWEST_CUTOFF),
        (Side::Low, None) => {
            let highest = snap_cutoff(limit, Snap::Previous);
            (!up && highest >= LOWEST_CUTOFF).then_some(highest)
        }
        (Side::High, Some(cutoff)) => {
            let next = snap_cutoff(cutoff, snap);
            (up || next >= LOWEST_CUTOFF).then_some(next.max(LOWEST_CUTOFF))
        }
        (Side::Low, Some(cutoff)) => {
            let next = snap_cutoff(cutoff, snap).max(LOWEST_CUTOFF);
            (!up || next < limit).then_some(next)
        }
    }
}

/// A cutoff or rate in Hz as text, with every digit it has.
pub fn cutoff_text(hz: f64) -> String {
    hz.to_string()
}

/// The part of `band` that filters `channel` in `recording`, `None` if none does: a filter
/// needs evenly spaced samples, and cutoffs below half their rate.
pub fn applied(recording: &Recording, channel: ChannelId, band: Band) -> Option<Band> {
    let grid = recording.grid(recording.channel(channel).grid);
    let applied = band.at_rate(grid.rate());
    (grid.times().is_none() && applied != OFF).then_some(applied)
}

/// What was set per type, by the type's key: only what differs from its
/// [`starting_band`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TypeFilters {
    /// The type's name as first set, and its cutoffs.
    set: BTreeMap<String, (String, Band)>,
}

impl TypeFilters {
    /// The cutoffs of `kind`'s channels: as set, or as it starts; never any for stim
    /// channels.
    pub fn band(&self, kind: &ChannelKind) -> Band {
        if kind.is_stim() {
            return OFF;
        }
        self.set
            .get(kind.key())
            .map_or_else(|| starting_band(kind), |(_, band)| *band)
    }

    pub fn set(&mut self, kind: &ChannelKind, band: Band) {
        if band == starting_band(kind) || kind.is_stim() {
            self.set.remove(kind.key());
        } else {
            let entry = (kind.name().to_owned(), band);
            self.set.insert(kind.key().to_owned(), entry);
        }
    }

    /// Whether `kind`'s cutoffs differ from those it starts with.
    pub fn changed(&self, kind: &ChannelKind) -> bool {
        self.set.contains_key(kind.key())
    }

    /// Returns `kind` to the cutoffs it starts with.
    pub fn reset(&mut self, kind: &ChannelKind) {
        self.set.remove(kind.key());
    }

    /// The names and cutoffs of the types whose cutoffs differ from those they start with.
    pub fn entries(&self) -> impl Iterator<Item = (&str, Band)> {
        self.set.values().map(|(name, band)| (name.as_str(), *band))
    }
}
