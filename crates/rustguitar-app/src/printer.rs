//! Printing on Windows: the system print dialog (printer, copies, page
//! range), then the same [`Pages`] the preview shows, drawn through GDI.
//!
//! Text goes out as real glyph runs (the shaping and the font files of the
//! PDF), so the printout matches the preview and the PDF exactly and stays
//! sharp at any printer resolution. A page larger than the printer's paper
//! is scaled down to fit, centred.

#![cfg(windows)]

use std::cell::RefCell;
use std::collections::HashMap;
use tg_model::Song;
use tg_render::fonts::FontSet;
use tg_render::page::Pages;
use tg_render::{Anchor, Canvas, Color, Font, Point, Rect};
use windows_sys::Win32::Foundation::{GlobalFree, POINT};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Storage::Xps::{AbortDoc, DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;

/// A printer chosen in the dialog, ready to print.
pub struct Job {
    hdc: HDC,
    /// 1-based inclusive page ranges; empty = all pages.
    ranges: Vec<(u32, u32)>,
    /// Print to this file instead (developer checks through a PDF printer).
    output: Option<Vec<u16>>,
}

// The device context is used by one thread at a time: created here, then
// handed to the printing thread, which deletes it.
unsafe impl Send for Job {}

impl Job {
    /// 0-based page indices to print.
    pub fn pages(&self, count: usize) -> Vec<usize> {
        if self.ranges.is_empty() {
            return (0..count).collect();
        }
        let mut out: Vec<usize> = Vec::new();
        for &(a, b) in &self.ranges {
            for p in a.max(1)..=b.min(count as u32) {
                let i = p as usize - 1;
                if !out.contains(&i) {
                    out.push(i);
                }
            }
        }
        out
    }
}

/// Show the system print dialog. `Ok(None)` when the user cancels.
pub fn choose(page_count: u32) -> Result<Option<Job>, String> {
    let mut ranges = [PRINTPAGERANGE { nFromPage: 1, nToPage: page_count.max(1) }; 16];
    let mut pd: PRINTDLGEXW = unsafe { std::mem::zeroed() };
    pd.lStructSize = std::mem::size_of::<PRINTDLGEXW>() as u32;
    pd.hwndOwner = unsafe { GetActiveWindow() };
    pd.Flags = PD_RETURNDC | PD_NOSELECTION | PD_NOCURRENTPAGE | PD_USEDEVMODECOPIESANDCOLLATE;
    pd.nMinPage = 1;
    pd.nMaxPage = page_count.max(1);
    pd.nPageRanges = 1;
    pd.nMaxPageRanges = ranges.len() as u32;
    pd.lpPageRanges = ranges.as_mut_ptr();
    pd.nCopies = 1;
    pd.nStartPage = START_PAGE_GENERAL;
    let hr = unsafe { PrintDlgExW(&mut pd) };
    unsafe {
        if !pd.hDevMode.is_null() {
            GlobalFree(pd.hDevMode);
        }
        if !pd.hDevNames.is_null() {
            GlobalFree(pd.hDevNames);
        }
    }
    if hr != 0 {
        return Err(format!("The print dialog could not open (error 0x{:08X}).", hr as u32));
    }
    if pd.dwResultAction != PD_RESULT_PRINT {
        if !pd.hDC.is_null() {
            unsafe { DeleteDC(pd.hDC) };
        }
        return Ok(None);
    }
    if pd.hDC.is_null() {
        return Err("The printer did not provide a drawing surface.".into());
    }
    let ranges = if pd.Flags & PD_PAGENUMS != 0 {
        ranges[..pd.nPageRanges as usize].iter().map(|r| (r.nFromPage, r.nToPage)).collect()
    } else {
        Vec::new()
    };
    Ok(Some(Job { hdc: pd.hDC, ranges, output: None }))
}

/// A job for a named printer without the dialog, printing into `file`
/// (developer snapshots: "Microsoft Print to PDF" checks the GDI output).
#[cfg(feature = "snapshot")]
pub fn job_to_file(printer: &str, file: &str) -> Option<Job> {
    let name: Vec<u16> = printer.encode_utf16().chain([0]).collect();
    let hdc = unsafe { CreateDCW(std::ptr::null(), name.as_ptr(), std::ptr::null(), std::ptr::null()) };
    (!hdc.is_null()).then(|| Job { hdc, ranges: Vec::new(), output: Some(file.encode_utf16().chain([0]).collect()) })
}

/// Print the chosen pages; returns how many were printed. Runs on any
/// thread (the dialog already closed).
pub fn print(job: Job, title: &str, pages: &Pages, song: &Song, music_font: bool) -> Result<usize, String> {
    let fonts = FontSet::system().ok_or("No usable system font found for printing")?;
    let hdc = job.hdc;
    let list = job.pages(pages.len());
    let result = (|| {
        let name: Vec<u16> = title.encode_utf16().chain([0]).collect();
        let output = job.output.as_ref().map_or(std::ptr::null(), |o| o.as_ptr());
        let di = DOCINFOW {
            cbSize: std::mem::size_of::<DOCINFOW>() as i32,
            lpszDocName: name.as_ptr(),
            lpszOutput: output,
            ..Default::default()
        };
        if unsafe { StartDocW(hdc, &di) } <= 0 {
            return Err("The printer refused the document.".to_string());
        }
        let geometry = Geometry::of(hdc, pages.page_size());
        for &i in &list {
            if unsafe { StartPage(hdc) } <= 0 {
                unsafe { AbortDoc(hdc) };
                return Err(format!("The printer stopped at page {}.", i + 1));
            }
            {
                let canvas = GdiCanvas::new(hdc, geometry, fonts);
                pages.draw(&canvas, song, i, music_font);
            }
            if unsafe { EndPage(hdc) } <= 0 {
                unsafe { AbortDoc(hdc) };
                return Err(format!("The printer stopped at page {}.", i + 1));
            }
        }
        unsafe { EndDoc(hdc) };
        Ok(list.len())
    })();
    unsafe { DeleteDC(hdc) };
    result
}

/// Points to device pixels on this printer.
#[derive(Clone, Copy)]
struct Geometry {
    /// Device pixels per point.
    scale_x: f32,
    scale_y: f32,
    /// Where the page's (0, 0) lands, in device pixels.
    origin_x: f32,
    origin_y: f32,
}

impl Geometry {
    fn of(hdc: HDC, (page_w, page_h): (f32, f32)) -> Geometry {
        let caps = |i: u32| unsafe { GetDeviceCaps(hdc, i as _) } as f32;
        let (dpi_x, dpi_y) = (caps(LOGPIXELSX).max(72.0), caps(LOGPIXELSY).max(72.0));
        // the paper, and the unprintable margin the device origin skips
        let (phys_w, phys_h) = (caps(PHYSICALWIDTH) / dpi_x * 72.0, caps(PHYSICALHEIGHT) / dpi_y * 72.0);
        let (off_x, off_y) = (caps(PHYSICALOFFSETX), caps(PHYSICALOFFSETY));
        let fit = if phys_w > 0.0 && phys_h > 0.0 { (phys_w / page_w).min(phys_h / page_h).min(1.0) } else { 1.0 };
        let (sx, sy) = (dpi_x / 72.0 * fit, dpi_y / 72.0 * fit);
        // centre a scaled-down page on the paper
        let pad_x = (phys_w - page_w * fit).max(0.0) / 2.0 * dpi_x / 72.0;
        let pad_y = (phys_h - page_h * fit).max(0.0) / 2.0 * dpi_y / 72.0;
        Geometry { scale_x: sx, scale_y: sy, origin_x: pad_x - off_x, origin_y: pad_y - off_y }
    }
}

struct GdiCanvas {
    hdc: HDC,
    g: Geometry,
    fonts: &'static FontSet,
    pens: RefCell<HashMap<(u32, u32), HPEN>>,
    brushes: RefCell<HashMap<u32, HBRUSH>>,
    gdi_fonts: RefCell<HashMap<(usize, i32), HFONT>>,
}

impl GdiCanvas {
    fn new(hdc: HDC, g: Geometry, fonts: &'static FontSet) -> GdiCanvas {
        unsafe {
            SetBkMode(hdc, TRANSPARENT as i32);
            SetPolyFillMode(hdc, WINDING);
            SetTextAlign(hdc, TA_BASELINE | TA_LEFT | TA_NOUPDATECP);
        }
        GdiCanvas { hdc, g, fonts, pens: Default::default(), brushes: Default::default(), gdi_fonts: Default::default() }
    }

    fn x(&self, x: f32) -> i32 {
        (self.g.origin_x + x * self.g.scale_x).round() as i32
    }

    fn y(&self, y: f32) -> i32 {
        (self.g.origin_y + y * self.g.scale_y).round() as i32
    }

    fn point(&self, p: Point) -> POINT {
        POINT { x: self.x(p.x), y: self.y(p.y) }
    }

    fn points(&self, pts: &[Point]) -> Vec<POINT> {
        pts.iter().map(|&p| self.point(p)).collect()
    }

    fn pen(&self, width: f32, c: Color) -> HPEN {
        let rgb = colorref(c);
        let w = (width * self.g.scale_x).round().max(1.0) as u32;
        *self.pens.borrow_mut().entry((rgb, w)).or_insert_with(|| {
            let brush = LOGBRUSH { lbStyle: BS_SOLID, lbColor: rgb, lbHatch: 0 };
            unsafe { ExtCreatePen((PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_FLAT | PS_JOIN_ROUND) as u32, w, &brush, 0, std::ptr::null()) }
        })
    }

    fn brush(&self, c: Color) -> HBRUSH {
        let rgb = colorref(c);
        *self.brushes.borrow_mut().entry(rgb).or_insert_with(|| unsafe { CreateSolidBrush(rgb) })
    }

    /// Select a pen (or none) and a brush (or none).
    fn select(&self, pen: Option<HPEN>, brush: Option<HBRUSH>) {
        unsafe {
            SelectObject(self.hdc, pen.map_or(GetStockObject(NULL_PEN), |p| p as HGDIOBJ));
            SelectObject(self.hdc, brush.map_or(GetStockObject(NULL_BRUSH), |b| b as HGDIOBJ));
        }
    }

    fn gdi_font(&self, face: usize, size: f32) -> HFONT {
        let px = (size * self.g.scale_y).round().max(1.0) as i32;
        *self.gdi_fonts.borrow_mut().entry((face, px)).or_insert_with(|| {
            let f = &self.fonts.faces[face];
            let name: Vec<u16> = f.gdi_name.encode_utf16().chain([0]).collect();
            let weight = if f.bold { FW_BOLD } else { FW_NORMAL } as i32;
            unsafe {
                CreateFontW(
                    -px,
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    OUT_TT_ONLY_PRECIS as u32,
                    CLIP_DEFAULT_PRECIS as u32,
                    ANTIALIASED_QUALITY as u32,
                    DEFAULT_PITCH as u32,
                    name.as_ptr(),
                )
            }
        })
    }

    fn rect_path(&self, r: Rect, radius: f32, pen: Option<HPEN>, brush: Option<HBRUSH>) {
        self.select(pen, brush);
        // without a pen GDI leaves out the right and bottom edge
        let extra = i32::from(pen.is_none());
        let (l, t, rr, b) = (self.x(r.min.x), self.y(r.min.y), self.x(r.max.x) + extra, self.y(r.max.y) + extra);
        unsafe {
            if radius > 0.0 {
                let d = (2.0 * radius * self.g.scale_x).round() as i32;
                RoundRect(self.hdc, l, t, rr, b, d, d);
            } else {
                Rectangle(self.hdc, l, t, rr, b);
            }
        }
    }

    fn ellipse(&self, c: Point, r: f32, pen: Option<HPEN>, brush: Option<HBRUSH>) {
        self.select(pen, brush);
        let extra = i32::from(pen.is_none());
        unsafe {
            Ellipse(self.hdc, self.x(c.x - r), self.y(c.y - r), self.x(c.x + r) + extra, self.y(c.y + r) + extra);
        }
    }
}

impl Drop for GdiCanvas {
    fn drop(&mut self) {
        unsafe {
            // deselect before deleting
            SelectObject(self.hdc, GetStockObject(BLACK_PEN));
            SelectObject(self.hdc, GetStockObject(WHITE_BRUSH));
            SelectObject(self.hdc, GetStockObject(SYSTEM_FONT));
            for (_, p) in self.pens.borrow_mut().drain() {
                DeleteObject(p as HGDIOBJ);
            }
            for (_, b) in self.brushes.borrow_mut().drain() {
                DeleteObject(b as HGDIOBJ);
            }
            for (_, f) in self.gdi_fonts.borrow_mut().drain() {
                DeleteObject(f as HGDIOBJ);
            }
        }
    }
}

/// GDI has no transparency: blend over white paper.
fn colorref(c: Color) -> u32 {
    let a = c.a as f32 / 255.0;
    let mix = |v: u8| (v as f32 * a + 255.0 * (1.0 - a)).round() as u32;
    mix(c.r) | (mix(c.g) << 8) | (mix(c.b) << 16)
}

impl Canvas for GdiCanvas {
    fn line(&self, a: Point, b: Point, width: f32, c: Color) {
        if c.is_transparent() {
            return;
        }
        self.select(Some(self.pen(width, c)), None);
        unsafe {
            MoveToEx(self.hdc, self.x(a.x), self.y(a.y), std::ptr::null_mut());
            LineTo(self.hdc, self.x(b.x), self.y(b.y));
        }
    }

    fn polyline(&self, points: &[Point], width: f32, c: Color) {
        if c.is_transparent() || points.len() < 2 {
            return;
        }
        self.select(Some(self.pen(width, c)), None);
        let pts = self.points(points);
        unsafe { Polyline(self.hdc, pts.as_ptr(), pts.len() as i32) };
    }

    fn closed_polyline(&self, points: &[Point], width: f32, c: Color) {
        if c.is_transparent() || points.len() < 2 {
            return;
        }
        self.select(Some(self.pen(width, c)), None);
        let pts = self.points(points);
        unsafe { Polygon(self.hdc, pts.as_ptr(), pts.len() as i32) };
    }

    fn fill_polygon(&self, points: &[Point], c: Color) {
        if c.is_transparent() || points.len() < 3 {
            return;
        }
        self.select(None, Some(self.brush(c)));
        let pts = self.points(points);
        unsafe { Polygon(self.hdc, pts.as_ptr(), pts.len() as i32) };
    }

    fn fill_rect(&self, r: Rect, radius: f32, c: Color) {
        if !c.is_transparent() {
            self.rect_path(r, radius, None, Some(self.brush(c)));
        }
    }

    fn stroke_rect(&self, r: Rect, radius: f32, width: f32, c: Color) {
        if !c.is_transparent() {
            self.rect_path(r, radius, Some(self.pen(width, c)), None);
        }
    }

    fn fill_circle(&self, center: Point, radius: f32, c: Color) {
        if !c.is_transparent() {
            self.ellipse(center, radius, None, Some(self.brush(c)));
        }
    }

    fn stroke_circle(&self, center: Point, radius: f32, width: f32, c: Color) {
        if !c.is_transparent() {
            self.ellipse(center, radius, Some(self.pen(width, c)), None);
        }
    }

    fn text(&self, pos: Point, anchor: Anchor, text: &str, font: Font, size: f32, c: Color) {
        if text.is_empty() || c.is_transparent() {
            return;
        }
        let base = self.fonts.baseline(font, pos, anchor, text, size);
        unsafe { SetTextColor(self.hdc, colorref(c)) };
        let mut x = base.x;
        for (face, range) in self.fonts.runs(font, text) {
            let run = &text[range];
            let glyphs = self.fonts.faces[face].font.layout(run, size);
            if glyphs.is_empty() {
                continue;
            }
            // glyph ids of the same font file GDI selects by name
            let ids: Vec<u16> = glyphs.iter().map(|g| g.glyph).collect();
            // advances in device pixels, rounded without drifting
            let mut dx = Vec::with_capacity(glyphs.len());
            let mut pen_x = x;
            let mut last = self.x(x);
            for g in &glyphs {
                pen_x += g.advance;
                let next = self.x(pen_x);
                dx.push(next - last);
                last = next;
            }
            unsafe {
                SelectObject(self.hdc, self.gdi_font(face, size) as HGDIOBJ);
                ExtTextOutW(
                    self.hdc,
                    self.x(x),
                    self.y(base.y),
                    ETO_GLYPH_INDEX,
                    std::ptr::null(),
                    ids.as_ptr(),
                    ids.len() as u32,
                    dx.as_ptr(),
                );
            }
            x = pen_x;
        }
    }

    fn text_width(&self, text: &str, font: Font, size: f32) -> f32 {
        self.fonts.width(font, text, size)
    }

    fn text_clipped(&self, clip: Rect, pos: Point, anchor: Anchor, text: &str, font: Font, size: f32, c: Color) {
        unsafe {
            SaveDC(self.hdc);
            IntersectClipRect(self.hdc, self.x(clip.min.x), self.y(clip.min.y), self.x(clip.max.x), self.y(clip.max.y));
        }
        self.text(pos, anchor, text, font, size, c);
        unsafe { RestoreDC(self.hdc, -1) };
    }
}
