//! Power Tab 1.7 (`.ptb`, file version `ptab-4`) reader.
//!
//! Ported from TuxGuitar's `TuxGuitar-ptb` (LGPL). The binary layout follows
//! that reader; two things are done on purpose differently:
//!
//! * Time starts at tick 0. TuxGuitar's first beat sat a quarter-note in,
//!   because its songs started at `QUARTER_TIME`. This model starts at 0.
//! * A bar's time signature is written onto the measure. The Java parser
//!   only used it to time the beats, so a 3/4 or 6/8 file stayed 4/4.

mod convert;
mod read;

use tg_model::Song;

pub use read::PtbError;

/// `ptab` followed by little-endian version 4.
pub fn is_ptb(bytes: &[u8]) -> bool {
    bytes.len() >= 6 && &bytes[..4] == b"ptab" && u16::from_le_bytes([bytes[4], bytes[5]]) == 4
}

/// Read a Power Tab 1.7 file. Malformed or truncated input is an error;
/// nothing here panics on a short buffer.
pub fn read(bytes: &[u8]) -> Result<Song, PtbError> {
    if !is_ptb(bytes) {
        return Err(PtbError::NotPtb);
    }
    let file = read::parse(&bytes[6..])?;
    Ok(convert::to_song(file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_model::*;

    #[test]
    fn quarter_note_on_the_first_string() {
        let song = read(&sample()).unwrap();
        assert_eq!(song.tracks.len(), 1);
        assert_eq!(song.tracks[0].name, "Guitar");
        assert_eq!(song.headers[0].time_signature, TimeSignature::new(4, NoteValue::Quarter));
        let note = song.tracks[0].measures[0].beats.iter().flat_map(|b| b.notes()).next().unwrap();
        assert_eq!((note.string, note.fret), (1, 3));
    }

    #[test]
    fn truncated_file_is_an_error() {
        assert!(read(b"ptab\x04\x00").is_err());
        assert!(!is_ptb(b"ptab\x03\x00"));
    }

    /// One guitar, one 4/4 bar, one quarter note on string 1 fret 3.
    /// The bytes follow `PTInputStream` field for field.
    fn sample() -> Vec<u8> {
        let mut w = Vec::new();
        w.extend_from_slice(b"ptab");
        w.extend_from_slice(&4u16.to_le_bytes());
        // classification 0, then the skipped byte
        w.push(0);
        w.push(0);
        string(&mut w, ""); // name
        string(&mut w, ""); // artist
        w.push(1); // release type: album + live flag
        string(&mut w, "");
        w.push(0); // not live
        w.push(1); // author flag set: author and lyricist are absent
        for _ in 0..7 {
            string(&mut w, "");
        }
        // guitar score
        items(&mut w, 1);
        track_info(&mut w);
        items(&mut w, 0); // chords
        items(&mut w, 0); // floating text
        items(&mut w, 1);
        guitar_in(&mut w);
        items(&mut w, 0); // tempo
        items(&mut w, 0); // dynamics
        items(&mut w, 0); // section symbols
        items(&mut w, 1);
        section(&mut w);
        // bass score, empty
        for _ in 0..8 {
            items(&mut w, 0);
        }
        w
    }

    fn items(w: &mut Vec<u8>, n: u16) {
        w.extend_from_slice(&n.to_le_bytes());
        if n != 0 {
            w.extend_from_slice(&0u16.to_le_bytes());
        }
    }

    fn string(w: &mut Vec<u8>, s: &str) {
        w.push(s.len() as u8);
        w.extend_from_slice(s.as_bytes());
    }

    fn track_info(w: &mut Vec<u8>) {
        w.push(0); // number, so a guitar-in mask of 1 selects it
        string(w, "Guitar");
        w.push(25); // acoustic guitar
        w.push(127);
        w.push(64);
        w.extend_from_slice(&[0, 0, 0, 0]); // reverb, chorus, tremolo, phaser
        w.push(0); // capo
        string(w, "");
        w.push(0); // notation offset
        w.push(6);
        for midi in [64, 59, 55, 50, 45, 40] {
            w.push(midi);
        }
    }

    fn guitar_in(w: &mut Vec<u8>) {
        w.extend_from_slice(&0u16.to_le_bytes()); // section
        w.push(0); // staff
        w.push(0); // position
        w.push(0); // skipped
        w.push(1); // info bit 0
    }

    fn section(w: &mut Vec<u8>) {
        for _ in 0..4 {
            w.extend_from_slice(&0i32.to_le_bytes());
        }
        w.push(0); // last bar data
        w.extend_from_slice(&[0, 0, 0, 0]);
        barline(w);
        items(w, 0); // directions
        items(w, 0); // chord text
        items(w, 0); // rhythm slashes
        items(w, 1); // one staff
        w.extend_from_slice(&[0, 0, 0, 0, 0]);
        items(w, 1); // voice 0: one position
        position(w);
        items(w, 0); // voice 1
        items(w, 0); // extra bar lines
    }

    fn barline(w: &mut Vec<u8>) {
        w.push(0); // position
        w.push(0); // type
        w.push(0); // key
        // 4/4: top byte 26
        w.extend_from_slice(&(26i32 << 24).to_le_bytes());
        w.push(0); // measure pulses
        w.push(0); // rehearsal
        string(w, "");
    }

    fn position(w: &mut Vec<u8>) {
        w.push(0); // position index
        w.push(0); // beaming: straight
        w.push(0);
        w.push(0); // data1
        w.push(0);
        w.push(0); // data3
        w.push(4); // quarter
        w.push(0); // complex symbols
        items(w, 1);
        // string 1 (high bits 0), fret 3
        w.push(3);
        w.extend_from_slice(&0u16.to_le_bytes());
        w.push(0); // no bend / slide symbols
    }
}
