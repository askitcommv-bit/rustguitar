//! The drum kit: how each General MIDI drum sound is written and entered.
//!
//! One table serves everything that deals with drums, so they always agree:
//! the drum staff (position and notehead), drum entry (pads, keys, clicks
//! on the staff, MIDI pads) and the MusicXML exporter and importer.
//!
//! Notes on a drum track store the GM key in [`crate::Note::fret`]; the
//! string only keeps notes of one beat apart ([`preferred_string`]).
//!
//! The staff layout is standard drum-set notation (Weinberg / PAS, which
//! Guitar Pro and MuseScore follow): feet below the staff (kick in the
//! bottom space, pedal hi-hat under it), snare on the third space, toms
//! stepping up from the floor tom, hi-hat and cymbals on and above the top
//! line with x noteheads. Positions are given as the natural pitch a treble
//! clef would put there, so a drum staff is drawn like a treble staff.

/// Notehead shape on the drum staff.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notehead {
    Normal,
    /// Cymbals and closed hi-hat.
    X,
    /// Open hi-hat.
    CircleX,
    /// Ride bell.
    Diamond,
    /// Cowbell.
    Triangle,
}

impl Notehead {
    /// MusicXML `<notehead>` value (`None` = normal).
    pub fn musicxml(self) -> Option<&'static str> {
        match self {
            Notehead::Normal => None,
            Notehead::X => Some("x"),
            Notehead::CircleX => Some("circle-x"),
            Notehead::Diamond => Some("diamond"),
            Notehead::Triangle => Some("triangle"),
        }
    }

    pub fn from_musicxml(s: &str) -> Notehead {
        match s {
            "x" | "cross" => Notehead::X,
            "circle-x" | "circled" => Notehead::CircleX,
            "diamond" => Notehead::Diamond,
            "triangle" | "inverted triangle" => Notehead::Triangle,
            _ => Notehead::Normal,
        }
    }
}

/// Where a kit piece sits on the pad panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Cymbals,
    HiHat,
    Drums,
    Feet,
    Percussion,
}

/// How one GM drum sound is written and entered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    pub key: u8,
    /// Short pad label ("Kick", "Snare", "HH closed").
    pub short: &'static str,
    /// Staff position as a natural MIDI pitch on a treble-read staff
    /// (F4 = bottom space, C5 = third space, G5 = above the top line).
    pub staff_pitch: i32,
    pub notehead: Notehead,
    pub group: Group,
    /// Entry key while a drum track has the caret (upper case).
    pub shortcut: Option<char>,
}

const D4: i32 = 62;
const E4: i32 = 64;
const F4: i32 = 65;
const G4: i32 = 67;
const A4: i32 = 69;
const B4: i32 = 71;
const C5: i32 = 72;
const D5: i32 = 74;
const E5: i32 = 76;
const F5: i32 = 77;
const G5: i32 = 79;
const A5: i32 = 81;
const B5: i32 = 83;

const fn p(key: u8, short: &'static str, staff_pitch: i32, notehead: Notehead, group: Group, shortcut: Option<char>) -> Piece {
    Piece { key, short, staff_pitch, notehead, group, shortcut }
}

use Group::*;
use Notehead::*;

/// The standard kit, in pad-panel order within each group. Every sound a
/// drummer writes daily is here with a fixed position; [`piece`] covers the
/// rest of the GM range.
pub const KIT: &[Piece] = &[
    p(49, "Crash", A5, X, Cymbals, Some('C')),
    p(57, "Crash 2", B5, X, Cymbals, None),
    p(55, "Splash", B5, Diamond, Cymbals, Some('E')),
    p(52, "China", B5, X, Cymbals, Some('Q')),
    p(51, "Ride", F5, X, Cymbals, Some('R')),
    p(59, "Ride 2", F5, X, Cymbals, None),
    p(53, "Ride bell", F5, Diamond, Cymbals, Some('B')),
    p(42, "HH closed", G5, X, HiHat, Some('H')),
    p(46, "HH open", G5, CircleX, HiHat, Some('O')),
    p(44, "HH pedal", D4, X, Feet, Some('F')),
    p(50, "High tom", F5, Normal, Drums, Some('T')),
    p(48, "Hi-mid tom", E5, Normal, Drums, Some('Y')),
    p(47, "Low-mid tom", D5, Normal, Drums, Some('U')),
    p(45, "Low tom", B4, Normal, Drums, Some('J')),
    p(43, "Floor tom", A4, Normal, Drums, Some('M')),
    p(41, "Low floor tom", G4, Normal, Drums, None),
    p(38, "Snare", C5, Normal, Drums, Some('S')),
    p(40, "Snare 2", C5, Normal, Drums, None),
    p(37, "Side stick", C5, X, Drums, Some('D')),
    p(36, "Kick", F4, Normal, Feet, Some('K')),
    p(35, "Kick 2", E4, Normal, Feet, None),
    p(39, "Clap", B4, X, Percussion, None),
    p(54, "Tambourine", E5, X, Percussion, None),
    p(56, "Cowbell", E5, Triangle, Percussion, None),
];

/// How `key` is written and entered. Keys outside [`KIT`] (Latin
/// percussion, effects) are x noteheads on the third space, the usual
/// "other percussion" spot, so they still read and play.
pub fn piece(key: u8) -> Piece {
    KIT.iter().copied().find(|p| p.key == key).unwrap_or(Piece {
        key,
        short: "",
        staff_pitch: C5,
        notehead: X,
        group: Percussion,
        shortcut: None,
    })
}

