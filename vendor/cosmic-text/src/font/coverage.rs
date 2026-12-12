// SPDX-License-Identifier: MIT OR Apache-2.0

use skrifa::raw::tables::cmap::{CmapSubtable, PlatformId};
use skrifa::raw::types::GlyphId;
use skrifa::raw::TableProvider as _;
use skrifa::FontRef;
use unicode_script::{Script, UnicodeScript as _};

/// Whether HarfRust can only draw `c` with a glyph the font maps to `c` itself:
/// it neither decomposes, mirrors, composes nor hides it, nor substitutes
/// another character for it.
pub(crate) fn drawn_only_by_its_own_glyph(c: char) -> bool {
    let code = u32::from(c);
    match c.script() {
        Script::Unknown => !matches!(code, 0x2060..=0x206F | 0xFFF0..=0xFFF8 | 0xE0000..=0xE0FFF),
        Script::Common => c.is_control() && c != '\t',
        Script::Han => !matches!(code, 0xF900..=0xFAFF | 0x2F800..=0x2FA1F),
        _ => false,
    }
}

/// A font can map a variation sequence to a glyph without mapping its base.
pub(crate) fn is_variation_selector(c: char) -> bool {
    matches!(u32::from(c), 0xFE00..=0xFE0F | 0xE0100..=0xE01EF)
}

const WINDOWS_SYMBOL: (PlatformId, u16) = (PlatformId::Windows, 0);

/// The `cmap` subtables HarfRust 0.3 looks for, best first.
const PREFERRED_SUBTABLES: [(PlatformId, u16); 10] = [
    WINDOWS_SYMBOL,
    (PlatformId::Windows, 10),
    (PlatformId::Unicode, 6),
    (PlatformId::Unicode, 4),
    (PlatformId::Windows, 1),
    (PlatformId::Unicode, 3),
    (PlatformId::Unicode, 2),
    (PlatformId::Unicode, 1),
    (PlatformId::Unicode, 0),
    (PlatformId::Macintosh, 0),
];

/// Whether HarfRust may find a glyph for `code` in the face, looking in the
/// subtable it would pick. It counts any `code` above 0x7F as mapped in a
/// Macintosh subtable, which HarfRust reaches through a MacRoman conversion.
pub(crate) fn face_may_map(data: &[u8], index: u32, code: u32) -> bool {
    let Ok(cmap) = FontRef::from_index(data, index).and_then(|font| font.cmap()) else {
        return false;
    };
    let Some((kind, subtable)) = PREFERRED_SUBTABLES.into_iter().find_map(|kind| {
        cmap.encoding_records()
            .iter()
            .filter(|record| (record.platform_id(), record.encoding_id()) == kind)
            .filter_map(|record| record.subtable(cmap.offset_data()).ok())
            .find(is_supported)
            .map(|subtable| (kind, subtable))
    }) else {
        return false;
    };
    match kind {
        (PlatformId::Macintosh, _) if code > 0x7F => true,
        WINDOWS_SYMBOL if code <= 0xFF => {
            subtable_maps(&subtable, code) || subtable_maps(&subtable, 0xF000 + code)
        }
        _ => subtable_maps(&subtable, code),
    }
}

fn is_supported(subtable: &CmapSubtable<'_>) -> bool {
    matches!(
        subtable,
        CmapSubtable::Format0(_)
            | CmapSubtable::Format4(_)
            | CmapSubtable::Format6(_)
            | CmapSubtable::Format10(_)
            | CmapSubtable::Format12(_)
            | CmapSubtable::Format13(_)
    )
}

fn subtable_maps(subtable: &CmapSubtable<'_>, code: u32) -> bool {
    let glyph = match subtable {
        CmapSubtable::Format0(table) => table.map_codepoint(code),
        CmapSubtable::Format4(table) => table.map_codepoint(code),
        CmapSubtable::Format6(table) => table.map_codepoint(code),
        CmapSubtable::Format10(table) => code
            .checked_sub(table.start_char_code())
            .filter(|&offset| offset < table.num_chars())
            .and_then(|offset| table.glyph_id_array().get(offset as usize))
            .map(|glyph| GlyphId::from(glyph.get())),
        CmapSubtable::Format12(table) => table.map_codepoint(code),
        CmapSubtable::Format13(table) => table.map_codepoint(code),
        _ => None,
    };
    glyph.is_some_and(|glyph| glyph != GlyphId::NOTDEF)
}
