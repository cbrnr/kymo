//! Channel types' settings: what each type starts with, and what was set for it, by name.
//!
//! A type is a name ([`ChannelKind`]); kymo knows some names ([`kymo_core::KNOWN_KINDS`])
//! and gives them starting values, and any other name starts as misc does. What is set for a
//! type (its color, whether it removes the offset, whether each of its channels is scaled on
//! its own) is kept under its name and applies wherever the name appears.

use std::collections::{BTreeMap, HashMap};

use eframe::egui::Color32;
use kymo_core::{ChannelKind, KNOWN_KINDS, Quantity};

use crate::view::{STANDARD_ROW_MM, Snap, snap_sensitivity};

/// What a type starts with, before anything is set for it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Start {
    /// Amplitude per channel spacing in SI units, as MNE's `scalings` for `raw.plot`, in
    /// [`quantity`](Self::quantity).
    pub amplitude: f64,
    /// The quantity the amplitude is in (volts for EEG); `None` for types of any quantity
    /// (misc, respiration), whose channels start at the amplitude in whatever unit.
    pub quantity: Option<Quantity>,
    /// Whether its channels remove the offset: centered on their mean over the window and read
    /// from it (else centered on their mean over the whole recording and read as they
    /// are).
    pub remove_offset: bool,
    /// Whether each of its channels is scaled on its own.
    pub own_scale: bool,
}

/// What `kind` starts with. Brain signals, EOG, ECG and EMG are centered on the window and
/// share an amplitude per quantity, which is compared across channels (a flat or bad channel
/// must not be blown up, an artifact must not shrink its channel). Respiration, other
/// biological signals, MNE's other types, misc and types kymo doesn't know are centered on
/// the whole recording, so they stay put while the window moves and keep their shape across
/// the recording (flow, pressure, temperature, oxygen saturation, eye position), and are
/// scaled per channel, as their channels measure different things. Stim channels are never
/// centered and always scaled per channel, as one may hold single bits and another large
/// combined codes.
pub fn start(kind: &ChannelKind) -> Start {
    use Quantity::{FieldGradient, MagneticField, Voltage};
    let shared = |amplitude, quantity| Start {
        amplitude,
        quantity: Some(quantity),
        remove_offset: true,
        own_scale: false,
    };
    let level = |amplitude, quantity| Start {
        amplitude,
        quantity,
        remove_offset: false,
        own_scale: true,
    };
    match kind.key() {
        "eeg" => shared(20e-6, Voltage),
        "eog" | "heog" | "veog" => shared(150e-6, Voltage),
        "ecg" => shared(5e-4, Voltage),
        "emg" => shared(1e-3, Voltage),
        "mag" | "ref_meg" => shared(1e-12, MagneticField),
        "grad" => shared(4e-11, FieldGradient),
        "seeg" | "ecog" | "dbs" => shared(1e-4, Voltage),
        "resp" => level(1.0, None),
        "bio" | "sao2" | "ppg" => level(1e-6, Some(Voltage)),
        "stim" => Start {
            amplitude: 1.0,
            quantity: None,
            remove_offset: false,
            own_scale: true,
        },
        "chpi" => level(1e-4, None),
        "hbo" | "hbr" => level(1e-5, None),
        "fnirs_cw_amplitude" | "fnirs_fd_ac_amplitude" | "fnirs_od" | "csd" => level(0.02, None),
        "fnirs_fd_phase" | "eyegaze" => level(0.2, None),
        "fnirs_td_moments_mean" => level(1e-10, None),
        "fnirs_td_moments_variance" => level(1e-20, None),
        "dipole" => level(1e-7, None),
        "gof" => level(100.0, None),
        "temperature" => level(0.1, None),
        "pupil" => level(0.01, None),
        "whitened" => level(10.0, None),
        _ => level(1.0, None),
    }
}

/// The sensitivity `kind`'s channels show at with Paper Scale unless one is set for it, per
/// millimeter in SI units of its quantity (V/mm for EEG) or in its channels' own units:
/// 7 µV/mm for EEG and 100 µV/mm for ECG, as on clinical paper, and for other types its
/// starting amplitude over a 10 mm row rounded to a step of [`SENSITIVITIES`]. `None` for
/// stim channels, which keep their row.
///
/// [`SENSITIVITIES`]: crate::view::SENSITIVITIES
pub fn standard_sensitivity(kind: &ChannelKind) -> Option<f64> {
    match kind.key() {
        _ if kind.is_stim() => None,
        "eeg" => Some(7e-6),
        "ecg" => Some(1e-4),
        _ => Some(snap_sensitivity(
            start(kind).amplitude / STANDARD_ROW_MM,
            Snap::Nearest,
        )),
    }
}

/// Where `kind`'s channels come within a stream: the known types in their order (EEG, MEG,
/// EOG, ECG, then the others), then the types kymo doesn't know (among themselves in the
/// order `first_seen` gives, their first channel's place in the file), then misc and stim.
pub fn rank(kind: &ChannelKind, first_seen: &HashMap<ChannelKind, usize>) -> (usize, usize) {
    let known = KNOWN_KINDS.len();
    match KNOWN_KINDS.iter().position(|k| k.key == kind.key()) {
        Some(_) if *kind == ChannelKind::MISC => (known + 1, 0),
        Some(_) if kind.is_stim() => (known + 2, 0),
        Some(i) => (i, 0),
        None => (known, first_seen.get(kind).copied().unwrap_or(usize::MAX)),
    }
}

