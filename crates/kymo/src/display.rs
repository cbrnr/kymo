//! Physical size on screen: how many pixels a millimeter takes on the monitor the window is
//! on, for a scale fixed in units per millimeter.
//!
//! A monitor's width in millimeters comes from a calibration (kept per monitor, see
//! [`Calibrations`]), or else from what the system says about the monitor (on macOS, and on
//! Linux from the monitor's EDID), or else the window system's nominal 96 pixels per inch
//! at a scale of 1. Widths, not densities, are kept: a monitor keeps its width at every
//! resolution and scaling it is set to.

use std::collections::BTreeMap;

use crate::settings::{escape, unescape};

/// Pixels per inch the window systems take for a scale of 1, where nothing better is known.
pub const NOMINAL_PPI: f64 = 96.0;

/// Millimeters per inch.
pub const MM_PER_INCH: f64 = 25.4;

/// The densities a reported size may give, in pixels per millimeter (38 to 635 pixels per
/// inch): anything else is a placeholder (a projector's 0, an aspect ratio given as a size)
/// rather than a size.
const PLAUSIBLE_PX_PER_MM: std::ops::RangeInclusive<f64> = 1.5..=25.0;

/// How far a reported size's aspect ratio may be from the pixels', as a factor.
const ASPECT_TOLERANCE: f64 = 1.1;

/// The monitor the window is on, as far as its physical size goes.
#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    /// Its size in physical pixels at the resolution it is set to.
    pub pixels: [u32; 2],
    /// What its calibration is kept under: the monitor's identity where the system gives
    /// one (maker, model and serial number), else its resolution.
    pub key: String,
    /// Its width in millimeters as the system says, if it says something plausible.
    pub reported_width_mm: Option<f64>,
}

impl Monitor {
    /// A monitor nothing is known of but its size in pixels, keyed by that.
    pub fn unknown(pixels: [u32; 2]) -> Monitor {
        Monitor {
            pixels,
            key: format!("{}x{}", pixels[0], pixels[1]),
            reported_width_mm: None,
        }
    }
}

/// Where a [`Density`] comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// A calibration on this monitor.
    Calibrated,
    /// The size the system reports for the monitor: usually right, not always.
    Reported,
    /// The window system's nominal pixels per inch: a guess.
    Nominal,
}

/// Pixels per millimeter on a monitor, and where that comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Density {
    /// Physical pixels per millimeter.
    pub pixels_per_mm: f64,
    pub source: Source,
}

impl Density {
    /// egui points per millimeter, at egui's `pixels_per_point` (the system's scale times
    /// the zoom).
    pub fn points_per_mm(&self, pixels_per_point: f32) -> f64 {
        self.pixels_per_mm / f64::from(pixels_per_point)
    }

    /// The window system's nominal density at its scale `native_pixels_per_point`, for a
    /// monitor nothing is known of.
    pub fn nominal(native_pixels_per_point: f32) -> Density {
        let scale = f64::from(native_pixels_per_point);
        Density {
            pixels_per_mm: NOMINAL_PPI / MM_PER_INCH * if scale > 0.0 { scale } else { 1.0 },
            source: Source::Nominal,
        }
    }

    /// Whether it may be off by more than a ruler shows.
    pub fn approximate(&self) -> bool {
        self.source != Source::Calibrated
    }
}

/// The widths of the monitors calibrated, in millimeters, by [`Monitor::key`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Calibrations(BTreeMap<String, f64>);

impl Calibrations {
    pub fn new() -> Calibrations {
        Calibrations::default()
    }

    /// The width of the monitor kept under `key`, in millimeters.
    pub fn width_mm(&self, key: &str) -> Option<f64> {
        self.0.get(key).copied()
    }

    /// Keeps `width_mm` as the width of the monitor under `key`; a width that isn't
    /// positive and finite removes the calibration.
    pub fn set(&mut self, key: &str, width_mm: f64) {
        if width_mm.is_finite() && width_mm > 0.0 {
            self.0.insert(key.to_owned(), width_mm);
        } else {
            self.0.remove(key);
        }
    }

    /// A line per monitor: its width in millimeters, a tab and its key (backslashes and line
    /// breaks escaped).
    pub fn to_text(&self) -> String {
        self.0
            .iter()
            .map(|(key, width)| format!("{width}\t{}\n", escape(key)))
            .collect()
    }

    /// The inverse of [`to_text`](Self::to_text); unreadable lines are skipped.
    pub fn from_text(text: &str) -> Calibrations {
        let mut calibrations = Calibrations::new();
        for line in text.lines() {
            let Some((width, key)) = line.split_once('\t') else {
                continue;
            };
            if let (Ok(width), Some(key)) = (width.trim().parse::<f64>(), unescape(key)) {
                calibrations.set(&key, width);
            }
        }
        calibrations
    }
}

