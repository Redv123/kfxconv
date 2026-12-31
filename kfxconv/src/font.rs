//! OpenType faces: [`Face`] reads one face of a font file or collection, for
//! the characters it draws and the form it holds them in.

use skrifa::raw::tables::cmap::{CmapSubtable, PlatformId};
use skrifa::raw::{FileRef, TableProvider};
use skrifa::{FontRef, GlyphId};

use crate::text::draws_nothing;

/// How a face describes its glyphs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outlines {
    /// Quadratic outlines (`glyf`).
    TrueType,
    /// Cubic outlines (`CFF ` or `CFF2`).
    Cff,
    /// No outlines: bitmaps only.
    None,
}

/// One face of a font file or collection.
pub struct Face<'a> {
    face: FontRef<'a>,
}

impl<'a> Face<'a> {
    /// The face at `index` of a font file or collection. One without the tables
    /// every face needs (`head`, `hhea`, `maxp`) is none.
    pub fn parse(data: &'a [u8], index: u32) -> Option<Self> {
        let face = FontRef::from_index(data, index).ok()?;
        let whole = face.head().is_ok() && face.hhea().is_ok() && face.maxp().is_ok();
        whole.then_some(Self { face })
    }

    /// How many faces `data` holds: one for a font file, each member of a
    /// collection, none for anything else.
    pub fn count(data: &[u8]) -> u32 {
        match FileRef::new(data) {
            Ok(FileRef::Collection(collection)) => collection.len(),
            _ => u32::from(Face::parse(data, 0).is_some()),
        }
    }

    /// Whether the face draws `c`: maps it to a glyph other than `.notdef`
    /// one character at a time. A last-resort face, which gives whole blocks
    /// one placeholder glyph through a many-to-one range map, draws nothing.
    #[cfg_attr(not(feature = "validate"), allow(dead_code))]
    pub fn covers(&self, c: char) -> bool {
        glyph_of(&self.face, c).is_some()
    }

    /// Whether the face maps each character of `cluster` that has a glyph of
    /// its own; joiners, variation selectors and tag characters need none. A
    /// cluster with no such character is not covered.
    #[cfg_attr(not(feature = "validate"), allow(dead_code))]
    pub fn covers_cluster(&self, cluster: &str) -> bool {
        let mut visible = cluster.chars().filter(|&c| !draws_nothing(c)).peekable();
        visible.peek().is_some() && visible.all(|c| self.covers(c))
    }

    /// How the face describes its glyphs. A colour face can carry placeholder
    /// outlines beside its bitmaps; [`Face::has_color_bitmaps`] tells.
    pub fn outlines(&self) -> Outlines {
        if self.face.glyf().is_ok() && self.face.loca(None).is_ok() {
            Outlines::TrueType
        } else if self.face.cff().is_ok() || self.face.cff2().is_ok() {
            Outlines::Cff
        } else {
            Outlines::None
        }
    }

    /// Whether the face draws in colour bitmaps (`sbix` or `CBDT`).
    pub fn has_color_bitmaps(&self) -> bool {
        self.face.sbix().is_ok() || (self.face.cbdt().is_ok() && self.face.cblc().is_ok())
    }
}

