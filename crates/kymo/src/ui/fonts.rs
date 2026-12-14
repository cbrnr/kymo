//! The interface's fonts: the system's where Kymo can use it (macOS's and Windows's; Linux
//! has no one font file for it), egui's own elsewhere, with macOS's font for its shortcut
//! symbols as the last fallback.
//!
//! The system's font gets its tabular digits (see [`with_tabular_digits`]): SF Pro's own
//! are proportional, so numbers that change, as times and values do, would shift sideways.

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{self, FontData, FontDefinitions, FontFamily, FontTweak};
use eframe::epaint::text::VariationCoords;
use skrifa::raw::TableProvider;
use skrifa::raw::tables::gsub::{SingleSubst, SubstitutionSubtables};
use skrifa::{FontRef, GlyphId, MetadataProvider, Tag};

/// Sets the interface's fonts: egui's own, or with `system` the system's interface font
/// (SF Pro on macOS, Segoe UI on Windows) in front of them, egui's staying for glyphs it
/// lacks, and left out where there is none or it can't be read. egui puts them in use as
/// the next frame begins.
pub fn apply_fonts(ctx: &egui::Context, system: bool) {
    let mut fonts = FontDefinitions::default();
    if let Some(bytes) = system.then(system_font).flatten().map(with_tabular_digits) {
        let name = "System".to_owned();
        fonts.font_data.insert(
            name.clone(),
            Arc::new(FontData::from_owned(bytes).tweak(text_cut())),
        );
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, name);
    }
    add_symbol_font(&mut fonts);
    ctx.set_fonts(fonts);
}

/// SF Pro as macOS shows it at the interface's sizes. A variable font whose default
/// instance is the display cut (optical size 28), with tighter spacing and thinner strokes,
/// which looks cramped and light at 13 points: macOS uses optical size 17, the axis's
/// smallest, for every size up to 17 points, and all of Kymo's text is that small. Its
/// grade is raised to 500, as Core Text's font smoothing makes strokes heavier than egui
/// draws them: with it, text has as much ink as Core Text gives it, and the edges stay as
/// soft (grade, unlike weight, keeps the widths; a steeper coverage curve gives the ink too
/// but hardens the edges, so strokes look jagged). Segoe UI is no variable font; the tweak
/// changes nothing there.
fn text_cut() -> FontTweak {
    FontTweak {
        coords: VariationCoords::new([(b"opsz", 17.0), (b"GRAD", 500.0)]),
        ..Default::default()
    }
}

/// The system's interface font file, if Kymo uses one and it can be read. Kymo has no
/// monospaced text, so the system's monospaced font isn't needed.
fn system_font() -> Option<Vec<u8>> {
    let path = if cfg!(target_os = "macos") {
        PathBuf::from("/System/Library/Fonts/SFNS.ttf")
    } else if cfg!(windows) {
        let windows = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
        PathBuf::from(windows).join("Fonts").join("segoeui.ttf")
    } else {
        return None;
    };
    std::fs::read(path).ok()
}

/// The font with the digits of its `tnum` feature (tabular figures, all as wide) in place
/// of its own, or unchanged if it has none or can't be read. egui shapes text without
/// OpenType features, so this changes the character map instead: a new one, added at the
/// font's end, maps 0–9 to the glyphs `tnum` substitutes, and every other character as
/// before. The font's other character maps go (variation sequences, which Kymo's text
/// doesn't use; the BMP-only map the new one covers).
pub fn with_tabular_digits(mut font: Vec<u8>) -> Vec<u8> {
    if let Some(cmap) = tabular_cmap(&font) {
        replace_table(&mut font, b"cmap", &cmap);
    }
    font
}

/// The character map of [`with_tabular_digits`], if the font has tabular digits.
fn tabular_cmap(data: &[u8]) -> Option<Vec<u8>> {
    let font = FontRef::new(data).ok()?;
    let charmap = font.charmap();
    let digits: Vec<GlyphId> = ('0'..='9').map(|c| charmap.map(c)).collect::<Option<_>>()?;
    let tabular = tnum_substitutes(&font, &digits)?;
    let mut mappings: Vec<(u32, u32)> = charmap
        .mappings()
        .map(|(c, glyph)| (c, glyph.to_u32()))
        .collect();
    for (c, glyph) in &mut mappings {
        if let Some(digit) = c.checked_sub(u32::from('0')).filter(|&d| d < 10) {
            *glyph = tabular[digit as usize].to_u32();
        }
    }
    mappings.sort_unstable();
    mappings.dedup_by_key(|&mut (c, _)| c);
    Some(format12_cmap(&mappings))
}

/// The glyphs the font's `tnum` feature substitutes for `glyphs`, if it changes any: its
/// single substitutions, in lookup order as shaping applies them.
fn tnum_substitutes(font: &FontRef, glyphs: &[GlyphId]) -> Option<Vec<GlyphId>> {
    let gsub = font.gsub().ok()?;
    let features = gsub.feature_list().ok()?;
    let lookups = gsub.lookup_list().ok()?.lookups();
    // Each script may have a `tnum` of its own, usually with the same lookups.
    let mut indices: Vec<u16> = features
        .feature_records()
        .iter()
        .filter(|record| record.feature_tag() == Tag::new(b"tnum"))
        .filter_map(|record| record.feature(features.offset_data()).ok())
        .flat_map(|feature| feature.lookup_list_indices().iter().map(|i| i.get()))
        .collect();
    indices.sort_unstable();
    indices.dedup();
    let mut result = glyphs.to_vec();
    for index in indices {
        let Ok(lookup) = lookups.get(usize::from(index)) else {
            continue;
        };
        let Ok(SubstitutionSubtables::Single(subtables)) = lookup.subtables() else {
            continue;
        };
        let subtables: Vec<SingleSubst> = subtables.iter().filter_map(Result::ok).collect();
        for glyph in &mut result {
            // A lookup applies its first subtable that covers the glyph.
            if let Some(substitute) = subtables.iter().find_map(|s| single_substitute(s, *glyph)) {
                *glyph = substitute;
            }
        }
    }
    (result != glyphs).then_some(result)
}

