//! End-to-end tests: structure of the written file, stream integrity, and
//! subset fonts that parse back with skrifa and keep every outline intact.
//! Tests that need the Windows system fonts skip themselves when absent.

use std::io::Read as _;

use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlineGlyphCollection};
use skrifa::raw::TableProvider;
use skrifa::{FontRef, GlyphId, MetadataProvider, Tag};

use crate::font::subset;
use crate::*;

fn system_font(file: &str) -> Option<Font> {
    let bytes = std::fs::read(format!("C:/Windows/Fonts/{file}")).ok()?;
    Some(Font::new(bytes).expect("system font loads"))
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    hay.get(from..)?.windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}

/// Parses the classic xref table and checks every offset lands on `N 0 obj`.
fn check_xref(pdf: &[u8]) -> usize {
    let sx = find(pdf, b"startxref\n", pdf.len().saturating_sub(64)).expect("startxref");
    let at: usize = std::str::from_utf8(&pdf[sx + 10..]).unwrap().lines().next().unwrap().parse().unwrap();
    assert!(pdf[at..].starts_with(b"xref\n0 "), "startxref points at the xref table");
    let table = std::str::from_utf8(&pdf[at..]).unwrap();
    let mut lines = table.lines().skip(1);
    let count: usize = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
    assert_eq!(lines.next().unwrap(), "0000000000 65535 f ");
    for n in 1..count {
        let line = lines.next().unwrap();
        assert_eq!(line.len(), 19, "xref lines are 20 bytes with EOL");
        let off: usize = line[..10].parse().unwrap();
        assert!(pdf[off..].starts_with(format!("{n} 0 obj\n").as_bytes()), "object {n} at {off}");
    }
    assert!(table.contains(&format!("/Size {count}")));
    count - 1
}

/// Checks every stream's /Length and inflates it; returns the inflated streams.
fn check_streams(pdf: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(s) = find(pdf, b">>\nstream\n", pos) {
        let dict_start = pdf[..s].windows(2).rposition(|w| w == b"<<").unwrap();
        let dict = std::str::from_utf8(&pdf[dict_start..s]).unwrap();
        let len: usize = dict.split("/Length ").nth(1).unwrap().split([' ', '/', '>']).next().unwrap().parse().unwrap();
        let data_start = s + 10;
        assert!(pdf[data_start + len..].starts_with(b"\nendstream"), "stream length is exact");
        let mut inflated = Vec::new();
        flate2::read::ZlibDecoder::new(&pdf[data_start..data_start + len]).read_to_end(&mut inflated).expect("inflates");
        out.push(inflated);
        pos = data_start + len;
    }
    out
}

/// Records a glyph outline as path commands in font units.
fn outline_of(fr: &FontRef, gid: u32) -> Path {
    let mut p = Path::new();
    struct Rec<'a>(&'a mut Path);
    impl skrifa::outline::OutlinePen for Rec<'_> {
        fn move_to(&mut self, x: f32, y: f32) {
            self.0.move_to(pt(x, y));
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.0.line_to(pt(x, y));
        }
        fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
            self.0.quad_to(pt(a, b), pt(x, y));
        }
        fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
            self.0.cubic_to(pt(a, b), pt(c, d), pt(x, y));
        }
        fn close(&mut self) {
            self.0.close();
        }
    }
    if let Some(g) = OutlineGlyphCollection::new(fr).get(GlyphId::new(gid)) {
        g.draw(DrawSettings::unhinted(Size::unscaled(), LocationRef::default()), &mut Rec(&mut p)).unwrap();
    }
    p
}

fn shapes_page(doc: &mut Document) {
    let mut page = doc.page(200.0, 100.0);
    page.fill(&Path::rounded_rect(Rect::from_min_size(pt(10.0, 10.0), 50.0, 20.0), 4.0), Color::rgba(200, 0, 0, 128), FillRule::NonZero);
    page.stroke(&Path::circle(pt(100.0, 50.0), 20.0), &Stroke::new(1.5, Color::BLACK).dash(Dash::new(3.0, 2.0)));
    page.link(Rect::from_min_size(pt(0.0, 80.0), 100.0, 20.0), "https://askit.fun");
    page.bookmark("Shapes");
}