/// What was set for one type; `None` keeps the type's start ([`start`]) or default color.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TypeSet {
    /// The type's name as first set (how a type kymo doesn't know is shown).
    pub name: String,
    pub color: Option<Color32>,
    pub remove_offset: Option<bool>,
    pub own_scale: Option<bool>,
    /// The sensitivity its channels start at with Paper Scale, per millimeter: SI units in
    /// the type's quantity (V/mm for EEG), or the channels' own units for a type without
    /// one; `None` keeps its [`standard_sensitivity`].
    pub sensitivity: Option<f64>,
}

impl TypeSet {
    /// Whether anything but the color was set.
    fn options_set(&self) -> bool {
        self.remove_offset.is_some() || self.own_scale.is_some() || self.sensitivity.is_some()
    }
}

/// What was set per type, by the type's key. A known type's entry holds only what differs
/// from its start and goes once nothing does; a type kymo doesn't know keeps its entry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TypeSettings {
    set: BTreeMap<String, TypeSet>,
}

impl TypeSettings {
    /// Whether `kind`'s channels remove the offset: as set, or as it starts; never stim
    /// channels.
    pub fn remove_offset(&self, kind: &ChannelKind) -> bool {
        !kind.is_stim()
            && self
                .get(kind)
                .and_then(|s| s.remove_offset)
                .unwrap_or_else(|| start(kind).remove_offset)
    }

    /// Whether each of `kind`'s channels is scaled on its own: as set, or as it starts;
    /// always stim channels.
    pub fn own_scale(&self, kind: &ChannelKind) -> bool {
        kind.is_stim()
            || self
                .get(kind)
                .and_then(|s| s.own_scale)
                .unwrap_or_else(|| start(kind).own_scale)
    }

    /// The sensitivity `kind`'s channels show at with Paper Scale (see
    /// [`TypeSet::sensitivity`]): as set, or its [`standard_sensitivity`]; never for stim
    /// channels.
    pub fn sensitivity(&self, kind: &ChannelKind) -> Option<f64> {
        let standard = standard_sensitivity(kind)?;
        Some(
            self.get(kind)
                .and_then(|s| s.sensitivity)
                .unwrap_or(standard),
        )
    }

    /// Sets the sensitivity `kind`'s channels show at with Paper Scale; `None`, a value
    /// that isn't positive and finite, or the standard one returns it to the standard.
    pub fn set_sensitivity(&mut self, kind: &ChannelKind, sensitivity: Option<f64>) {
        let standard = standard_sensitivity(kind);
        let sensitivity = sensitivity.filter(|s| {
            s.is_finite()
                && *s > 0.0
                && standard.is_some_and(|standard| (s / standard - 1.0).abs() > 1e-9)
        });
        self.update(kind, |s| s.sensitivity = sensitivity);
    }

    /// The color picked for `kind`, if one was.
    pub fn color(&self, kind: &ChannelKind) -> Option<Color32> {
        self.get(kind).and_then(|s| s.color)
    }

    pub fn set_remove_offset(&mut self, kind: &ChannelKind, on: bool) {
        let differs = on != start(kind).remove_offset;
        self.update(kind, |s| s.remove_offset = differs.then_some(on));
    }

    pub fn set_own_scale(&mut self, kind: &ChannelKind, on: bool) {
        let differs = on != start(kind).own_scale;
        self.update(kind, |s| s.own_scale = differs.then_some(on));
    }

    /// Picks a color for `kind`, or with `None` returns it to its default.
    pub fn set_color(&mut self, kind: &ChannelKind, color: Option<Color32>) {
        self.update(kind, |s| s.color = color);
    }

    /// Whether anything set for `kind` differs from its start (its color, Remove Offset,
    /// scaling or Paper Scale sensitivity).
    pub fn changed(&self, kind: &ChannelKind) -> bool {
        self.get(kind)
            .is_some_and(|s| s.color.is_some() || s.options_set())
    }

    /// Whether `kind`'s Remove Offset, scaling or Paper Scale sensitivity differs from its
    /// start (not its color, which its swatch shows).
    pub fn options_changed(&self, kind: &ChannelKind) -> bool {
        self.get(kind).is_some_and(TypeSet::options_set)
    }

    /// Whether `kind` has an entry: a known type that something differs for, or a type kymo
    /// doesn't know that something was ever set for (until it is forgotten).
    pub fn stored(&self, kind: &ChannelKind) -> bool {
        self.get(kind).is_some()
    }

    /// Returns `kind` to its start and default color. A type kymo doesn't know keeps its
    /// entry (see [`forget`](Self::forget)).
    pub fn reset(&mut self, kind: &ChannelKind) {
        self.update(kind, |s| {
            s.color = None;
            s.remove_offset = None;
            s.own_scale = None;
            s.sensitivity = None;
        });
    }

    /// Removes `kind`'s entry, which returns it to its start.
    pub fn forget(&mut self, kind: &ChannelKind) {
        self.set.remove(kind.key());
    }

    /// The types something was set for, by key, with what was set.
    pub fn entries(&self) -> impl Iterator<Item = &TypeSet> {
        self.set.values()
    }

    /// Keeps `set` for its type (by its name), as it is.
    pub fn insert(&mut self, set: TypeSet) {
        let key = ChannelKind::named(&set.name).key().to_owned();
        self.set.insert(key, set);
    }

    fn get(&self, kind: &ChannelKind) -> Option<&TypeSet> {
        self.set.get(kind.key())
    }

    fn update(&mut self, kind: &ChannelKind, change: impl FnOnce(&mut TypeSet)) {
        let set = self
            .set
            .entry(kind.key().to_owned())
            .or_insert_with(|| TypeSet {
                name: kind.name().to_owned(),
                ..TypeSet::default()
            });
        change(set);
        let empty = set.color.is_none() && !set.options_set();
        if empty && kind.known().is_some() {
            self.set.remove(kind.key());
        }
    }
}
