//! Draws the RustGuitar app icon from one geometry description and writes:
//!
//! * `assets/icon/icon.svg` – the vector version (for design tools and the README),
//! * `assets/icon/icon-<size>.png` – raster sizes,
//! * `assets/icon/icon.ico` – the Windows icon linked into the exe (16–256 px),
//! * `assets/icon/icon-128.rgba` – raw 128×128 RGBA for the window/taskbar icon,
//!   so the app needs no image decoder at startup.
//!
//! Run with `cargo run -p make-icon` after changing the design. The geometry lives in a
//! 256×256 design space: a charcoal rounded square, three tab lines, and a coral guitar pick
//! that the lines pass behind (with a small gap). Sizes below 48 px drop the lines and
//! enlarge the pick, so the icon still reads as a pick at 16 px.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use tiny_skia::{Color, FillRule, GradientStop, LineCap, LinearGradient, Paint, PathBuilder, Pixmap, Point, SpreadMode, Stroke, Transform};

const DESIGN: f32 = 256.0;
const RADIUS: f32 = 56.0;
const BG_TOP: (u8, u8, u8) = (0x27, 0x29, 0x2F);
const BG_BOTTOM: (u8, u8, u8) = (0x17, 0x18, 0x1C);
const LINE: (u8, u8, u8) = (0x4C, 0x4F, 0x5A);
const CORAL: (u8, u8, u8) = (0xFF, 0x6B, 0x57);
const LINE_W: f32 = 9.0;
const GAP_W: f32 = 14.0;
const LINES_Y: [f32; 3] = [84.0, 128.0, 172.0];
const LINES_X: (f32, f32) = (34.0, 222.0);

/// Guitar pick outline (cubic segments), centered on x = 128.
fn pick_segments() -> (Point, [[Point; 3]; 5]) {
    let p = |x: f32, y: f32| Point::from_xy(x, y - 4.0);
    (
        p(128.0, 62.0),
        [
            [p(170.0, 62.0), p(200.0, 68.0), p(198.0, 96.0)],
            [p(196.0, 128.0), p(164.0, 170.0), p(141.0, 195.0)],
            // rounded tip
            [p(134.0, 203.0), p(122.0, 203.0), p(115.0, 195.0)],
            [p(92.0, 170.0), p(60.0, 128.0), p(58.0, 96.0)],
            [p(56.0, 68.0), p(86.0, 62.0), p(128.0, 62.0)],
        ],
    )
}

fn pick_path(scale_about_center: f32) -> tiny_skia::Path {
    let (start, segs) = pick_segments();
    let c = Point::from_xy(128.0, 128.0);
    let t = |p: Point| Point::from_xy(c.x + (p.x - c.x) * scale_about_center, c.y + (p.y - c.y) * scale_about_center);
    let mut pb = PathBuilder::new();
    let s = t(start);
    pb.move_to(s.x, s.y);
    for [a, b, e] in segs {
        let (a, b, e) = (t(a), t(b), t(e));
        pb.cubic_to(a.x, a.y, b.x, b.y, e.x, e.y);
    }
    pb.close();
    pb.finish().expect("pick path")
}

fn background_path() -> tiny_skia::Path {
    let (r, s, k) = (RADIUS, DESIGN, RADIUS * 0.4477); // k: circle-ish corner handle
    let mut pb = PathBuilder::new();
    pb.move_to(r, 0.0);
    pb.line_to(s - r, 0.0);
    pb.cubic_to(s - k, 0.0, s, k, s, r);
    pb.line_to(s, s - r);
    pb.cubic_to(s, s - k, s - k, s, s - r, s);
    pb.line_to(r, s);
    pb.cubic_to(k, s, 0.0, s - k, 0.0, s - r);
    pb.line_to(0.0, r);
    pb.cubic_to(0.0, k, k, 0.0, r, 0.0);
    pb.close();
    pb.finish().expect("background path")
}

fn lines_path() -> tiny_skia::Path {
    let mut pb = PathBuilder::new();
    for y in LINES_Y {
        pb.move_to(LINES_X.0, y);
        pb.line_to(LINES_X.1, y);
    }
    pb.finish().expect("lines path")
}

fn rgb((r, g, b): (u8, u8, u8)) -> Color {
    Color::from_rgba8(r, g, b, 255)
}

fn solid(c: (u8, u8, u8)) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(rgb(c));
    p.anti_alias = true;
    p
}