#[test]
fn xref_offsets_and_streams_are_valid() {
    let mut doc = Document::new();
    doc.set_info(Info { title: Some("Tést".into()), producer: Some("tg-pdf".into()), ..Info::default() });
    shapes_page(&mut doc);
    shapes_page(&mut doc);
    let pdf = doc.finish();
    assert!(pdf.starts_with(b"%PDF-1.7\n"));
    assert!(pdf.ends_with(b"%%EOF\n"));
    let n = check_xref(&pdf);
    assert!(n >= 8);
    let streams = check_streams(&pdf);
    assert_eq!(streams.len(), 2, "one content stream per page");
    let page = String::from_utf8(streams[0].clone()).unwrap();
    assert!(page.starts_with("1 0 0 -1 0 100 cm\n"), "page space is flipped to y-down");
    assert!(page.contains("[3 2] 0 d"));
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("/URI (https://askit.fun)"));
    assert!(text.contains("/Rect [0 0 100 20]"), "link rect is converted to y-up");
    assert!(text.contains("/Title <FEFF005400E900730074>"));
    assert!(text.contains("/Lang (en)"));
    assert!(text.contains("/Type /Outlines"));
}

#[test]
fn output_is_deterministic_and_empty_documents_get_a_page() {
    let make = || {
        let mut d = Document::new();
        shapes_page(&mut d);
        d.finish()
    };
    assert_eq!(make(), make());
    let empty = Document::new().finish();
    check_xref(&empty);
    assert!(String::from_utf8_lossy(&empty).contains("/Count 1"));
}

#[test]
fn text_is_embedded_as_a_subset_with_to_unicode() {
    let (Some(text), Some(music)) = (system_font("segoeui.ttf"), system_font("seguisym.ttf")) else { return };
    let mut doc = Document::new();
    let ft = doc.add_font(&text);
    let fm = doc.add_font(&music);
    assert_eq!(doc.add_font(&text.clone()), ft, "same font, same id");
    {
        let mut page = doc.page(300.0, 200.0);
        page.text(ft, 12.0, pt(10.0, 30.0), "Café AVA", Color::BLACK);
        page.text(fm, 30.0, pt(10.0, 100.0), "𝄞𝄢♯♭", Color::rgba(0, 0, 255, 200));
    }
    let pdf = doc.finish();
    check_xref(&pdf);
    let streams = check_streams(&pdf);
    let all = String::from_utf8_lossy(&pdf);
    assert_eq!(all.matches("/Subtype /CIDFontType2").count(), 2);
    assert!(all.contains("/CIDToGIDMap /Identity"));
    let cmaps: Vec<String> = streams.iter().map(|s| String::from_utf8_lossy(s).into_owned()).filter(|s| s.contains("begincmap")).collect();
    assert_eq!(cmaps.len(), 2);
    assert!(cmaps.iter().any(|c| c.contains("<D834DD1E>")), "G clef maps to U+1D11E via surrogates");
    assert!(cmaps.iter().any(|c| c.contains("<00E9>")), "é is searchable");
    let content = String::from_utf8_lossy(&streams[0]);
    assert!(content.contains("1 0 0 -1 10 30 Tm"), "text matrix counter-flips glyphs: {content}");
    assert!(content.contains("TJ"));

    // The embedded subsets are small: Segoe UI Symbol is 2.5 MB.
    let font_files: Vec<&Vec<u8>> = streams.iter().filter(|s| s.starts_with(&[0, 1, 0, 0])).collect();
    assert_eq!(font_files.len(), 2);
    for f in &font_files {
        assert!(f.len() < 20_000, "subset is {} bytes", f.len());
        FontRef::new(f).expect("subset parses");
        Font::new(f.to_vec()).expect("subset loads as a font again");
    }
}

#[test]
fn subset_keeps_outlines_identical() {
    for (file, sample) in [("segoeui.ttf", "Hello, Café ÅÑü fi 0123"), ("seguisym.ttf", "𝄞𝄢𝄽𝄾𝄿𝅀𝅁♯♭♮é"), ("segoeuib.ttf", "Bold éé")]
    {
        let Some(font) = system_font(file) else { return };
        let fr = font.font_ref().unwrap();
        let mut used: Vec<u16> = vec![0];
        for g in font.layout(sample, 10.0) {
            if !used.contains(&g.glyph) {
                used.push(g.glyph);
            }
        }
        let sub = subset::subset(&fr, &used).unwrap();
        assert!(sub.glyphs.len() >= used.len());
        let sfr = FontRef::new(&sub.bytes).expect("subset parses");
        assert_eq!(sfr.maxp().unwrap().num_glyphs() as usize, sub.glyphs.len());
        let glyf = fr.table_data(Tag::new(b"glyf")).unwrap();
        let mut composites = 0;
        for (new, old) in sub.glyphs.iter().enumerate() {
            let a = outline_of(&fr, *old as u32);
            let b = outline_of(&sfr, new as u32);
            assert_eq!(a, b, "{file}: glyph {old} -> {new} keeps its outline");
            let gm_a = fr.glyph_metrics(Size::unscaled(), LocationRef::default());
            let gm_b = sfr.glyph_metrics(Size::unscaled(), LocationRef::default());
            assert_eq!(gm_a.advance_width(GlyphId::new(*old as u32)), gm_b.advance_width(GlyphId::new(new as u32)));
            let _ = glyf;
            if fr
                .loca(None)
                .ok()
                .and_then(|l| l.get_glyf(GlyphId::new(*old as u32), &fr.glyf().unwrap()).ok().flatten())
                .is_some_and(|g| matches!(g, skrifa::raw::tables::glyf::Glyph::Composite(_)))
            {
                composites += 1;
            }
        }
        if file == "segoeui.ttf" {
            assert!(composites > 0, "sample includes composite glyphs (é, Ñ, ü)");
        }
        assert!(sfr.table_data(Tag::new(b"fpgm")).is_none(), "hinting is dropped");
    }
}