/// The density on `monitor`: from its calibration, else from the width the system reports,
/// else nominal at the system's scale `native_pixels_per_point`.
pub fn density(
    monitor: &Monitor,
    calibrations: &Calibrations,
    native_pixels_per_point: f32,
) -> Density {
    let width_px = f64::from(monitor.pixels[0]);
    let from_width = |width_mm: f64| width_px / width_mm;
    if let Some(width) = calibrations.width_mm(&monitor.key) {
        return Density {
            pixels_per_mm: from_width(width),
            source: Source::Calibrated,
        };
    }
    if let Some(width) = monitor.reported_width_mm {
        return Density {
            pixels_per_mm: from_width(width),
            source: Source::Reported,
        };
    }
    Density::nominal(native_pixels_per_point)
}

/// The width in millimeters of a monitor `pixels` in size that reports itself
/// `size_mm` (width and height, in either orientation): the side that goes with the
/// pixels' width, if the size fits them (its aspect ratio close to theirs, a plausible
/// density); `None` for a placeholder.
pub fn plausible_width(pixels: [u32; 2], size_mm: [f64; 2]) -> Option<f64> {
    let [w, h] = pixels.map(f64::from);
    let [a, b] = size_mm;
    if !(w > 0.0 && h > 0.0 && a > 0.0 && b > 0.0 && a.is_finite() && b.is_finite()) {
        return None;
    }
    // A rotated monitor may report its size as it stands or as it was built.
    let (width, height) = if (a >= b) == (w >= h) { (a, b) } else { (b, a) };
    let mismatch = (width / height) / (w / h);
    let fits = (1.0 / ASPECT_TOLERANCE..=ASPECT_TOLERANCE).contains(&mismatch);
    (fits && PLAUSIBLE_PX_PER_MM.contains(&(w / width))).then_some(width)
}

/// What a monitor's EDID says about it.
#[derive(Clone, Debug, PartialEq)]
pub struct Edid {
    /// Maker, product code and serial number, as hex: the same for one monitor wherever it
    /// is plugged in.
    pub id: String,
    /// The resolution of its preferred mode, if it gives one.
    pub preferred: Option<[u32; 2]>,
    /// Its size in millimeters (width, height), if it gives one: that of its preferred mode,
    /// else the image size in whole centimeters.
    pub size_mm: Option<[f64; 2]>,
}

/// Reads an EDID's base block; `None` for anything else.
pub fn parse_edid(bytes: &[u8]) -> Option<Edid> {
    const HEADER: [u8; 8] = [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00];
    if bytes.len() < 128 || bytes[..8] != HEADER {
        return None;
    }
    let id = bytes[8..16].iter().map(|b| format!("{b:02x}")).collect();
    // The first detailed timing descriptor is the preferred mode (a pixel clock of 0 marks
    // a display descriptor instead).
    let d = &bytes[54..72];
    let timing = d[0] != 0 || d[1] != 0;
    let preferred = timing.then(|| {
        [
            u32::from(d[2]) | u32::from(d[4] >> 4) << 8,
            u32::from(d[5]) | u32::from(d[7] >> 4) << 8,
        ]
    });
    let mode_mm = timing
        .then(|| {
            [
                f64::from(u16::from(d[12]) | u16::from(d[14] >> 4) << 8),
                f64::from(u16::from(d[13]) | u16::from(d[14] & 0x0f) << 8),
            ]
        })
        .filter(|[w, h]| *w > 0.0 && *h > 0.0);
    let image_mm = [f64::from(bytes[21]) * 10.0, f64::from(bytes[22]) * 10.0];
    let size_mm = mode_mm.or((image_mm[0] > 0.0 && image_mm[1] > 0.0).then_some(image_mm));
    Some(Edid {
        id,
        preferred,
        size_mm,
    })
}

/// The monitor among those `edids` describe (connected ones) that shows `pixels` (in either
/// orientation) at its preferred mode: one only, or all of them the same model, as a
/// monitor at a resolution of its own can't be told apart from others by size. `None`
/// otherwise; `Monitor::unknown` makes do then.
pub fn match_edid(pixels: [u32; 2], edids: &[Edid]) -> Option<Monitor> {
    let rotated = [pixels[1], pixels[0]];
    let mut candidates = edids
        .iter()
        .filter(|e| e.preferred == Some(pixels) || e.preferred == Some(rotated));
    let first = candidates.next()?;
    if candidates.any(|e| e.id != first.id) {
        return None;
    }
    Some(Monitor {
        pixels,
        key: format!("edid:{}", first.id),
        reported_width_mm: first.size_mm.and_then(|size| plausible_width(pixels, size)),
    })
}

/// The EDIDs of the connected monitors, from the kernel's DRM connectors; none where
/// there are none to read.
#[cfg(target_os = "linux")]
pub fn connected_edids() -> Vec<Edid> {
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            std::fs::read_to_string(path.join("status")).is_ok_and(|s| s.trim() == "connected")
        })
        .filter_map(|path| parse_edid(&std::fs::read(path.join("edid")).ok()?))
        .collect()
}

/// The EDIDs of the connected monitors: none outside Linux, where the system says what it
/// knows ([`crate::window_chrome::Chrome::monitor`] on macOS) or nothing.
#[cfg(not(target_os = "linux"))]
pub fn connected_edids() -> Vec<Edid> {
    Vec::new()
}
