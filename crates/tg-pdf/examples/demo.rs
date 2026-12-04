//! Writes a two-page showcase PDF: text in Segoe UI, Segoe UI Bold and
//! Segoe UI Symbol (music symbols from the supplementary plane) at several
//! sizes with metric guide lines, a little score, shapes, alpha, clipping,
//! dashes, transforms, the outline fallback, bookmarks and a link.
//!
//! `cargo run -p tg-pdf --example demo [output.pdf]`
//! (default: %TEMP%\claude\pdf-scratch\demo.pdf)

use std::time::Instant;

use tg_pdf::{
    Color, Dash, Document, FillRule, Font, FontId, Info, LineCap, LineJoin, Page, PageSize, Path, PathSink, Rect, Stroke, Transform, pt,
};

const INK: Color = Color::rgb(0x1d, 0x1d, 0x1f);
const GUIDE: Color = Color::rgba(0xe0, 0x30, 0x30, 140);
const BLUE: Color = Color::rgb(0x25, 0x63, 0xeb);
const GREY: Color = Color::rgb(0x6b, 0x72, 0x80);

struct Fonts {
    text: FontId,
    bold: FontId,
    music: FontId,
    outlined: FontId,
}

fn main() {
    let out = std::env::args().nth(1).map(std::path::PathBuf::from).unwrap_or_else(|| {
        let dir = std::env::temp_dir().join("claude").join("pdf-scratch");
        let _ = std::fs::create_dir_all(&dir);
        dir.join("demo.pdf")
    });
    let read = |f: &str| std::fs::read(format!("C:/Windows/Fonts/{f}")).unwrap_or_else(|e| panic!("{f}: {e}"));

    let t0 = Instant::now();
    let text = Font::new(read("segoeui.ttf")).expect("segoeui");
    let bold = Font::new(read("segoeuib.ttf")).expect("segoeuib");
    let music = Font::new(read("seguisym.ttf")).expect("seguisym");
    // The same Segoe UI with its licence bits set to "restricted", to show
    // the outline fallback (glyphs as Form XObjects + ActualText).
    let outlined = Font::new(restricted_copy(read("segoeui.ttf"))).expect("restricted copy");
    let t_load = t0.elapsed();

    let mut doc = Document::new();
    doc.set_info(Info {
        title: Some("tg-pdf demo — RustGuitar".into()),
        author: Some("askit.fun".into()),
        subject: Some("Vector pages with embedded TrueType subsets".into()),
        keywords: Some("pdf, music, 𝄞".into()),
        creator: Some("RustGuitar".into()),
        producer: Some(format!("tg-pdf {}", env!("CARGO_PKG_VERSION"))),
        creation_date: None,
    });
    let fonts =
        Fonts { text: doc.add_font(&text), bold: doc.add_font(&bold), music: doc.add_font(&music), outlined: doc.add_font(&outlined) };

    let t1 = Instant::now();
    page_one(&mut doc, &fonts);
    page_two(&mut doc, &fonts);
    let pdf = doc.finish();
    let t_write = t1.elapsed();

    std::fs::write(&out, &pdf).expect("write pdf");
    println!(
        "wrote {} ({} bytes) — fonts loaded in {:.1} ms, pages + subsets + compression in {:.1} ms",
        out.display(),
        pdf.len(),
        t_load.as_secs_f64() * 1000.0,
        t_write.as_secs_f64() * 1000.0
    );
}

fn restricted_copy(mut bytes: Vec<u8>) -> Vec<u8> {
    // Find the OS/2 table record and set fsType (offset 8) to 0x0002.
    let n = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    for i in 0..n {
        let r = 12 + i * 16;
        if &bytes[r..r + 4] == b"OS/2" {
            let off = u32::from_be_bytes([bytes[r + 8], bytes[r + 9], bytes[r + 10], bytes[r + 11]]) as usize;
            bytes[off + 8..off + 10].copy_from_slice(&2u16.to_be_bytes());
        }
    }
    bytes
}

fn line(page: &mut Page, x0: f32, y0: f32, x1: f32, y1: f32, w: f32, c: Color) {
    page.stroke(&Path::line(pt(x0, y0), pt(x1, y1)), &Stroke::new(w, c));
}

