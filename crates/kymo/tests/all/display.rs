//! Physical size on screen: a monitor's density from its calibration, the size it
//! reports, or the nominal 96 pixels per inch; reported sizes checked against the pixels.

use kymo::display::{
    Calibrations, Density, Edid, MM_PER_INCH, Monitor, NOMINAL_PPI, Source, density, match_edid,
    parse_edid, plausible_width,
};

/// A MacBook Pro 14"-like panel: 3024 × 1964 pixels, 302 mm wide.
fn laptop() -> Monitor {
    Monitor {
        pixels: [3024, 1964],
        key: "mac:610:a050:0".into(),
        reported_width_mm: Some(302.0),
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9 * b.abs().max(1.0)
}

#[test]
fn calibration_beats_report_beats_nominal() {
    let monitor = laptop();
    let mut calibrations = Calibrations::new();

    let reported = density(&monitor, &calibrations, 2.0);
    assert_eq!(reported.source, Source::Reported);
    assert!(close(reported.pixels_per_mm, 3024.0 / 302.0));
    assert!(reported.approximate());

    calibrations.set(&monitor.key, 300.0);
    let calibrated = density(&monitor, &calibrations, 2.0);
    assert_eq!(calibrated.source, Source::Calibrated);
    assert!(close(calibrated.pixels_per_mm, 3024.0 / 300.0));
    assert!(!calibrated.approximate());

    // Another monitor's calibration doesn't count.
    let other = Monitor::unknown([1920, 1080]);
    let nominal = density(&other, &calibrations, 1.5);
    assert_eq!(nominal.source, Source::Nominal);
    assert!(close(
        nominal.pixels_per_mm,
        NOMINAL_PPI / MM_PER_INCH * 1.5
    ));
    assert!(close(
        density(&other, &calibrations, 0.0).pixels_per_mm,
        NOMINAL_PPI / MM_PER_INCH
    ));
}

#[test]
fn calibration_holds_at_every_resolution() {
    // The same panel at a scaled resolution ("More Space") keeps its width, so its
    // density follows the pixels.
    let mut calibrations = Calibrations::new();
    calibrations.set("mac:610:a050:0", 302.0);
    let scaled = Monitor {
        pixels: [3456, 2234],
        ..laptop()
    };
    let d = density(&scaled, &calibrations, 2.0);
    assert!(close(d.pixels_per_mm, 3456.0 / 302.0));
}

#[test]
fn points_per_mm_take_the_scale_and_zoom() {
    let d = Density {
        pixels_per_mm: 10.0,
        source: Source::Calibrated,
    };
    assert!(close(d.points_per_mm(2.0), 5.0));
    assert!(close(d.points_per_mm(2.5), 4.0));
}

#[test]
fn removing_a_calibration() {
    let mut calibrations = Calibrations::new();
    calibrations.set("a", 500.0);
    calibrations.set("a", f64::NAN);
    assert_eq!(calibrations.width_mm("a"), None);
    calibrations.set("a", 500.0);
    calibrations.set("a", 0.0);
    assert_eq!(calibrations, Calibrations::new());
}

#[test]
fn plausible_widths() {
    // A 27" 4K monitor, landscape and rotated to portrait, reporting either orientation.
    assert_eq!(plausible_width([3840, 2160], [597.0, 336.0]), Some(597.0));
    assert_eq!(plausible_width([2160, 3840], [597.0, 336.0]), Some(336.0));
    assert_eq!(plausible_width([2160, 3840], [336.0, 597.0]), Some(336.0));
    // Placeholders: nothing (a projector), an aspect ratio given in centimeters, a size
    // that doesn't fit the pixels' shape.
    assert_eq!(plausible_width([1920, 1080], [0.0, 0.0]), None);
    assert_eq!(plausible_width([1920, 1080], [16.0, 9.0]), None);
    assert_eq!(plausible_width([1920, 1080], [160.0, 90.0]), Some(160.0));
    assert_eq!(plausible_width([1920, 1200], [600.0, 250.0]), None);
    assert_eq!(plausible_width([1920, 1080], [f64::INFINITY, 300.0]), None);
    assert_eq!(plausible_width([0, 1080], [600.0, 340.0]), None);
    // A TV, 2 m wide at 1920 pixels: still plausible (about 24 pixels per inch is not).
    assert_eq!(plausible_width([1920, 1080], [1000.0, 563.0]), Some(1000.0));
    assert_eq!(plausible_width([1920, 1080], [2000.0, 1125.0]), None);
}

/// An EDID base block: maker, product and serial from `id`, the preferred mode `pixels`
/// (none if `None`) sized `mode_mm`, the image size `image_cm`.
fn edid(id: [u8; 8], pixels: Option<[u16; 2]>, mode_mm: [u16; 2], image_cm: [u8; 2]) -> Vec<u8> {
    let mut b = vec![0u8; 128];
    b[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
    b[8..16].copy_from_slice(&id);
    b[21] = image_cm[0];
    b[22] = image_cm[1];
    if let Some([w, h]) = pixels {
        let d = &mut b[54..72];
        d[0] = 0x01; // pixel clock
        d[2] = (w & 0xff) as u8;
        d[4] = ((w >> 8) as u8) << 4;
        d[5] = (h & 0xff) as u8;
        d[7] = ((h >> 8) as u8) << 4;
        d[12] = (mode_mm[0] & 0xff) as u8;
        d[13] = (mode_mm[1] & 0xff) as u8;
        d[14] = ((mode_mm[0] >> 8) as u8) << 4 | (mode_mm[1] >> 8) as u8 & 0x0f;
    }
    b
}

const DELL: [u8; 8] = [0x10, 0xac, 0x41, 0xa1, 0x4c, 0x30, 0x30, 0x31];

#[test]
fn edid_sizes_and_modes() {
    let e = parse_edid(&edid(DELL, Some([3840, 2160]), [597, 336], [60, 34])).unwrap();
    assert_eq!(e.id, "10ac41a14c303031");
    assert_eq!(e.preferred, Some([3840, 2160]));
    assert_eq!(e.size_mm, Some([597.0, 336.0]));
    // Without a size in the mode, the image size in centimeters.
    let e = parse_edid(&edid(DELL, Some([1920, 1080]), [0, 0], [53, 30])).unwrap();
    assert_eq!(e.size_mm, Some([530.0, 300.0]));
    // Without either, or without a mode.
    let e = parse_edid(&edid(DELL, Some([1920, 1080]), [0, 0], [0, 0])).unwrap();
    assert_eq!(e.size_mm, None);
    let e = parse_edid(&edid(DELL, None, [0, 0], [53, 30])).unwrap();
    assert_eq!((e.preferred, e.size_mm), (None, Some([530.0, 300.0])));
    // Not an EDID.
    assert_eq!(parse_edid(&[0u8; 128]), None);
    assert_eq!(parse_edid(&edid(DELL, None, [0, 0], [0, 0])[..100]), None);
}

fn parsed(id: [u8; 8], pixels: [u16; 2], mm: [u16; 2]) -> Edid {
    parse_edid(&edid(id, Some(pixels), mm, [0, 0])).unwrap()
}

#[test]
fn edid_matches_the_monitor_by_its_pixels() {
    let dell = parsed(DELL, [3840, 2160], [597, 336]);
    let laptop = parsed([0x4d, 0x10, 1, 2, 0, 0, 0, 0], [2560, 1600], [302, 189]);
    let edids = [dell.clone(), laptop];

    let m = match_edid([3840, 2160], &edids).unwrap();
    assert_eq!(m.key, "edid:10ac41a14c303031");
    assert_eq!(m.reported_width_mm, Some(597.0));
    // Rotated.
    let m = match_edid([2160, 3840], &edids).unwrap();
    assert_eq!(m.reported_width_mm, Some(336.0));
    // Not at its preferred mode: unknown.
    assert_eq!(match_edid([1920, 1080], &edids), None);
    // Two monitors of the same model at that resolution: either one's size will do.
    assert!(match_edid([3840, 2160], &[dell.clone(), dell.clone()]).is_some());
    // Two different ones: no telling which.
    let other = parsed([0x22, 0xf0, 9, 9, 0, 0, 0, 0], [3840, 2160], [697, 392]);
    assert_eq!(match_edid([3840, 2160], &[dell, other]), None);
}

#[test]
fn edid_match_without_a_plausible_size() {
    let edids = [parsed(DELL, [1920, 1080], [16, 9])];
    let m = match_edid([1920, 1080], &edids).unwrap();
    assert_eq!(m.reported_width_mm, None);
    assert_eq!(m.key, "edid:10ac41a14c303031");
}