/// The glyph a Unicode `cmap` subtable maps `c` to, `.notdef` excepted. A
/// many-to-one range map (format 13) assigns placeholders, not glyphs of the
/// characters, and is passed over.
#[cfg_attr(not(feature = "validate"), allow(dead_code))]
fn glyph_of(face: &FontRef, c: char) -> Option<GlyphId> {
    let cmap = face.cmap().ok()?;
    cmap.encoding_records()
        .iter()
        .filter_map(|record| {
            let subtable = record.subtable(cmap.offset_data()).ok()?;
            let unicode = match (record.platform_id(), record.encoding_id()) {
                (PlatformId::Unicode, _) | (PlatformId::Windows, 1) => true,
                (PlatformId::Windows, 10) => matches!(subtable, CmapSubtable::Format12(_)),
                _ => false,
            };
            (unicode && !matches!(subtable, CmapSubtable::Format13(_))).then_some(subtable)
        })
        .find_map(|subtable| {
            subtable
                .map_codepoint(c)
                .filter(|glyph| *glyph != GlyphId::NOTDEF)
        })
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeMap;

    use skrifa::MetadataProvider;

    use super::*;

    const UPEM: u16 = 1000;

    /// A format 12 `cmap` subtable mapping every entry of `map`.
    fn cmap_format12(map: &BTreeMap<u32, u16>) -> Vec<u8> {
        let mut groups: Vec<(u32, u32, u32)> = Vec::new();
        for (&c, &glyph) in map {
            match groups.last_mut() {
                Some((start, end, first))
                    if *end + 1 == c && *first + (c - *start) == u32::from(glyph) =>
                {
                    *end = c;
                }
                _ => groups.push((c, c, u32::from(glyph))),
            }
        }
        let mut out = Vec::with_capacity(16 + 12 * groups.len());
        push_u16(&mut out, 12);
        push_u16(&mut out, 0);
        push_u32(&mut out, (16 + 12 * groups.len()) as u32);
        push_u32(&mut out, 0);
        push_u32(&mut out, groups.len() as u32);
        for (start, end, glyph) in groups {
            push_u32(&mut out, start);
            push_u32(&mut out, end);
            push_u32(&mut out, glyph);
        }
        out
    }

    /// An `sfnt` font file holding `tables`: sorted directory, each table padded
    /// to four bytes, checksums and `head.checkSumAdjustment` set.
    fn write_sfnt(version: u32, mut tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
        tables.sort_by_key(|(tag, _)| *tag);
        let count = tables.len().max(1) as u16;
        let selector = 15 - count.leading_zeros() as u16;
        let search_range = (1u16 << selector) * 16;
        let mut out = Vec::new();
        push_u32(&mut out, version);
        push_u16(&mut out, tables.len() as u16);
        push_u16(&mut out, search_range);
        push_u16(&mut out, selector);
        push_u16(
            &mut out,
            (tables.len() as u16 * 16).saturating_sub(search_range),
        );
        let mut offset = 12 + 16 * tables.len();
        let mut head_at = None;
        for (tag, data) in &mut tables {
            if tag == b"head" && data.len() >= 12 {
                data[8..12].fill(0);
                head_at = Some(offset);
            }
            out.extend_from_slice(tag);
            push_u32(&mut out, checksum(data));
            push_u32(&mut out, offset as u32);
            push_u32(&mut out, data.len() as u32);
            offset += data.len().next_multiple_of(4);
        }
        for (_, data) in &tables {
            out.extend_from_slice(data);
            pad4(&mut out);
        }
        if let Some(at) = head_at {
            let adjustment = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
            out[at + 8..at + 12].copy_from_slice(&adjustment.to_be_bytes());
        }
        out
    }

    /// The OpenType checksum of `data`: the sum of its big-endian 32-bit words,
    /// zero-padded.
    fn checksum(data: &[u8]) -> u32 {
        data.chunks(4).fold(0u32, |sum, word| {
            let mut bytes = [0u8; 4];
            bytes[..word.len()].copy_from_slice(word);
            sum.wrapping_add(u32::from_be_bytes(bytes))
        })
    }

    fn pad4(out: &mut Vec<u8>) {
        out.resize(out.len().next_multiple_of(4), 0);
    }

    fn push_u16(out: &mut Vec<u8>, v: u16) {
        out.extend_from_slice(&v.to_be_bytes());
    }

    fn push_u32(out: &mut Vec<u8>, v: u32) {
        out.extend_from_slice(&v.to_be_bytes());
    }

    /// A `cmap` with one format 12 subtable, for the Unicode platform.
    fn cmap_table(map: &BTreeMap<u32, u16>) -> Vec<u8> {
        let mut out = Vec::new();
        for v in [0u16, 1, 0, 4] {
            push_u16(&mut out, v);
        }
        push_u32(&mut out, 12);
        out.extend(cmap_format12(map));
        out
    }

    fn push_i16(out: &mut Vec<u8>, v: i16) {
        out.extend_from_slice(&v.to_be_bytes());
    }

    fn head(long_loca: bool) -> Vec<u8> {
        let mut out = Vec::new();
        push_u16(&mut out, 1);
        push_u16(&mut out, 0);
        push_u32(&mut out, 0x0001_0000);
        push_u32(&mut out, 0);
        push_u32(&mut out, 0x5F0F_3CF5);
        push_u16(&mut out, 0x000B);
        push_u16(&mut out, UPEM);
        out.extend_from_slice(&[0; 16]);
        for v in [0i16, -200, 1000, 800] {
            push_i16(&mut out, v);
        }
        push_u16(&mut out, 0);
        push_u16(&mut out, 8);
        push_i16(&mut out, 2);
        push_i16(&mut out, i16::from(long_loca));
        push_i16(&mut out, 0);
        out
    }

    fn hhea(glyphs: u16) -> Vec<u8> {
        let mut out = Vec::new();
        push_u32(&mut out, 0x0001_0000);
        for v in [800i16, -200, 0] {
            push_i16(&mut out, v);
        }
        push_u16(&mut out, 1000);
        for v in [0i16, 0, 1000, 1, 0, 0, 0, 0, 0, 0, 0] {
            push_i16(&mut out, v);
        }
        push_u16(&mut out, glyphs);
        out
    }

    fn hmtx(glyphs: u16) -> Vec<u8> {
        let mut out = Vec::new();
        for _ in 0..glyphs {
            push_u16(&mut out, 1000);
            push_i16(&mut out, 0);
        }
        out
    }

    fn maxp_v1(glyphs: u16) -> Vec<u8> {
        let mut out = Vec::new();
        push_u32(&mut out, 0x0001_0000);
        push_u16(&mut out, glyphs);
        for v in [4u16, 1, 4, 1, 2, 0, 0, 0, 0, 0, 0, 1, 1] {
            push_u16(&mut out, v);
        }
        out
    }

    /// A one-contour rectangle outline.
    fn rectangle(x0: i16, y0: i16, x1: i16, y1: i16) -> Vec<u8> {
        let mut out = Vec::new();
        for v in [1, x0, y0, x1, y1] {
            push_i16(&mut out, v);
        }
        push_u16(&mut out, 3);
        push_u16(&mut out, 0);
        out.extend_from_slice(&[1, 1, 1, 1]);
        for v in [x0, x1 - x0, 0, x0 - x1] {
            push_i16(&mut out, v);
        }
        for v in [y0, 0, y1 - y0, 0] {
            push_i16(&mut out, v);
        }
        out
    }

    fn glyf_loca(glyphs: &[Vec<u8>]) -> (Vec<u8>, Vec<u8>) {
        let mut glyf = Vec::new();
        let mut loca = Vec::new();
        for g in glyphs {
            push_u32(&mut loca, glyf.len() as u32);
            glyf.extend_from_slice(g);
            pad4(&mut glyf);
        }
        push_u32(&mut loca, glyf.len() as u32);
        (glyf, loca)
    }

    /// A TrueType face drawing a square for each of `chars`.
    pub(crate) fn face_covering(chars: &[char]) -> Vec<u8> {
        let cmap: BTreeMap<u32, u16> = chars
            .iter()
            .enumerate()
            .map(|(i, c)| (u32::from(*c), i as u16 + 1))
            .collect();
        squares(chars.len() as u16 + 1, cmap_table(&cmap))
    }

    /// A TrueType face of `count` glyphs, squares but `.notdef`, under `cmap`.
    fn squares(count: u16, cmap: Vec<u8>) -> Vec<u8> {
        let mut glyphs = vec![Vec::new()];
        glyphs.extend((1..count).map(|_| rectangle(0, 0, 500, 500)));
        let (glyf, loca) = glyf_loca(&glyphs);
        write_sfnt(
            0x0001_0000,
            vec![
                (*b"head", head(true)),
                (*b"hhea", hhea(count)),
                (*b"hmtx", hmtx(count)),
                (*b"maxp", maxp_v1(count)),
                (*b"cmap", cmap),
                (*b"glyf", glyf),
                (*b"loca", loca),
            ],
        )
    }

    /// A face drawing `A` from a colour bitmap at `ppem`, with no outlines.
    pub(crate) fn color_face(ppem: u16) -> Vec<u8> {
        let mut sbix = Vec::new();
        push_u16(&mut sbix, 1);
        push_u16(&mut sbix, 1);
        push_u32(&mut sbix, 1);
        push_u32(&mut sbix, 12);
        push_u16(&mut sbix, ppem);
        push_u16(&mut sbix, 72);
        for offset in [16u32, 16, 24] {
            push_u32(&mut sbix, offset);
        }
        sbix.extend_from_slice(&[0, 0, 0, 0]);
        sbix.extend_from_slice(b"png ");
        write_sfnt(
            0x0001_0000,
            vec![
                (*b"head", head(true)),
                (*b"hhea", hhea(2)),
                (*b"hmtx", hmtx(2)),
                (*b"maxp", maxp_v1(2)),
                (*b"cmap", cmap_table(&BTreeMap::from([(u32::from('A'), 1)]))),
                (*b"sbix", sbix),
            ],
        )
    }

    #[test]
    fn a_last_resort_face_covers_nothing() {
        let mut map = Vec::new();
        for v in [13u16, 0] {
            push_u16(&mut map, v);
        }
        for v in [28u32, 0, 1, 0, 0x10FFFF, 1] {
            push_u32(&mut map, v);
        }
        let mut cmap = Vec::new();
        for v in [0u16, 1, 0, 4] {
            push_u16(&mut cmap, v);
        }
        push_u32(&mut cmap, 12);
        cmap.extend(map);
        let data = squares(2, cmap);
        let raw = FontRef::new(&data).unwrap();
        assert_eq!(raw.charmap().map('a'), Some(GlyphId::new(1)));
        let face = Face::parse(&data, 0).unwrap();
        assert!(!face.covers('a') && !face.covers('😀'));
        assert!(!face.covers_cluster("a"));
    }

    #[test]
    fn a_face_reports_its_coverage_and_outlines() {
        let data = face_covering(&['a', 'b', 'd']);
        assert_eq!(Face::count(&data), 1);
        assert_eq!(Face::count(b"not a font"), 0);
        let face = Face::parse(&data, 0).unwrap();
        assert!(face.covers('a') && face.covers('d'));
        assert!(!face.covers('z'));
        assert!(face.covers_cluster("a\u{200D}b"));
        assert!(!face.covers_cluster("az"));
        assert!(!face.covers_cluster("\u{200D}"));
        assert_eq!(face.outlines(), Outlines::TrueType);
        assert!(!face.has_color_bitmaps());

        // A subtable that maps `a` to `.notdef` leaves it to the next one.
        let mut cmap = Vec::new();
        for v in [0u16, 2, 0, 3, 0, 20, 0, 4, 0, 32] {
            push_u16(&mut cmap, v);
        }
        for v in [6u16, 12, 0, u16::from(b'a'), 1, 0] {
            push_u16(&mut cmap, v);
        }
        cmap.extend(cmap_format12(&BTreeMap::from([(u32::from('a'), 1)])));
        let data = squares(2, cmap);
        assert!(Face::parse(&data, 0).unwrap().covers('a'));

        let color = color_face(20);
        let face = Face::parse(&color, 0).unwrap();
        assert_eq!(face.outlines(), Outlines::None);
        assert!(face.has_color_bitmaps());
    }
}