/// Text with guide lines at the baseline, x-height, cap height, ascent and
/// descent, so a rendered image shows whether glyphs sit where metrics say.
fn guided(page: &mut Page, font: FontId, size: f32, x: f32, y: f32, s: &str, color: Color) -> f32 {
    let f = page.font(font).clone();
    let m = f.metrics();
    let w = f.measure(s, size);
    for (v, alpha) in [(0.0, 200), (m.x_height, 70), (m.cap_height, 110), (m.ascent, 50), (m.descent, 50)] {
        line(page, x - 2.0, y - v * size, x + w + 2.0, y - v * size, 0.35, GUIDE.with_alpha(alpha));
    }
    page.text(font, size, pt(x, y), s, color);
    w
}

fn page_one(doc: &mut Document, f: &Fonts) {
    let (w, h) = PageSize::A4;
    let mut page = doc.page(w, h);
    page.bookmark("Text, symbols and a score");
    let m = 48.0;

    // Header band
    page.fill(&Path::rect(Rect::from_min_size(pt(0.0, 0.0), w, 92.0)), Color::rgb(0x11, 0x18, 0x27), FillRule::NonZero);
    page.text(f.bold, 26.0, pt(m, 50.0), "tg-pdf", Color::WHITE);
    let tw = page.font(f.bold).measure("tg-pdf", 26.0);
    page.text(f.text, 13.0, pt(m + tw + 10.0, 50.0), "vector pages · TrueType subsets · selectable text", Color::rgb(0xcb, 0xd5, 0xe1));
    page.text(f.music, 30.0, pt(w - m - 60.0, 62.0), "𝄞𝄢", Color::rgb(0xfb, 0xbf, 0x24));
    page.text(
        f.text,
        9.0,
        pt(m, 74.0),
        "Segoe UI · Segoe UI Bold · Segoe UI Symbol — shaped with harfrust, like egui",
        Color::rgb(0x94, 0xa3, 0xb8),
    );

    // Sizes ladder (Segoe UI) with metric guides
    let mut y = 128.0;
    page.text(f.bold, 11.0, pt(m, y), "Segoe UI at 6 – 36 pt (guides: descent, baseline, x-height, cap height, ascent)", GREY);
    y += 22.0;
    for size in [6.0, 8.0, 10.0, 12.0, 18.0, 24.0, 36.0] {
        let label = format!("{size} pt");
        page.text(f.text, 7.0, pt(m, y), &label, GREY);
        let sample = if size < 20.0 { "Hxg AVATAR Wave fi ff 0123 é ü ñ" } else { "Hxg AVATAR fi 0123 é ñ" };
        guided(&mut page, f.text, size, m + 34.0, y, sample, INK);
        y += size * 1.35 + 6.0;
    }
    y += 6.0;
    page.text(f.bold, 11.0, pt(m, y), "Segoe UI Bold", GREY);
    y += 26.0;
    guided(&mut page, f.bold, 22.0, m, y, "Bold Title — Kerning: AV To Ty", INK);

    // Music symbols (Segoe UI Symbol, supplementary plane)
    y += 40.0;
    page.text(f.bold, 11.0, pt(m, y), "Segoe UI Symbol: clefs, rests, accidentals, notes (U+1D11E …)", GREY);
    y += 52.0;
    let mut x = m;
    for (s, size) in [("𝄞", 44.0), ("𝄢", 44.0), ("𝄡", 44.0), ("𝄽", 32.0), ("𝄾", 32.0), ("𝄿", 32.0), ("𝅀", 32.0), ("𝅁", 32.0)]
    {
        let adv = guided(&mut page, f.music, size, x, y, s, INK);
        x += adv + 14.0;
    }
    for (s, size) in [("♯", 30.0), ("♭", 30.0), ("♮", 30.0), ("𝅝", 30.0), ("𝅗𝅥", 30.0), ("𝅘𝅥", 30.0), ("𝅘𝅥𝅮", 30.0)]
    {
        let adv = guided(&mut page, f.music, size, x, y, s, BLUE);
        x += adv + 10.0;
    }
    // Ink bounds around the G clef at a big size.
    y += 24.0;
    for (i, size) in [12.0f32, 18.0, 26.0, 40.0, 60.0].into_iter().enumerate() {
        let gx = m + i as f32 * 62.0 + 10.0;
        let gy = y + 60.0;
        let font = page.font(f.music).clone();
        if let Some(b) = font.ink_bounds("𝄞", size) {
            page.stroke(&Path::rect(b.translate(gx, gy)), &Stroke::new(0.3, BLUE.with_alpha(160)));
        }
        line(&mut page, gx - 4.0, gy, gx + size * 0.6, gy, 0.35, GUIDE);
        page.text(f.music, size, pt(gx, gy), "𝄞", INK);
    }

    // A tiny score: staff, clef, notes, stems, beam, tab with fret numbers.
    score(&mut page, f, m, y + 120.0, w - 2.0 * m);

    footer(&mut page, f, w, h, 1);
}

