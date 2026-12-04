//! General MIDI drum key -> staff position and notehead.
//!
//! MusicXML drum notes are `<unpitched>`: the staff position is given as a
//! display step/octave on a five-line percussion staff (read like treble
//! clef) and the sound by an `<instrument>` reference to the part's
//! per-key `<score-instrument>`. The layout below follows common drum-set
//! notation (and MuseScore's default drum set closely enough that its
//! import looks familiar): kick in the bottom space, snare on the third
//! space, toms stepping up from the floor, hi-hat and cymbals above the
//! staff with x noteheads. Every GM key gets its own instrument, so even
//! keys that share a position keep their exact sound.

/// (letter 0 = C, octave, notehead) for a GM drum key; `None` notehead =
/// normal.
pub(crate) fn display(key: u8) -> (u8, i32, Option<&'static str>) {
    const C: u8 = 0;
    const D: u8 = 1;
    const E: u8 = 2;
    const F: u8 = 3;
    const G: u8 = 4;
    const A: u8 = 5;
    const B: u8 = 6;
    let x = Some("x");
    match key {
        35 => (E, 4, None),             // acoustic bass drum
        36 => (F, 4, None),             // bass drum 1
        37 => (C, 5, x),                // side stick
        38 | 40 => (C, 5, None),        // snares
        39 => (B, 4, x),                // hand clap
        41 => (G, 4, None),             // low floor tom
        43 => (A, 4, None),             // high floor tom
        45 => (B, 4, None),             // low tom
        47 => (D, 5, None),             // low-mid tom
        48 => (E, 5, None),             // hi-mid tom
        50 => (F, 5, None),             // high tom
        42 => (G, 5, x),                // closed hi-hat
        44 => (D, 4, x),                // pedal hi-hat
        46 => (G, 5, Some("circle-x")), // open hi-hat
        49 | 55 => (A, 5, x),           // crash 1, splash
        51 | 59 => (F, 5, x),           // rides
        52 | 57 => (B, 5, x),           // china, crash 2
        53 => (F, 5, Some("diamond")),  // ride bell
        54 => (E, 5, x),                // tambourine
        56 => (E, 5, Some("triangle")), // cowbell
        _ => (C, 5, x),                 // other percussion
    }
}

/// Name of a drum sound for `<instrument-name>`.
pub(crate) fn name(key: u8) -> String {
    let n = tg_model::gm::drum_name(key);
    if n.is_empty() { format!("Percussion {key}") } else { n.to_string() }
}

#[cfg(test)]
mod tests {
    #[test]
    fn kit_positions() {
        assert_eq!(super::display(36), (3, 4, None));
        assert_eq!(super::display(42).2, Some("x"));
        assert_eq!(super::name(38), "Acoustic Snare");
        assert_eq!(super::name(5), "Percussion 5");
    }
}
