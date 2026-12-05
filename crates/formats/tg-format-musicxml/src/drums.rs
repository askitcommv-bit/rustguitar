//! General MIDI drum key -> staff position and notehead.
//!
//! MusicXML drum notes are `<unpitched>`: the staff position is given as a
//! display step/octave on a five-line percussion staff (read like treble
//! clef) and the sound by an `<instrument>` reference to the part's
//! per-key `<score-instrument>`. Positions and noteheads come from the
//! app-wide kit table ([`tg_model::drums`]), the same one the drum staff
//! and drum entry use, which follows standard drum-set notation and
//! MuseScore's default drum set. Every GM key gets its own instrument, so
//! even keys that share a position keep their exact sound.

use tg_model::drums;

/// (letter 0 = C, octave, notehead) for a GM drum key; `None` notehead =
/// normal.
pub(crate) fn display(key: u8) -> (u8, i32, Option<&'static str>) {
    let p = drums::piece(key);
    // staff_pitch is always a natural note (tested in tg-model)
    const LETTER: [u8; 12] = [0, 0, 1, 1, 2, 3, 3, 4, 4, 5, 5, 6];
    let letter = LETTER[p.staff_pitch.rem_euclid(12) as usize];
    let octave = p.staff_pitch.div_euclid(12) - 1;
    (letter, octave, p.notehead.musicxml())
}

/// Name of a drum sound for `<instrument-name>`.
pub(crate) fn name(key: u8) -> String {
    drums::name(key)
}

#[cfg(test)]
mod tests {
    #[test]
    fn kit_positions() {
        assert_eq!(super::display(36), (3, 4, None));
        assert_eq!(super::display(38), (0, 5, None));
        assert_eq!(super::display(42), (4, 5, Some("x")));
        assert_eq!(super::display(46).2, Some("circle-x"));
        assert_eq!(super::name(38), "Acoustic Snare");
        assert_eq!(super::name(5), "Percussion 5");
    }
}