/// What a single substitution makes of `glyph`, if it covers it.
fn single_substitute(subtable: &SingleSubst, glyph: GlyphId) -> Option<GlyphId> {
    match subtable {
        SingleSubst::Format1(table) => {
            table.coverage().ok()?.get(glyph)?;
            let id = u16::try_from(glyph.to_u32()).ok()?;
            Some(GlyphId::from(
                id.wrapping_add_signed(table.delta_glyph_id()),
            ))
        }
        SingleSubst::Format2(table) => {
            let index = table.coverage().ok()?.get(glyph)?;
            let substitute = table
                .substitute_glyph_ids()
                .get(usize::try_from(index).ok()?)?;
            Some(substitute.get().into())
        }
        // Formats 1 and 2 with 24-bit glyph ids; the delta wraps modulo 2^24.
        SingleSubst::Format3(table) => {
            table.coverage().ok()?.get(glyph)?;
            let id = glyph
                .to_u32()
                .wrapping_add_signed(table.delta_glyph_id().to_i32());
            Some(GlyphId::new(id & 0xFF_FFFF))
        }
        SingleSubst::Format4(table) => {
            let index = table.coverage().ok()?.get(glyph)?;
            let substitute = table
                .substitute_glyph_ids()
                .get(usize::try_from(index).ok()?)?;
            Some(substitute.get().into())
        }
    }
}

/// A character map with one format 12 subtable for all of Unicode, from `(character,
/// glyph)` pairs sorted by character, under both encodings fonts use for it.
fn format12_cmap(mappings: &[(u32, u32)]) -> Vec<u8> {
    // Runs of characters with consecutive glyphs: first character, last, first glyph.
    let mut groups: Vec<[u32; 3]> = Vec::new();
    for &(c, glyph) in mappings {
        match groups.last_mut() {
            Some([first, last, first_glyph])
                if c == *last + 1 && glyph == *first_glyph + (c - *first) =>
            {
                *last = c;
            }
            _ => groups.push([c, c, glyph]),
        }
    }
    let records: [(u16, u16); 2] = [(0, 4), (3, 10)];
    let subtable_offset = 4 + 8 * records.len() as u32;
    let mut out = Vec::with_capacity(subtable_offset as usize + 16 + 12 * groups.len());
    out.extend(0u16.to_be_bytes()); // version
    out.extend((records.len() as u16).to_be_bytes());
    for (platform, encoding) in records {
        out.extend(platform.to_be_bytes());
        out.extend(encoding.to_be_bytes());
        out.extend(subtable_offset.to_be_bytes());
    }
    out.extend(12u16.to_be_bytes()); // format
    out.extend(0u16.to_be_bytes()); // reserved
    out.extend((16 + 12 * groups.len() as u32).to_be_bytes()); // length
    out.extend(0u32.to_be_bytes()); // language
    out.extend((groups.len() as u32).to_be_bytes());
    for group in groups {
        for value in group {
            out.extend(value.to_be_bytes());
        }
    }
    out
}

/// Puts `table` in place of the font's table `tag`: it goes at the font's end, and the
/// table directory points there; the old one stays, unused. Leaves the font as it is if
/// it has no such table.
fn replace_table(font: &mut Vec<u8>, tag: &[u8; 4], table: &[u8]) {
    let Some(num_tables) = font.get(4..6).map(|n| u16::from_be_bytes([n[0], n[1]])) else {
        return;
    };
    let Some(record) = (0..usize::from(num_tables))
        .map(|i| 12 + 16 * i)
        .find(|&r| font.get(r..r + 16).is_some_and(|r| &r[..4] == tag))
    else {
        return;
    };
    // Tables start at multiples of four bytes.
    font.resize(font.len().next_multiple_of(4), 0);
    let (Ok(offset), Ok(length)) = (u32::try_from(font.len()), u32::try_from(table.len())) else {
        return;
    };
    font.extend_from_slice(table);
    font.resize(font.len().next_multiple_of(4), 0);
    let checksum = font[offset as usize..]
        .as_chunks::<4>()
        .0
        .iter()
        .fold(0u32, |sum, &word| {
            sum.wrapping_add(u32::from_be_bytes(word))
        });
    font[record + 4..record + 8].copy_from_slice(&checksum.to_be_bytes());
    font[record + 8..record + 12].copy_from_slice(&offset.to_be_bytes());
    font[record + 12..record + 16].copy_from_slice(&length.to_be_bytes());
}

/// Adds macOS's font for its shortcut symbols (⌘ ⌥ ⇧ and arrows) as the last font of each
/// family. egui's own fonts lack them, and the system font fallback eframe installs only
/// searches generic families, which lack them too; Lucida Grande is what macOS itself falls
/// back to. Elsewhere shortcuts are written as words ("Ctrl+O"), so nothing is needed.
fn add_symbol_font(fonts: &mut FontDefinitions) {
    #[cfg(target_os = "macos")]
    if let Ok(bytes) = std::fs::read("/System/Library/Fonts/LucidaGrande.ttc") {
        let name = "Lucida Grande".to_owned();
        fonts.font_data.insert(
            name.clone(),
            Arc::new(FontData::from_owned(bytes).tweak(text_cut())),
        );
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts.families.entry(family).or_default().push(name.clone());
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = fonts;
}
