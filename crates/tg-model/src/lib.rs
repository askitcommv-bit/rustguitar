//! RustGuitar song model.
//!
//! A Rust re-implementation of the TuxGuitar (`app.tuxguitar.song`) data
//! model with a single exact time base (see [`time`]).

mod clip_codec;
pub mod drums;
pub mod edit;
pub mod effects;
pub mod gm;
pub mod lyrics;
pub mod repeats;
pub mod song;
pub mod time;
pub mod tuning;

pub use edit::{BeatRef, Clip, PasteMode, PasteOptions, PitchPlacement, Span};
pub use effects::*;
pub use song::*;
pub use time::*;

/// Velocity (dynamics) constants, same values as TuxGuitar.
pub mod velocity {
    pub const MIN: u8 = 15;
    pub const INCREMENT: u8 = 16;
    pub const PPP: u8 = MIN;
    pub const PP: u8 = MIN + INCREMENT;
    pub const P: u8 = MIN + INCREMENT * 2;
    pub const MP: u8 = MIN + INCREMENT * 3;
    pub const MF: u8 = MIN + INCREMENT * 4;
    pub const F: u8 = MIN + INCREMENT * 5;
    pub const FF: u8 = MIN + INCREMENT * 6;
    pub const FFF: u8 = MIN + INCREMENT * 7;
    pub const DEFAULT: u8 = F;

    pub const NAMES: [(&str, u8); 8] = [("ppp", PPP), ("pp", PP), ("p", P), ("mp", MP), ("mf", MF), ("f", F), ("ff", FF), ("fff", FFF)];

    pub fn name(v: u8) -> &'static str {
        let mut best = "f";
        let mut diff = u8::MAX;
        for (n, x) in NAMES {
            if x.abs_diff(v) < diff {
                diff = x.abs_diff(v);
                best = n;
            }
        }
        best
    }
}