fn score(page: &mut Page, f: &Fonts, x0: f32, top: f32, width: f32) {
    let gap = 7.0;
    let staff = Stroke::new(0.6, INK);
    for i in 0..5 {
        let y = top + i as f32 * gap;
        page.stroke(&Path::line(pt(x0, y), pt(x0 + width, y)), &staff);
    }
    // G clef: its origin sits on the G line (second from the bottom).
    page.text(f.music, gap * 4.6, pt(x0 + 4.0, top + 3.0 * gap), "𝄞", INK);
    page.text(f.bold, gap * 2.0, pt(x0 + 34.0, top + 2.0 * gap - 1.0), "4", INK);
    page.text(f.bold, gap * 2.0, pt(x0 + 34.0, top + 4.0 * gap - 1.0), "4", INK);
    // Noteheads (rotated ellipses through a transform), stems, a beam.
    let notes = [(70.0, 3.5), (100.0, 3.0), (130.0, 2.5), (160.0, 2.0), (200.0, 1.5), (230.0, 2.5)];
    for (i, (dx, line_pos)) in notes.iter().enumerate() {
        let cx = x0 + dx;
        let cy = top + line_pos * gap;
        page.save();
        page.transform(Transform::rotate(-0.35).then(&Transform::translate(cx, cy)));
        let head = Path::ellipse(pt(0.0, 0.0), gap * 0.62, gap * 0.42);
        if i == 3 {
            page.stroke(&head, &Stroke::new(1.2, INK));
        } else {
            page.fill(&head, INK, FillRule::NonZero);
        }
        page.restore();
        page.stroke(&Path::line(pt(cx + gap * 0.55, cy - 1.0), pt(cx + gap * 0.55, top - 2.0 * gap)), &Stroke::new(0.8, INK));
    }
    page.fill(
        &Path::rect(Rect::from_min_max(pt(x0 + 70.0 + 3.6, top - 2.0 * gap), pt(x0 + 130.0 + 4.6, top - 2.0 * gap + 3.0))),
        INK,
        FillRule::NonZero,
    );
    page.text(f.music, gap * 3.4, pt(x0 + 186.0, top + 1.5 * gap + 3.0), "♯", INK);
    page.text(f.music, gap * 3.7, pt(x0 + 270.0, top + 2.0 * gap), "𝄽", INK);
    page.text(f.music, gap * 3.7, pt(x0 + 300.0, top + 2.0 * gap), "𝄾", INK);
    // barlines
    for bx in [x0 + 250.0, x0 + width] {
        page.stroke(&Path::line(pt(bx, top), pt(bx, top + 4.0 * gap)), &Stroke::new(0.9, INK));
    }

    // Tablature: fret numbers centred on the string lines by cap height,
    // on a paper-coloured knockout, like the editor draws them.
    let tab_top = top + 4.0 * gap + 26.0;
    let tgap = 8.5;
    for i in 0..6 {
        let y = tab_top + i as f32 * tgap;
        page.stroke(&Path::line(pt(x0, y), pt(x0 + width, y)), &Stroke::new(0.5, GREY));
    }
    for (k, ch) in ["T", "A", "B"].iter().enumerate() {
        page.text(f.bold, 9.0, pt(x0 + 6.0, tab_top + 1.6 * tgap + k as f32 * 10.0), ch, INK);
    }
    let tf = page.font(f.text).clone();
    let size = 9.0;
    let cap = tf.metrics().cap_height * size;
    for (dx, string, fret) in [(70.0, 3, "0"), (100.0, 2, "2"), (130.0, 2, "3"), (160.0, 1, "5"), (200.0, 0, "12"), (230.0, 4, "7")] {
        let w = tf.measure(fret, size);
        let cx = x0 + dx + 3.0;
        let cy = tab_top + string as f32 * tgap;
        page.fill(
            &Path::rect(Rect::from_min_max(pt(cx - w / 2.0 - 1.0, cy - cap / 2.0 - 1.5), pt(cx + w / 2.0 + 1.0, cy + cap / 2.0 + 1.5))),
            Color::WHITE,
            FillRule::NonZero,
        );
        page.text(f.text, size, pt(cx - w / 2.0, cy + cap / 2.0), fret, INK);
    }
    // a "let ring" dashed line
    page.text(f.text, 7.5, pt(x0 + 60.0, tab_top + 6.0 * tgap + 6.0), "let ring", GREY);
    page.stroke(
        &Path::line(pt(x0 + 92.0, tab_top + 6.0 * tgap + 3.5), pt(x0 + 240.0, tab_top + 6.0 * tgap + 3.5)),
        &Stroke::new(0.6, GREY).dash(Dash::new(3.0, 2.0)),
    );
}

