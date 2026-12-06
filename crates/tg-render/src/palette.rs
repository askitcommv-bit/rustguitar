//! Score colours. The app derives a screen palette from its theme; printed
//! pages use [`Palette::print`] (black on white, no interactive marks).

use crate::canvas::Color;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub paper: Color,
    pub ink: Color,
    /// Tied (continued) tab numbers.
    pub faint: Color,
    /// Staff and tab lines.
    pub staff: Color,
    /// Notes of the second voice.
    pub voice2: Color,
    pub caret: Color,
    pub play: Color,
    pub play_bg: Color,
    pub select: Color,
    /// Noteheads (and tab numbers) of the notes a pitch edit will move.
    /// Transparent on paper, where nothing is being edited.
    pub moving: Color,
    /// Fill behind tab numbers that are sounding right now.
    pub sounding: Color,
    /// Measure numbers.
    pub number: Color,
    /// Lyrics.
    pub lyrics: Color,
}

impl Palette {
    /// Black ink on white paper, for print and PDF.
    pub fn print() -> Palette {
        Palette {
            paper: Color::WHITE,
            ink: Color::BLACK,
            faint: Color::gray(110),
            staff: Color::gray(90),
            voice2: Color::gray(70),
            caret: Color::TRANSPARENT,
            play: Color::TRANSPARENT,
            play_bg: Color::TRANSPARENT,
            select: Color::TRANSPARENT,
            moving: Color::TRANSPARENT,
            sounding: Color::TRANSPARENT,
            number: Color::gray(90),
            lyrics: Color::BLACK,
        }
    }
}