#[test]
fn measure_matches_layout_and_music_font_covers_supplementary_plane() {
    let (Some(text), Some(music)) = (system_font("segoeui.ttf"), system_font("seguisym.ttf")) else { return };
    let w = text.measure("AVA", 20.0);
    let sum: f32 = text.layout("AVA", 20.0).iter().map(|g| g.advance).sum();
    assert!((w - sum).abs() < 1e-4);
    let unkerned: f32 = "AVA".chars().map(|c| text.measure(&c.to_string(), 20.0)).sum();
    assert!(w < unkerned, "A-V is kerned: {w} vs {unkerned}");
    assert!(music.has_char('𝄞') && music.has_char('𝅁'));
    assert!(!text.has_char('𝄞'));
    let m = text.metrics();
    assert!(m.ascent > 0.5 && m.descent < 0.0 && m.cap_height > 0.6 && m.x_height > 0.4, "{m:?}");
    let clef = music.ink_bounds("𝄞", 40.0).unwrap();
    assert!(clef.min.y < -10.0 && clef.max.y > 5.0, "the G clef reaches below the baseline: {clef:?}");
    assert!(text.ink_bounds(" ", 12.0).is_none());
    // y-down outlines: the top of 'H' is above (less than) the baseline.
    let h = text.ink_bounds("H", 10.0).unwrap();
    assert!((h.min.y + m.cap_height * 10.0).abs() < 0.05 && h.max.y.abs() < 0.05);
}

#[test]
fn outline_fallback_draws_forms_with_actual_text() {
    let Some(font) = system_font("segoeui.ttf") else { return };
    // Force the outline path by flipping fsType to "restricted license".
    let mut bytes = std::fs::read("C:/Windows/Fonts/segoeui.ttf").unwrap();
    let fr = FontRef::new(&bytes).unwrap();
    let os2 = fr.table_directory().table_records().iter().find(|r| r.tag() == Tag::new(b"OS/2")).unwrap().offset() as usize;
    bytes[os2 + 8..os2 + 10].copy_from_slice(&2u16.to_be_bytes());
    let restricted = Font::new(bytes).unwrap();
    assert_eq!(restricted.embedding(), Embedding::Outlines);
    assert_eq!(font.embedding(), Embedding::Subset);

    let mut doc = Document::new();
    let f = doc.add_font(&restricted);
    {
        let mut page = doc.page(200.0, 100.0);
        page.text(f, 12.0, pt(10.0, 50.0), "Hello Hello", Color::BLACK);
    }
    let pdf = doc.finish();
    check_xref(&pdf);
    let streams = check_streams(&pdf);
    let s = String::from_utf8_lossy(&pdf);
    assert!(!s.contains("FontFile2"), "restricted fonts are not embedded");
    assert_eq!(s.matches("/Subtype /Form").count(), 4, "one form per distinct inked glyph (H e l o)");
    let content = streams.iter().map(|s| String::from_utf8_lossy(s)).find(|s| s.contains("BDC")).unwrap();
    assert!(content.contains("/ActualText (Hello Hello)"));
    assert_eq!(content.matches(" Do Q").count(), 10);
}

#[test]
fn malformed_fonts_never_panic() {
    let Ok(original) = std::fs::read("C:/Windows/Fonts/segoeui.ttf") else { return };
    // Truncations.
    for len in [0, 4, 12, 100, 1000, 10_000, 100_000, original.len() / 2, original.len() - 1] {
        if let Ok(f) = Font::new(original[..len].to_vec()) {
            exercise(&f);
        }
    }
    // Deterministic byte corruption, concentrated in the glyph data.
    let fr = FontRef::new(&original).unwrap();
    let rec = |t: &[u8; 4]| {
        let r = fr.table_directory().table_records().iter().find(|r| r.tag() == Tag::new(t)).unwrap();
        (r.offset() as usize, r.length() as usize)
    };
    let regions = [rec(b"glyf"), rec(b"loca"), rec(b"hmtx"), rec(b"cmap"), rec(b"maxp"), rec(b"head"), (0, 400)];
    let mut seed: u64 = 0x1234_5678;
    let mut next = || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize
    };
    let mut loaded = 0;
    for round in 0..60 {
        let mut bytes = original.clone();
        let (off, len) = regions[round % regions.len()];
        for _ in 0..64 {
            let i = off + next() % len.max(1);
            if let Some(b) = bytes.get_mut(i) {
                *b = (next() & 0xFF) as u8;
            }
        }
        if let Ok(f) = Font::new(bytes) {
            loaded += 1;
            exercise(&f);
        }
    }
    assert!(loaded > 20, "most corrupted fonts still load and get exercised ({loaded}/60)");
}

