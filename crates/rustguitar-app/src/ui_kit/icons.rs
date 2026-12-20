//! Vector icons drawn with the painter on a 16×16 design grid, so they stay
//! crisp at any size and take the theme's colours (no icon font needed).

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Play,
    Pause,
    Stop,
    ToStart,
    PrevBar,
    NextBar,
    Metronome,
    CountIn,
    Loop,
    Undo,
    Redo,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Menu,
    Notation,
    Tab,
    Tracks,
    /// The score on one line: two bars in a row, continuing to the right.
    OneLine,
    Fretboard,
    /// Piano keyboard (the instrument panel's keys view).
    Keys,
    /// Consolidated workspace panels layout icon (left sidebar + bottom dock).
    Panels,
    Sun,
    Moon,
    Plus,
    Minus,
    Alert,
    StrumUp,
    StrumDown,
    Speaker,
    SpeakerMuted,
    Pick,
    Heart,
    /// Speed trainer: rising steps with an arrow.
    Trainer,
}

/// Paint `icon` into `rect` (square works best) with `color`.
pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let s = rect.width().min(rect.height()) / 16.0;
    let o = rect.center() - vec2(8.0, 8.0) * s;
    let p = |x: f32, y: f32| -> Pos2 { o + vec2(x, y) * s };
    let w = (1.5 * s).max(1.2);
    let st = Stroke::new(w, color);
    let line = |pts: &[(f32, f32)]| {
        painter.add(Shape::line(pts.iter().map(|&(x, y)| p(x, y)).collect(), st));
    };
    let fill = |pts: &[(f32, f32)]| {
        painter.add(Shape::convex_polygon(pts.iter().map(|&(x, y)| p(x, y)).collect(), color, Stroke::NONE));
    };
    let rrect = |x0: f32, y0: f32, x1: f32, y1: f32, r: f32| {
        painter.rect_filled(Rect::from_min_max(p(x0, y0), p(x1, y1)), r * s, color);
    };
    match icon {
        Icon::Play => fill(&[(4.5, 2.5), (13.5, 8.0), (4.5, 13.5)]),
        Icon::Pause => {
            rrect(4.0, 3.0, 6.8, 13.0, 1.0);
            rrect(9.2, 3.0, 12.0, 13.0, 1.0);
        }
        Icon::Stop => rrect(3.5, 3.5, 12.5, 12.5, 1.5),
        Icon::ToStart => {
            rrect(3.0, 3.5, 4.8, 12.5, 0.6);
            fill(&[(13.0, 3.5), (13.0, 12.5), (5.5, 8.0)]);
        }
        Icon::PrevBar => {
            fill(&[(8.0, 3.5), (8.0, 12.5), (1.5, 8.0)]);
            fill(&[(14.5, 3.5), (14.5, 12.5), (8.0, 8.0)]);
        }
        Icon::NextBar => {
            fill(&[(1.5, 3.5), (1.5, 12.5), (8.0, 8.0)]);
            fill(&[(8.0, 3.5), (8.0, 12.5), (14.5, 8.0)]);
        }
        Icon::Metronome => {
            line(&[(5.5, 2.5), (10.5, 2.5), (13.0, 13.5), (3.0, 13.5), (5.5, 2.5)]);
            line(&[(8.0, 11.0), (11.5, 4.0)]);
            line(&[(4.0, 10.0), (12.0, 10.0)]);
        }
        Icon::CountIn => {
            for (i, h) in [3.0f32, 5.0, 7.0, 9.0].iter().enumerate() {
                let x = 2.5 + i as f32 * 3.2;
                rrect(x, 13.0 - h, x + 2.0, 13.0, 0.6);
            }
        }
        Icon::Loop => {
            line(&[(3.0, 9.5), (3.0, 6.0), (4.5, 4.5), (12.0, 4.5)]);
            fill(&[(11.0, 2.0), (14.0, 4.5), (11.0, 7.0)]);
            line(&[(13.0, 6.5), (13.0, 10.0), (11.5, 11.5), (4.0, 11.5)]);
            fill(&[(5.0, 9.0), (2.0, 11.5), (5.0, 14.0)]);
        }
        Icon::Undo => {
            line(&[(4.0, 6.5), (10.0, 6.5), (13.0, 9.5), (10.0, 12.5), (6.0, 12.5)]);
            fill(&[(1.8, 6.5), (5.5, 3.5), (5.5, 9.5)]);
        }
        Icon::Redo => {
            line(&[(12.0, 6.5), (6.0, 6.5), (3.0, 9.5), (6.0, 12.5), (10.0, 12.5)]);
            fill(&[(14.2, 6.5), (10.5, 3.5), (10.5, 9.5)]);
        }
        Icon::Menu => {
            for y in [4.0, 8.0, 12.0] {
                line(&[(2.5, y), (13.5, y)]);
            }
        }
        Icon::Notation => {
            painter.add(Shape::ellipse_filled(p(5.5, 12.0), vec2(2.8, 2.0) * s, color));
            line(&[(8.0, 12.0), (8.0, 2.5), (12.5, 4.5)]);
        }
        Icon::Tab => {
            for y in [3.5, 6.5, 9.5, 12.5] {
                line(&[(1.5, y), (14.5, y)]);
            }
            rrect(6.0, 5.0, 10.0, 11.0, 1.0);
        }
        Icon::Tracks => {
            for (i, y) in [2.5f32, 6.5, 10.5].iter().enumerate() {
                rrect(2.0, *y, 14.0 - i as f32 * 3.0, y + 2.6, 1.0);
            }
        }
        Icon::OneLine => {
            rrect(1.0, 4.5, 4.2, 11.5, 1.0);
            rrect(5.6, 4.5, 8.8, 11.5, 1.0);
            line(&[(11.0, 4.5), (14.5, 8.0), (11.0, 11.5)]);
        }
        Icon::Fretboard => {
            line(&[(1.5, 4.0), (14.5, 4.0)]);
            line(&[(1.5, 8.0), (14.5, 8.0)]);
            line(&[(1.5, 12.0), (14.5, 12.0)]);
            for x in [5.0, 9.5, 14.0] {
                line(&[(x, 3.0), (x, 13.0)]);
            }
            line(&[(1.5, 2.5), (1.5, 13.5)]);
        }
        Icon::Keys => {
            line(&[(1.5, 3.0), (14.5, 3.0), (14.5, 13.0), (1.5, 13.0), (1.5, 3.0)]);
            for x in [4.75, 8.0, 11.25] {
                line(&[(x, 9.0), (x, 13.0)]);
            }
            for x in [4.75, 11.25] {
                rrect(x - 1.2, 3.0, x + 1.2, 9.0, 0.3);
            }
            rrect(6.8, 3.0, 9.2, 9.0, 0.3);
        }
        Icon::Panels => {
            line(&[(2.0, 2.5), (14.0, 2.5), (14.0, 13.5), (2.0, 13.5), (2.0, 2.5)]);
            line(&[(6.0, 2.5), (6.0, 13.5)]);
            line(&[(6.0, 9.5), (14.0, 9.5)]);
        }
        Icon::Sun => {
            painter.circle_filled(p(8.0, 8.0), 3.0 * s, color);
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::FRAC_PI_4;
                let (dx, dy) = (a.cos(), a.sin());
                line(&[(8.0 + dx * 5.0, 8.0 + dy * 5.0), (8.0 + dx * 6.8, 8.0 + dy * 6.8)]);
            }
        }
        Icon::Moon => {
            // Crescent outline: the outer circle's arc outside the "bite"
            // circle, then the bite's arc inside the outer circle, back.
            let (outer, ro) = (pos2(8.0, 8.0), 6.0);
            let (bite, rb) = (pos2(11.0, 5.5), 5.0);
            let ring = |c: Pos2, r: f32, keep: &dyn Fn(Pos2) -> bool| -> Vec<Pos2> {
                // start opposite the kept side so the arc comes out in one piece
                let start = (0..72).find(|&k| !keep(on(c, r, k))).unwrap_or(0);
                (start..start + 72).map(|k| on(c, r, k % 72)).filter(|&q| keep(q)).collect()
            };
            let mut pts = ring(outer, ro, &|q| q.distance(bite) > rb);
            let mut inner = ring(bite, rb, &|q| q.distance(outer) < ro);
            if let (Some(&end), Some(&a), Some(&b)) = (pts.last(), inner.first(), inner.last())
                && a.distance(end) > b.distance(end)
            {
                inner.reverse();
            }
            pts.extend(inner);
            painter.add(Shape::closed_line(pts.into_iter().map(|q| p(q.x, q.y)).collect(), st));
        }
        Icon::Plus => {
            line(&[(8.0, 3.0), (8.0, 13.0)]);
            line(&[(3.0, 8.0), (13.0, 8.0)]);
        }
        Icon::Minus => line(&[(3.0, 8.0), (13.0, 8.0)]),
        Icon::Alert => {
            painter.circle_stroke(p(8.0, 8.0), 6.5 * s, st);
            line(&[(8.0, 4.5), (8.0, 9.0)]);
            painter.circle_filled(p(8.0, 11.5), 1.0 * s, color);
        }
        Icon::StrumUp => {
            line(&[(8.0, 14.0), (8.0, 3.0)]);
            line(&[(4.0, 7.0), (8.0, 3.0), (12.0, 7.0)]);
        }
        Icon::StrumDown => {
            line(&[(8.0, 2.0), (8.0, 13.0)]);
            line(&[(4.0, 9.0), (8.0, 13.0), (12.0, 9.0)]);
        }
        Icon::Speaker => {
            fill(&[(2.0, 6.0), (5.0, 6.0), (9.0, 2.5), (9.0, 13.5), (5.0, 10.0), (2.0, 10.0)]);
            painter.add(Shape::line(arc(p(9.0, 8.0), 3.5 * s, -0.9, 0.9), st));
            painter.add(Shape::line(arc(p(9.0, 8.0), 6.0 * s, -0.9, 0.9), st));
        }
        Icon::SpeakerMuted => {
            fill(&[(2.0, 6.0), (5.0, 6.0), (9.0, 2.5), (9.0, 13.5), (5.0, 10.0), (2.0, 10.0)]);
            line(&[(11.0, 5.5), (15.0, 10.5)]);
            line(&[(15.0, 5.5), (11.0, 10.5)]);
        }
        Icon::Trainer => {
            line(&[(1.5, 13.5), (5.0, 13.5), (5.0, 10.0), (8.5, 10.0), (8.5, 6.5), (12.0, 6.5)]);
            line(&[(9.5, 3.0), (14.0, 3.0), (14.0, 7.5)]);
            line(&[(14.0, 3.0), (9.0, 8.0)]);
        }
        Icon::Pick => {
            // rounded guitar pick, point down
            let pts: Vec<Pos2> = (0..=32)
                .map(|i| {
                    let a = std::f32::consts::PI * (1.0 + i as f32 / 32.0);
                    p(8.0 + 6.0 * a.cos(), 6.5 + 4.5 * a.sin())
                })
                .chain([p(13.9, 7.2), p(8.0, 14.5), p(2.1, 7.2)])
                .collect();
            painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        Icon::Heart => {
            // two round lobes on a square turned 45°
            let d = 5.6;
            let cy = 8.0 + 0.1035 * d;
            let r = d * std::f32::consts::FRAC_1_SQRT_2 * s;
            painter.circle_filled(p(8.0 - d / 2.0, cy - d / 2.0), r, color);
            painter.circle_filled(p(8.0 + d / 2.0, cy - d / 2.0), r, color);
            fill(&[(8.0, cy - d), (8.0 + d, cy), (8.0, cy + d), (8.0 - d, cy)]);
        }
    }
}

/// Point `k` of 72 around a circle (design-grid coordinates).
fn on(c: Pos2, r: f32, k: usize) -> Pos2 {
    let a = k as f32 / 72.0 * std::f32::consts::TAU;
    pos2(c.x + r * a.cos(), c.y + r * a.sin())
}

fn arc(c: Pos2, r: f32, a0: f32, a1: f32) -> Vec<Pos2> {
    (0..=12).map(|i| a0 + (a1 - a0) * i as f32 / 12.0).map(|a| pos2(c.x + r * a.cos(), c.y + r * a.sin())).collect()
}
