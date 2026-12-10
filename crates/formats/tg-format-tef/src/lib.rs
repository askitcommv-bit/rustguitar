//! TablEdit (`.tef`) v2 and v3 importer, ported from TuxGuitar's `TuxGuitar-tef`.
//!
//! * **TEF v3** carries a 256-byte header with an explicit magic signature
//!   (`major == 3`, `"tbed"` at offset 56, `[4, 0, 4, 10]` at offset 202) and
//!   is auto-detected by [`is_tef3`].
//! * **TEF v2** has no magic bytes (it begins directly with a 200-byte song
//!   info block); [`read`] tries v3 first and falls back to v2 when called
//!   for a `.tef` file.
//!
//! Every read is bounds-checked and counts are capped so truncated or
//! malformed input never panics.

mod common;
mod tef2;
mod tef3;

use tg_model::Song;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum TefError {
    #[error("not a valid TablEdit file: {0}")]
    Invalid(String),
    #[error("unexpected end of TablEdit file")]
    Truncated,
}

/// True if `bytes` carries the unmistakable TablEdit v3 header signature.
pub fn is_tef3(bytes: &[u8]) -> bool {
    tef3::has_v3_header(bytes)
}

/// Read a TablEdit `.tef` file (v3 if the v3 header matches, otherwise v2).
pub fn read(bytes: &[u8]) -> Result<Song, TefError> {
    let mut song = if is_tef3(bytes) { tef3::read(bytes)? } else { tef2::read(bytes)? };
    if song.tracks.is_empty() {
        let id = song.next_channel_id();
        song.channels.push(tg_model::Channel::new(id, 25));
        song.tracks.push(tg_model::Track::new("Track 1", id, &tg_model::tuning::GUITAR_STANDARD));
    }
    if song.headers.is_empty() {
        song.push_measure();
    }
    song.update_starts();
    song.normalize();
    Ok(song)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_tef3_sample() -> Vec<u8> {
        let mut b = vec![0u8; 256];
        b[3] = 3; // majorVersion
        b[6..8].copy_from_slice(&132u16.to_le_bytes()); // initial BPM
        b[56..60].copy_from_slice(b"tbed");
        b[202..204].copy_from_slice(&4u16.to_le_bytes());
        b[204] = 4;
        b[205] = 10;

        let push_short_str = |v: &mut Vec<u8>, s: &str| {
            v.extend_from_slice(&(s.len() as u16).to_le_bytes());
            v.extend_from_slice(s.as_bytes());
        };
        push_short_str(&mut b, "Banjo Tune"); // title
        push_short_str(&mut b, "Trad."); // author
        push_short_str(&mut b, "Comment"); // comments
        push_short_str(&mut b, ""); // notes
        push_short_str(&mut b, ""); // lyrics

        // Measures: sizeOfMeasure = 12 (encoded as +4 = 16), count = 1, 4 zero bytes
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&[0; 4]);
        let mut m = vec![0u8; 12];
        m[2] = 1; // 1 sharp (G major)
        m[4] = 4; // denom = 4
        m[5] = 4; // num = 4
        b.extend_from_slice(&m);

        // Tracks: maxTrackSize = 48, count = 1
        b.extend_from_slice(&48u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        let mut t = vec![0u8; 48];
        t[0] = 6; // 6 strings
        t[8] = 25; // steel acoustic guitar
        t[12] = 2; // capo 2
        t[16] = 8; // pan center
        t[17] = 2; // volume (15-2)/15
        // standard tuning encoded as 96 - midi
        for (i, &midi) in [64u8, 59, 55, 50, 45, 40].iter().enumerate() {
            t[19 + i] = 96 - midi;
        }
        let name = b"Acoustic";
        t[31..31 + name.len()].copy_from_slice(name);
        b.extend_from_slice(&t);

        // Print metadata: len byte (4), 0x01, 4 bytes footer, 128 bytes hdr1, 128 bytes hdr2
        b.push(4);
        b.push(1);
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(&[0; 128]);
        b.extend_from_slice(&[0; 128]);

        // Component: 12 bytes -> location 0 (measure 0, pos 0, string 0), fret 5 (type = 6), quarter note (dur = 6), dyn = 3
        let mut comp = [0u8; 12];
        comp[4] = 6; // fret = 6 - 1 = 5
        comp[5] = 6 | (3 << 5); // quarter + mf
        comp[6] = 1; // hammer-on
        b.extend_from_slice(&comp);

        // Footer: 0xFFFFFFFF
        b.extend_from_slice(&[0xFF; 4]);
        b
    }

    fn build_tef2_sample() -> Vec<u8> {
        let mut b = Vec::new();
        // 200-byte info block: title\0author\0comments\0
        let mut info = vec![0u8; 200];
        let hdr = b"V2 Song\0Jane\0Notes\0";
        info[..hdr.len()].copy_from_slice(hdr);
        b.extend_from_slice(&info);
        b.extend_from_slice(&1u16.to_le_bytes()); // 1 measure
        b.extend_from_slice(&[4, 0, 4]); // 4/4
        b.extend_from_slice(&[0; 15]);
        b.extend_from_slice(&110u16.to_le_bytes()); // tempo 110
        b.push(0); // repeats
        b.extend_from_slice(&[0; 5]);
        b.push(0); // texts
        b.extend_from_slice(&[0; 5]);
        b.push(0); // percussions
        b.push(0); // rhythms
        b.push(0); // chords
        b.push(0);
        b.push(0); // notes flag
        b.push(0);
        b.push(6); // total strings
        b.push(0); // tracks - 1 => 1 track
        b.extend_from_slice(&[0; 14]);
        // 1 component (6 bytes): loc=0, fret=3 (raw=4), quarter (dur=6), dyn=2, eff1=10 (vibrato), eff2=0
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&[0, 0, 4, 6 | (2 << 5), 10, 0]);
        // Track 0: 6 strings
        b.push(6);
        b.extend_from_slice(&[0; 5]);
        b.push(0); // type (not 98)
        b.push(0);
        b.push(24); // nylon guitar
        b.extend_from_slice(&[0; 3]);
        b.push(0); // capo
        b.push(0);
        b.extend_from_slice(&[0, 0]); // clef
        b.push(0);
        b.extend_from_slice(&[8, 2, 0]); // pan, vol, flags
        for &midi in &[64u8, 59, 55, 50, 45, 40] {
            b.push(96 - midi);
        }
        b.extend_from_slice(&[0; 6]); // pad to 12 strings
        let mut name = [0u8; 16];
        name[..6].copy_from_slice(b"Guitar");
        b.extend_from_slice(&name);
        b.extend_from_slice(&[0; 2]);
        b
    }

    #[test]
    fn tef3_reads_and_truncations_never_panic() {
        let bytes = build_tef3_sample();
        assert!(is_tef3(&bytes));
        let song = read(&bytes).expect("read tef3");
        assert_eq!(song.info.name, "Banjo Tune");
        assert_eq!(song.info.author, "Trad.");
        assert_eq!(song.headers[0].tempo.value, 132.0);
        assert_eq!(song.tracks[0].name, "Acoustic");
        assert_eq!(song.tracks[0].offset, 2);
        assert_eq!(song.tracks[0].measures[0].key_signature, 1);
        let n = &song.tracks[0].measures[0].beats[0].voices[0].notes[0];
        assert_eq!((n.string, n.fret), (1, 5));
        assert!(n.effect.hammer);
        for len in 0..bytes.len() {
            let _ = read(&bytes[..len]);
        }
    }

    #[test]
    fn tef2_reads_and_truncations_never_panic() {
        let bytes = build_tef2_sample();
        assert!(!is_tef3(&bytes));
        let song = read(&bytes).expect("read tef2");
        assert_eq!(song.info.name, "V2 Song");
        assert_eq!(song.headers[0].tempo.value, 110.0);
        assert_eq!(song.tracks[0].name, "Guitar");
        let n = &song.tracks[0].measures[0].beats[0].voices[0].notes[0];
        assert_eq!((n.string, n.fret), (1, 3));
        assert!(n.effect.vibrato);
        for len in 0..bytes.len() {
            let _ = read(&bytes[..len]);
        }
    }
}
