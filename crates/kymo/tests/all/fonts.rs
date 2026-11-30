//! The interface's fonts: the system font's tabular digits.

use eframe::egui;
use egui_kittest::Harness;
use kymo::ui::fonts::{apply_fonts, with_tabular_digits};
use skrifa::prelude::{LocationRef, Size};
use skrifa::{FontRef, MetadataProvider};

/// SF Pro, the system font on macOS, with proportional digits of its own.
const SF_PRO: &str = "/System/Library/Fonts/SFNS.ttf";

/// The `(character, glyph)` pairs of a font's character map.
fn mappings(font: &[u8]) -> Vec<(u32, u32)> {
    let font = FontRef::new(font).unwrap();
    let mut mappings: Vec<_> = font
        .charmap()
        .mappings()
        .map(|(c, glyph)| (c, glyph.to_u32()))
        .collect();
    mappings.sort_unstable();
    mappings
}

/// The advance widths of the digits 0–9, in font units.
fn digit_widths(font: &[u8]) -> Vec<f32> {
    let font = FontRef::new(font).unwrap();
    let metrics = font.glyph_metrics(Size::unscaled(), LocationRef::default());
    let charmap = font.charmap();
    ('0'..='9')
        .map(|c| metrics.advance_width(charmap.map(c).unwrap()).unwrap())
        .collect()
}

#[test]
fn sf_pro_gets_tabular_digits_and_keeps_every_other_character() {
    let Ok(original) = std::fs::read(SF_PRO) else {
        return; // not macOS
    };
    let before = digit_widths(&original);
    assert!(before.iter().any(|&w| w != before[0]), "{before:?}");

    let font = with_tabular_digits(original.clone());
    let after = digit_widths(&font);
    assert!(after.iter().all(|&w| w == after[0]), "{after:?}");

    let (old, new) = (mappings(&original), mappings(&font));
    assert_eq!(old.len(), new.len());
    let digits = u32::from('0')..=u32::from('9');
    for (o, n) in old.iter().zip(&new) {
        assert_eq!(o.0, n.0);
        assert!(digits.contains(&o.0) || o.1 == n.1, "{o:?} became {n:?}");
    }
}

#[test]
fn system_font_lays_out_digits_equally_wide() {
    if std::fs::metadata(SF_PRO).is_err() {
        return; // not macOS
    }
    let harness = Harness::builder()
        .with_context_setup(|ctx| apply_fonts(ctx, true))
        .build_ui(|_| {});
    let font = egui::TextStyle::Body.resolve(&harness.ctx.global_style());
    let widths: Vec<f32> = ('0'..='9')
        .map(|d| {
            harness.ctx.fonts_mut(|f| {
                f.layout_no_wrap(d.to_string(), font.clone(), egui::Color32::WHITE)
                    .size()
                    .x
            })
        })
        .collect();
    assert!(widths.iter().all(|&w| w == widths[0]), "{widths:?}");
}

#[test]
fn fonts_without_proportional_digits_stay_unchanged() {
    let fonts = egui::FontDefinitions::default();
    // Ubuntu has a `tnum`, but its digits are tabular already; Hack has none.
    for name in ["Ubuntu-Light", "Hack"] {
        let font = (*fonts.font_data[name].font).as_ref().to_vec();
        assert!(with_tabular_digits(font.clone()) == font, "{name} changed");
    }
}