fn page_two(doc: &mut Document, f: &Fonts) {
    // Landscape Letter: pages may have any size.
    let (w, h) = (PageSize::LETTER.1, PageSize::LETTER.0);
    let mut page = doc.page(w, h);
    page.bookmark("Shapes, alpha, clipping, outline fallback");
    let m = 48.0;
    page.text(f.bold, 20.0, pt(m, 56.0), "Shapes, strokes, alpha and clipping", INK);

    // Filled and stroked shapes
    let y = 90.0;
    page.fill(&Path::rect(Rect::from_min_size(pt(m, y), 80.0, 50.0)), BLUE, FillRule::NonZero);
    page.fill_and_stroke(
        &Path::rounded_rect(Rect::from_min_size(pt(m + 100.0, y), 80.0, 50.0), 12.0),
        Color::rgb(0xfe, 0xf3, 0xc7),
        FillRule::NonZero,
        &Stroke::new(2.0, Color::rgb(0xd9, 0x77, 0x06)),
    );
    page.stroke(&Path::circle(pt(m + 240.0, y + 25.0), 25.0), &Stroke::new(3.0, Color::rgb(0x05, 0x96, 0x69)));
    page.fill(&Path::ellipse(pt(m + 330.0, y + 25.0), 40.0, 18.0), Color::rgb(0x7c, 0x3a, 0xed), FillRule::NonZero);
    // Even-odd vs non-zero star
    for (i, rule) in [FillRule::NonZero, FillRule::EvenOdd].into_iter().enumerate() {
        let c = pt(m + 430.0 + i as f32 * 70.0, y + 25.0);
        let pts: Vec<_> = (0..5)
            .map(|k| {
                let a = -std::f32::consts::FRAC_PI_2 + k as f32 * 4.0 * std::f32::consts::PI / 5.0;
                pt(c.x + 28.0 * a.cos(), c.y + 28.0 * a.sin())
            })
            .collect();
        page.fill(&Path::polyline(&pts, true), Color::rgb(0xdc, 0x26, 0x26), rule);
    }
    page.text(f.text, 8.0, pt(m + 412.0, y + 66.0), "non-zero      even-odd", GREY);

    // Caps, joins, dashes
    let y = 190.0;
    for (i, cap) in [LineCap::Butt, LineCap::Round, LineCap::Square].into_iter().enumerate() {
        let yy = y + i as f32 * 18.0;
        page.stroke(&Path::line(pt(m + 10.0, yy), pt(m + 110.0, yy)), &Stroke::new(9.0, INK.with_alpha(200)).cap(cap));
        line(&mut page, m + 10.0, yy - 8.0, m + 10.0, yy + 8.0, 0.4, GUIDE);
        line(&mut page, m + 110.0, yy - 8.0, m + 110.0, yy + 8.0, 0.4, GUIDE);
    }
    for (i, join) in [LineJoin::Miter, LineJoin::Round, LineJoin::Bevel].into_iter().enumerate() {
        let x = m + 150.0 + i as f32 * 60.0;
        page.stroke(
            &Path::polyline(&[pt(x, y + 40.0), pt(x + 20.0, y - 4.0), pt(x + 40.0, y + 40.0)], false),
            &Stroke::new(8.0, BLUE).join(join),
        );
    }
    for (i, d) in [Dash::new(6.0, 3.0), Dash::new(1.0, 2.0), Dash { on: 10.0, off: 4.0, phase: 5.0 }].into_iter().enumerate() {
        let yy = y + i as f32 * 16.0;
        page.stroke(&Path::line(pt(m + 350.0, yy), pt(m + 560.0, yy)), &Stroke::new(1.5, INK).dash(d));
    }
    // Quadratic and cubic curves
    let mut curve = Path::new();
    curve.move_to(pt(m + 580.0, y + 40.0));
    curve.quad_to(pt(m + 610.0, y - 20.0), pt(m + 640.0, y + 40.0));
    curve.cubic_to(pt(m + 650.0, y - 10.0), pt(m + 670.0, y + 60.0), pt(m + 680.0, y));
    page.stroke(&curve, &Stroke::new(2.0, Color::rgb(0xdb, 0x27, 0x77)).cap(LineCap::Round));

    // Alpha: overlapping translucent discs, translucent text and strokes.
    let y = 300.0;
    page.text(f.bold, 11.0, pt(m, y - 12.0), "Alpha (ExtGState)", GREY);
    for (i, c) in [Color::rgba(255, 0, 0, 120), Color::rgba(0, 170, 0, 120), Color::rgba(0, 0, 255, 120)].into_iter().enumerate() {
        let a = i as f32 * std::f32::consts::TAU / 3.0;
        page.fill(&Path::circle(pt(m + 60.0 + 18.0 * a.cos(), y + 45.0 + 18.0 * a.sin()), 30.0), c, FillRule::NonZero);
    }
    page.text(f.bold, 44.0, pt(m + 130.0, y + 60.0), "Translucent", Color::rgba(0x25, 0x63, 0xeb, 90));
    page.text(f.music, 44.0, pt(m + 140.0, y + 60.0), "𝄞", Color::rgba(0, 0, 0, 160));
    page.stroke(&Path::line(pt(m + 120.0, y + 40.0), pt(m + 420.0, y + 40.0)), &Stroke::new(6.0, Color::rgba(250, 204, 21, 140)));

    // Clipping: a circle and text clipped to a rect.
    let clip = Rect::from_min_size(pt(m + 470.0, y), 140.0, 70.0);
    page.stroke(&Path::rect(clip), &Stroke::new(0.5, GREY).dash(Dash::new(2.0, 2.0)));
    page.save();
    page.clip_rect(clip);
    page.fill(&Path::circle(pt(m + 610.0, y + 70.0), 50.0), Color::rgb(0xf9, 0x73, 0x16), FillRule::NonZero);
    page.text(f.bold, 30.0, pt(m + 440.0, y + 45.0), "Clipped text", INK);
    page.restore();
    page.text(f.text, 8.0, pt(m + 470.0, y + 82.0), "clip_rect + save/restore", GREY);

    // Transforms: rotated and scaled text stays upright relative to its own frame.
    let y = 420.0;
    page.text(f.bold, 11.0, pt(m, y), "Transforms and the outline fallback", GREY);
    for k in 0..6 {
        page.save();
        page.transform(Transform::rotate(-(k as f32) * 0.3).then(&Transform::translate(m + 20.0, y + 120.0)));
        page.text(f.text, 11.0, pt(26.0, 0.0), "RustGuitar", Color::rgb(30, 30 + k * 35, 200 - k * 25));
        page.restore();
    }
    // Restricted-licence font: drawn as outline XObjects with ActualText.
    page.text(f.text, 9.0, pt(m + 200.0, y + 30.0), "Outline fallback (fsType restricted → Form XObjects + ActualText):", GREY);
    page.text(f.outlined, 22.0, pt(m + 200.0, y + 60.0), "Restricted font, still copyable", INK);
    page.text(f.outlined, 12.0, pt(m + 200.0, y + 82.0), "Each glyph is drawn once and reused: aaaa bbbb", BLUE);
    // Same text embedded normally, for comparison.
    page.text(f.text, 22.0, pt(m + 200.0, y + 112.0), "Restricted font, still copyable", Color::rgb(0x05, 0x96, 0x69));
    page.text(
        f.text,
        8.0,
        pt(m + 200.0, y + 126.0),
        "↑ the same line with the embedded subset (should match the outline version exactly)",
        GREY,
    );

    footer(&mut page, f, w, h, 2);
}

/// Footer with the askit.fun credit; "askit.fun" is a link.
fn footer(page: &mut Page, f: &Fonts, w: f32, h: f32, n: u32) {
    let size = 8.5;
    let y = h - 28.0;
    line(page, 48.0, y - 12.0, w - 48.0, y - 12.0, 0.4, Color::rgb(0xd1, 0xd5, 0xdb));
    page.text(f.text, size, pt(48.0, y), &format!("Page {n} · tg-pdf demo"), GREY);
    let font = page.font(f.text).clone();
    let link = "askit.fun";
    let prefix = "Made with RustGuitar — by ";
    let lw = page.font(f.bold).measure(link, size);
    let pw = font.measure(prefix, size);
    let x = w - 48.0 - lw - pw;
    page.text(f.text, size, pt(x, y), prefix, GREY);
    page.text(f.bold, size, pt(x + pw, y), link, BLUE);
    let m = font.metrics();
    let rect = Rect::from_min_max(pt(x + pw - 1.0, y - m.ascent * size), pt(x + pw + lw + 1.0, y - m.descent * size));
    page.link(rect, "https://askit.fun");
}