fn exercise(f: &Font) {
    let s = "Hé AV 𝄞 fi";
    let _ = (f.measure(s, 12.0), f.has_char('é'), f.metrics(), f.ink_bounds(s, 12.0));
    let mut doc = Document::new();
    let id = doc.add_font(f);
    {
        let mut page = doc.page(100.0, 100.0);
        page.text(id, 12.0, pt(5.0, 50.0), s, Color::BLACK);
    }
    let pdf = doc.finish();
    check_xref(&pdf);
}

#[test]
fn collections_and_no_subsetting_fonts() {
    // A .ttc collection: every face loads and embeds as a subset.
    if let Ok(ttc) = std::fs::read("C:/Windows/Fonts/cambria.ttc") {
        for index in 0..2 {
            let font = Font::from_collection(ttc.clone(), index).expect("ttc face");
            let mut doc = Document::new();
            let f = doc.add_font(&font);
            doc.page(100.0, 100.0).text(f, 12.0, pt(5.0, 50.0), "Cambria x²", Color::BLACK);
            let pdf = doc.finish();
            check_xref(&pdf);
            let files: Vec<Vec<u8>> = check_streams(&pdf).into_iter().filter(|s| s.starts_with(&[0, 1, 0, 0])).collect();
            assert_eq!(files.len(), 1);
            FontRef::new(&files[0]).expect("subset of a ttc face parses");
        }
        assert!(Font::from_collection(ttc, 99).is_err());
    }
    // fsType bit 8 (no subsetting): the whole font is embedded, CIDs are glyph ids.
    let Ok(mut bytes) = std::fs::read("C:/Windows/Fonts/segoeui.ttf") else { return };
    let len = bytes.len();
    let fr = FontRef::new(&bytes).unwrap();
    let os2 = fr.table_directory().table_records().iter().find(|r| r.tag() == Tag::new(b"OS/2")).unwrap().offset() as usize;
    bytes[os2 + 8..os2 + 10].copy_from_slice(&0x0108u16.to_be_bytes());
    let font = Font::new(bytes).unwrap();
    assert_eq!(font.embedding(), Embedding::Full);
    let gid_h = font.layout("H", 10.0)[0].glyph;
    let mut doc = Document::new();
    let f = doc.add_font(&font);
    doc.page(100.0, 100.0).text(f, 12.0, pt(5.0, 50.0), "HH", Color::BLACK);
    let pdf = doc.finish();
    let streams = check_streams(&pdf);
    assert!(streams.iter().any(|s| s.len() == len), "the full font is embedded");
    let content = streams.iter().map(|s| String::from_utf8_lossy(s)).find(|s| s.contains("TJ")).unwrap();
    assert!(content.contains(&format!("<{gid_h:04X}><{gid_h:04X}>")), "CID = glyph id: {content}");
}

#[test]
fn every_drawn_glyph_has_text_or_actual_text() {
    let Some(music) = system_font("seguisym.ttf") else { return };
    let mut doc = Document::new();
    let f = doc.add_font(&music);
    {
        let mut page = doc.page(200.0, 100.0);
        // Notes as decomposed sequences: harfrust may draw them with several
        // glyphs per cluster, or compose them into one.
        for (i, s) in ["\u{1D15F}", "\u{1D158}\u{1D165}", "\u{1D158}\u{1D165}\u{1D16E}", "\u{1D157}\u{1D165}"].iter().enumerate() {
            page.text(f, 24.0, pt(10.0 + 40.0 * i as f32, 50.0), s, Color::BLACK);
        }
    }
    let pdf = doc.finish();
    let streams: Vec<String> = check_streams(&pdf).iter().map(|s| String::from_utf8_lossy(s).into_owned()).collect();
    let cmap = streams.iter().find(|s| s.contains("begincmap")).unwrap();
    let content = streams.iter().find(|s| s.contains("TJ")).unwrap();
    let mut in_actual = false;
    for line in content.lines() {
        if line.contains("/ActualText") {
            in_actual = true;
        } else if line == "EMC" {
            in_actual = false;
        } else if line.ends_with("TJ") && !in_actual {
            for cid in line.split('<').skip(1).map(|p| &p[..4]) {
                assert!(cmap.contains(&format!("<{cid}> <")), "CID {cid} has a ToUnicode entry");
            }
        }
    }
}