fn background_paint() -> Paint<'static> {
    let shader = LinearGradient::new(
        Point::from_xy(0.0, 0.0),
        Point::from_xy(0.0, DESIGN),
        vec![GradientStop::new(0.0, rgb(BG_TOP)), GradientStop::new(1.0, rgb(BG_BOTTOM))],
        SpreadMode::Pad,
        Transform::identity(),
    )
    .expect("gradient");
    Paint { shader, anti_alias: true, ..Paint::default() }
}

fn line_stroke(width: f32) -> Stroke {
    Stroke { width, line_cap: LineCap::Round, ..Stroke::default() }
}

/// Render the icon at `size` px.
fn render(size: u32) -> Pixmap {
    let mut pm = Pixmap::new(size, size).expect("pixmap");
    let t = Transform::from_scale(size as f32 / DESIGN, size as f32 / DESIGN);
    pm.fill_path(&background_path(), &background_paint(), FillRule::Winding, t, None);
    if size >= 48 {
        let pick = pick_path(1.0);
        pm.stroke_path(&lines_path(), &solid(LINE), &line_stroke(LINE_W), t, None);
        // a gap between the lines and the pick, in the background gradient
        pm.stroke_path(&pick, &background_paint(), &Stroke { width: GAP_W, ..Stroke::default() }, t, None);
        pm.fill_path(&pick, &solid(CORAL), FillRule::Winding, t, None);
    } else {
        pm.fill_path(&pick_path(1.18), &solid(CORAL), FillRule::Winding, t, None);
    }
    pm
}

/// Straight (non-premultiplied) RGBA bytes.
fn rgba(pm: &Pixmap) -> Vec<u8> {
    pm.pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect()
}

fn hex((r, g, b): (u8, u8, u8)) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn svg_path_data(path: &tiny_skia::Path) -> String {
    let mut d = String::new();
    for seg in path.segments() {
        match seg {
            tiny_skia::PathSegment::MoveTo(p) => write!(d, "M{} {} ", p.x, p.y),
            tiny_skia::PathSegment::LineTo(p) => write!(d, "L{} {} ", p.x, p.y),
            tiny_skia::PathSegment::QuadTo(a, p) => write!(d, "Q{} {} {} {} ", a.x, a.y, p.x, p.y),
            tiny_skia::PathSegment::CubicTo(a, b, p) => write!(d, "C{} {} {} {} {} {} ", a.x, a.y, b.x, b.y, p.x, p.y),
            tiny_skia::PathSegment::Close => write!(d, "Z "),
        }
        .expect("write to string");
    }
    d.trim_end().to_string()
}

fn svg() -> String {
    let (bg, pick, lines) = (svg_path_data(&background_path()), svg_path_data(&pick_path(1.0)), svg_path_data(&lines_path()));
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 256 256">
  <!-- Generated by tools/make-icon (cargo run -p make-icon); edit the geometry there. -->
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="0" y2="256" gradientUnits="userSpaceOnUse">
      <stop offset="0" stop-color="{top}"/>
      <stop offset="1" stop-color="{bottom}"/>
    </linearGradient>
  </defs>
  <path d="{bg}" fill="url(#bg)"/>
  <path d="{lines}" stroke="{line}" stroke-width="{lw}" stroke-linecap="round" fill="none"/>
  <path d="{pick}" stroke="url(#bg)" stroke-width="{gw}" fill="none"/>
  <path d="{pick}" fill="{coral}"/>
</svg>
"##,
        top = hex(BG_TOP),
        bottom = hex(BG_BOTTOM),
        line = hex(LINE),
        coral = hex(CORAL),
        lw = LINE_W,
        gw = GAP_W,
    )
}

fn main() -> std::io::Result<()> {
    let out: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icon");
    std::fs::create_dir_all(&out)?;
    std::fs::write(out.join("icon.svg"), svg())?;

    for size in [16, 24, 32, 48, 64, 128, 256, 512] {
        render(size).save_png(out.join(format!("icon-{size}.png"))).map_err(std::io::Error::other)?;
    }

    let mut dir = ico::IconDir::new(ico::ResourceType::Icon);
    for size in [16, 20, 24, 32, 40, 48, 64, 128, 256] {
        let image = ico::IconImage::from_rgba_data(size, size, rgba(&render(size)));
        dir.add_entry(ico::IconDirEntry::encode(&image)?);
    }
    dir.write(std::fs::File::create(out.join("icon.ico"))?)?;

    std::fs::write(out.join("icon-128.rgba"), rgba(&render(128)))?;
    println!("wrote {}", out.canonicalize()?.display());
    Ok(())
}