/// Full GM name of a drum sound ("Acoustic Snare"), or "Percussion 70"
/// style for keys GM leaves unnamed.
pub fn name(key: u8) -> String {
    let n = crate::gm::drum_name(key);
    if n.is_empty() { format!("Percussion {key}") } else { n.to_string() }
}

/// Short label for pads and hints: the kit name, else the GM name.
pub fn label(key: u8) -> String {
    let p = piece(key);
    if p.short.is_empty() { name(key) } else { p.short.to_string() }
}

/// The kit piece entered by `ch` (case-insensitive) on a drum track.
pub fn from_shortcut(ch: char) -> Option<u8> {
    let ch = ch.to_ascii_uppercase();
    KIT.iter().find(|p| p.shortcut == Some(ch)).map(|p| p.key)
}

/// Natural pitch of a diatonic step on a treble-read staff.
/// Step 0 is the bottom line (E4); each step is one letter up.
pub fn pitch_on_step(step: i32) -> i32 {
    // Semitone offset from E within the octave: E F G A B C D.
    const FROM_E: [i32; 7] = [0, 1, 3, 5, 7, 8, 10];
    let oct = step.div_euclid(7);
    let i = step.rem_euclid(7) as usize;
    64 + oct * 12 + FROM_E[i]
}

/// The kit piece a click at `staff_pitch` (natural pitch of a line or
/// space, treble-read) enters: the piece most often written there (ride
/// rather than high tom on the top line, snare rather than side stick on
/// the third space). `None` where nothing is written.
pub fn key_at(staff_pitch: i32) -> Option<u8> {
    const PREFERRED: &[u8] = &[36, 44, 41, 43, 45, 38, 47, 48, 51, 50, 42, 49, 57, 35];
    PREFERRED.iter().copied().find(|&k| piece(k).staff_pitch == staff_pitch)
}

/// Every staff pitch something in [`KIT`] is written at, low to high.
pub fn staff_pitches() -> Vec<i32> {
    let mut v: Vec<i32> = KIT.iter().map(|p| p.staff_pitch).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// String a drum note goes on by default (TuxGuitar's `TGDrumMap`), so a
/// beat's kick, snare, hi-hat and cymbal land on different strings. 1-based.
pub fn preferred_string(key: u8) -> u8 {
    match key {
        35 | 36 => 6,
        41 | 43 | 45 => 5,
        37 | 38 | 40 | 47 => 4,
        48 | 50 => 3,
        42 | 44 | 46 | 51 | 53 | 59 => 2,
        _ => 1,
    }
}

/// The string to put a new `key` on when `used` strings (1-based) of a
/// beat already hold notes and the track has `strings` strings: its
/// preferred string when free, else the nearest free one. `None` when the
/// beat is full.
pub fn free_string(key: u8, strings: u8, used: &[u8]) -> Option<u8> {
    let want = preferred_string(key).clamp(1, strings.max(1));
    (0..strings).flat_map(|d| [want.checked_sub(d), want.checked_add(d)]).flatten().find(|s| (1..=strings).contains(s) && !used.contains(s))
}

/// Whether the piece is played with a foot (stems down in two-voice parts).
pub fn is_foot(key: u8) -> bool {
    piece(key).group == Feet
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_positions() {
        assert_eq!(piece(36).staff_pitch, F4);
        assert_eq!(piece(38).staff_pitch, C5);
        assert_eq!(piece(42).notehead, X);
        assert_eq!(piece(46).notehead, CircleX);
        assert_eq!(piece(44).staff_pitch, D4);
        assert_eq!(piece(70).notehead, X);
    }

    #[test]
    fn staff_click_prefers_main_piece() {
        assert_eq!(pitch_on_step(0), 64);
        assert_eq!(pitch_on_step(1), F4);
        assert_eq!(key_at(pitch_on_step(1)), Some(36));
        assert_eq!(key_at(C5), Some(38));
        assert_eq!(key_at(F5), Some(51));
        assert_eq!(key_at(E5), Some(48));
        assert_eq!(key_at(G5), Some(42));
        assert_eq!(key_at(F4), Some(36));
        assert_eq!(key_at(60), None);
    }

    #[test]
    fn every_staff_pitch_is_natural() {
        for p in KIT {
            assert!(!matches!(p.staff_pitch % 12, 1 | 3 | 6 | 8 | 10), "{}", p.short);
        }
    }

    #[test]
    fn shortcuts_are_unique_and_skip_accent_and_ghost() {
        let mut seen = Vec::new();
        for c in KIT.iter().filter_map(|p| p.shortcut) {
            assert!(!seen.contains(&c), "{c} twice");
            assert!(c != 'A' && c != 'G' && c != 'L', "{c} is kept for accent, ghost, tie");
            seen.push(c);
        }
        assert_eq!(from_shortcut('k'), Some(36));
    }

    #[test]
    fn free_string_falls_back_to_nearest() {
        assert_eq!(free_string(36, 6, &[]), Some(6));
        assert_eq!(free_string(36, 6, &[6]), Some(5));
        assert_eq!(free_string(38, 6, &[4, 3, 5]), Some(2));
        assert_eq!(free_string(38, 2, &[1, 2]), None);
    }

    #[test]
    fn names() {
        assert_eq!(name(38), "Acoustic Snare");
        assert_eq!(name(5), "Percussion 5");
        assert_eq!(label(36), "Kick");
    }
}
