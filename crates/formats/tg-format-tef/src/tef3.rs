//! TablEdit v3 (`.tef`) binary reader and converter.

use tg_model::{
    Channel, Chord, Clef, GuitarString, Lyrics, Measure, MeasureHeader, Note, NoteEffect, NoteValue, Song, SongInfo, Tempo, TimeSignature,
    Track, Voice,
};

use crate::TefError;
use crate::common::{apply_effects, beat_at, decode_duration, decode_velocity, latin1_trim, precise_start, push_note_to_beat};

const MAX_MEASURES: usize = 8192;
const MAX_TRACKS: usize = 64;
const MAX_CHORDS: usize = 4096;
const MAX_TEXTS: usize = 4096;
const MAX_COMPONENTS: usize = 200_000;

/// Check the TablEdit v3 256-byte file header signature.
pub fn has_v3_header(bytes: &[u8]) -> bool {
    if bytes.len() < 256 {
        return false;
    }
    bytes[3] == 3
        && bytes[16..24].iter().all(|&b| b == 0)
        && &bytes[56..60] == b"tbed"
        && u16::from_le_bytes([bytes[202], bytes[203]]) == 4
        && bytes[204] == 4
        && bytes[205] == 10
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn read_bytes(&mut self, n: usize) -> Result<&'a [u8], TefError> {
        let end = self.pos.checked_add(n).ok_or(TefError::Truncated)?;
        let s = self.data.get(self.pos..end).ok_or(TefError::Truncated)?;
        self.pos = end;
        Ok(s)
    }

    fn read_u8(&mut self) -> Result<u8, TefError> {
        Ok(self.read_bytes(1)?[0])
    }

    fn read_u16_le(&mut self) -> Result<u16, TefError> {
        let b = self.read_bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn read_short_string(&mut self) -> Result<String, TefError> {
        let len = usize::from(self.read_u16_le()?);
        let raw = self.read_bytes(len)?;
        Ok(latin1_trim(raw))
    }

    fn skip(&mut self, n: usize) -> Result<(), TefError> {
        let _ = self.read_bytes(n)?;
        Ok(())
    }
}

struct TeMeasure {
    key_signature: i8,
    time_signature: TimeSignature,
}

struct TeTrack {
    string_count: usize,
    instrument: u8,
    capo: i8,
    clef: Clef,
    pan: u8,
    volume: u8,
    percussion: bool,
    tuning: Vec<u8>,
    name: String,
}

struct TeChordDef {
    name: String,
    first_fret: u8,
    frets: [Option<u8>; 7],
}

fn parse_lyrics(raw: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for block in raw.split('>') {
        let mut lines = block.split("\r\n");
        let Some(first) = lines.next() else { continue };
        let track_idx = first
            .split_whitespace()
            .next()
            .and_then(|s| s.bytes().next())
            .filter(|b| b.is_ascii_uppercase())
            .map(|b| (b - b'A') as usize)
            .unwrap_or(0);
        let text: String = lines.collect::<Vec<_>>().join("\n").trim().to_string();
        if !text.is_empty() {
            out.push((track_idx, text));
        }
    }
    out
}

fn locate(measures: &[TeMeasure], tracks: &[TeTrack], total_strings: usize, mut location: u32) -> Option<(usize, i32, usize, usize)> {
    if total_strings == 0 || measures.is_empty() {
        return None;
    }
    let val_per_str = 8u32;
    let mut measure_idx = 0usize;
    let mut pos_in_measure = 0i32;
    let mut global_str = 0usize;
    let mut found = false;

    for (i, m) in measures.iter().enumerate() {
        let num = u32::from(m.time_signature.numerator.max(1));
        let den = u32::from(m.time_signature.denominator.denominator().max(1));
        let end = 64u32.saturating_mul(total_strings as u32).saturating_mul(val_per_str).saturating_mul(num) / den;
        if end == 0 {
            continue;
        }
        if location < end {
            measure_idx = i;
            pos_in_measure = (location / (total_strings as u32 * val_per_str)) as i32;
            global_str = ((location / val_per_str) as usize) % total_strings;
            found = true;
            break;
        }
        location -= end;
    }
    if !found {
        return None;
    }

    let mut rem = global_str;
    for (ti, tr) in tracks.iter().enumerate() {
        if rem < tr.string_count {
            return Some((measure_idx, pos_in_measure, ti, rem));
        }
        rem -= tr.string_count;
    }
    None
}

pub fn read(bytes: &[u8]) -> Result<Song, TefError> {
    if !has_v3_header(bytes) {
        return Err(TefError::Invalid("missing TEF v3 header".into()));
    }
    let mut r = Reader { data: bytes, pos: 0 };
    let hdr = r.read_bytes(256)?;
    let initial_bpm = f32::from(u16::from_le_bytes([hdr[6], hdr[7]])).clamp(Tempo::MIN_BPM, Tempo::MAX_BPM);
    let has_text_events = u32::from_le_bytes([hdr[84], hdr[85], hdr[86], hdr[87]]) != 0;
    let has_chords = u32::from_le_bytes([hdr[88], hdr[89], hdr[90], hdr[91]]) != 0;
    let has_reading_list = u32::from_le_bytes([hdr[128], hdr[129], hdr[130], hdr[131]]) != 0;
    let has_url = u32::from_le_bytes([hdr[132], hdr[133], hdr[134], hdr[135]]) != 0;
    let has_copyright = u32::from_le_bytes([hdr[140], hdr[141], hdr[142], hdr[143]]) != 0;

    // Song metadata
    let title = r.read_short_string()?;
    let author = r.read_short_string()?;
    let comments = r.read_short_string()?;
    let _notes = r.read_short_string()?;
    if has_url {
        let _url = r.read_short_string()?;
    }
    let copyright = if has_copyright { r.read_short_string()? } else { String::new() };
    let lyrics_raw = r.read_short_string()?;
    let lyrics_list = parse_lyrics(&lyrics_raw);
    let mut text_events = Vec::new();
    if has_text_events {
        let count = usize::from(r.read_u16_le()?).min(MAX_TEXTS);
        for _ in 0..count {
            text_events.push(r.read_short_string()?);
        }
    }

    // Chord definitions
    let mut chord_defs = Vec::new();
    if has_chords {
        let struct_size = usize::from(r.read_u16_le()?);
        let count = usize::from(r.read_u16_le()?);
        if count > MAX_CHORDS {
            return Err(TefError::Invalid(format!("TEF v3 chord count {count} too large")));
        }
        for _ in 0..count {
            let chunk = r.read_bytes(struct_size)?;
            if chunk.len() < 32 {
                continue;
            }
            let mut frets = [None; 7];
            for (i, slot) in frets.iter_mut().enumerate() {
                let fret = chunk[i] & 0x1F;
                let sym = chunk[i] >> 5;
                // Symbol 0 = normal fret, 1 = open, 2 = muted/unplayed
                *slot = match sym {
                    2 => None,
                    1 => Some(0),
                    _ => Some(fret),
                };
            }
            let name = latin1_trim(&chunk[14..30]);
            let first_fret = chunk.get(31).copied().unwrap_or(1).max(1);
            chord_defs.push(TeChordDef { name, first_fret, frets });
        }
    }

    // Measures
    let raw_msize = usize::from(r.read_u16_le()?);
    let measure_size = raw_msize.saturating_sub(4);
    let measure_count = usize::from(r.read_u16_le()?);
    if measure_count == 0 || measure_count > MAX_MEASURES {
        return Err(TefError::Invalid(format!("TEF v3 measure count {measure_count} invalid")));
    }
    r.skip(4)?;
    let mut te_measures = Vec::with_capacity(measure_count);
    for _ in 0..measure_count {
        let mb = r.read_bytes(measure_size)?;
        let key_sig = mb.get(2).map(|&b| (b as i8).clamp(-7, 7)).unwrap_or(0);
        let den = mb.get(4).copied().unwrap_or(4).max(1);
        let num = mb.get(5).copied().unwrap_or(4).max(1);
        te_measures.push(TeMeasure { key_signature: key_sig, time_signature: TimeSignature::new(num, NoteValue::nearest(u32::from(den))) });
    }

    // Tracks
    let max_track_size = usize::from(r.read_u16_le()?);
    let track_count = usize::from(r.read_u16_le()?);
    if track_count == 0 || track_count > MAX_TRACKS {
        return Err(TefError::Invalid(format!("TEF v3 track count {track_count} invalid")));
    }
    let mut total_strings = 0usize;
    let mut te_tracks = Vec::with_capacity(track_count);
    for _ in 0..track_count {
        let tb = r.read_bytes(max_track_size)?;
        if tb.len() < 31 {
            return Err(TefError::Invalid("TEF v3 track block too short".into()));
        }
        let sc = usize::from(tb[0]).min(12);
        total_strings += sc;
        let instrument = tb[8];
        let capo = tb[12].min(24) as i8;
        let clef = match tb[14] & 0x07 {
            1 => Clef::Bass,
            2 => Clef::Tenor,
            3 => Clef::Alto,
            _ => Clef::Treble,
        };
        let pan = tb[16];
        let volume = tb[17];
        let percussion = (tb[18] & 0x10) != 0 || instrument == 128;
        let tuning = tb[19..19 + sc].to_vec();
        let name = if tb.len() > 31 { latin1_trim(&tb[31..]) } else { String::new() };
        te_tracks.push(TeTrack { string_count: sc, instrument, capo, clef, pan, volume, percussion, tuning, name });
    }

    // Print metadata
    let print_len = usize::from(r.read_u8()?);
    r.skip(1)?;
    r.skip(print_len)?;
    r.skip(128)?; // firstPageHeader
    r.skip(128)?; // secondaryPageHeader

    // Optional reading list
    if has_reading_list {
        let entry_size = usize::from(r.read_u16_le()?);
        let count = usize::from(r.read_u16_le()?);
        r.skip(entry_size.saturating_mul(count))?;
    }

    // Build song skeleton
    let mut song = Song::empty();
    song.info = SongInfo { name: title, author, comments, copyright, ..Default::default() };

    let mut start = 0;
    for tm in &te_measures {
        let h = MeasureHeader { start, time_signature: tm.time_signature, tempo: Tempo::quarter(initial_bpm), ..Default::default() };
        start += h.length();
        song.headers.push(h);
    }

    for (ti, tt) in te_tracks.iter().enumerate() {
        let id = song.next_channel_id();
        let mut ch = if tt.percussion { Channel::percussion(id) } else { Channel::new(id, tt.instrument.min(127)) };
        ch.volume = ((15u16.saturating_sub(u16::from(tt.volume.min(15)))) * 127 / 15) as u8;
        ch.balance = (u16::from(tt.pan.min(15)) * 127 / 15) as u8;
        song.channels.push(ch);

        let strings: Vec<GuitarString> = tt
            .tuning
            .iter()
            .take(Track::MAX_STRINGS)
            .map(|&v| GuitarString { value: if tt.percussion { 0 } else { 96u8.saturating_sub(v) } })
            .collect();
        let lyrics = lyrics_list
            .iter()
            .find(|(idx, _)| *idx == ti)
            .map(|(_, text)| Lyrics { from: 1, text: text.clone() })
            .unwrap_or(Lyrics { from: 1, text: String::new() });
        let measures = te_measures.iter().map(|m| Measure { clef: tt.clef, key_signature: m.key_signature, beats: Vec::new() }).collect();
        let mut track = Track {
            name: if tt.name.is_empty() { format!("Track {}", ti + 1) } else { tt.name.clone() },
            channel_id: id,
            strings,
            offset: tt.capo,
            lyrics,
            measures,
            ..Track::new("", id, &[])
        };
        if track.strings.is_empty() {
            track.strings = tg_model::tuning::GUITAR_STANDARD.iter().map(|&v| GuitarString { value: v }).collect();
        }
        song.tracks.push(track);
    }

    // Components (12 bytes each, ending with 4-byte 0xFFFFFFFF footer)
    let mut parsed_comps = 0usize;
    while r.remaining() >= 12 && parsed_comps < MAX_COMPONENTS {
        let c = r.read_bytes(12)?;
        parsed_comps += 1;
        let loc = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        let ctype = c[4];
        let Some((mi, pos_in_m, ti, str_idx)) = locate(&te_measures, &te_tracks, total_strings, loc) else {
            continue;
        };
        if mi >= song.headers.len() || ti >= song.tracks.len() {
            continue;
        }
        let m_start = song.headers[mi].start;
        match ctype {
            0x33 => {
                // Rest
                let dur = decode_duration(c[5] & 0x1F);
                let b_start = precise_start(Some(dur), m_start, pos_in_m);
                let beat = beat_at(&mut song.tracks[ti].measures[mi], b_start);
                if beat.voices[0].empty {
                    beat.voices[0] = Voice::rest(dur);
                }
            }
            0x35 => {
                // Chord reference
                let idx = usize::from(c[5]);
                if let Some(cd) = chord_defs.get(idx) {
                    let n_str = song.tracks[ti].strings.len();
                    let strings: Vec<Option<u8>> = (0..n_str).map(|i| cd.frets.get(i).copied().flatten()).collect();
                    if strings.iter().any(Option::is_some) {
                        let b_start = precise_start(None, m_start, pos_in_m);
                        let beat = beat_at(&mut song.tracks[ti].measures[mi], b_start);
                        beat.chord = Some(Chord { name: cd.name.clone(), first_fret: cd.first_fret, strings });
                    }
                }
            }
            0x36 => {
                song.headers[mi].line_break = true;
            }
            0x39 => {
                // Text event
                let idx = usize::from(c[5]);
                if let Some(txt) = text_events.get(idx) {
                    let b_start = precise_start(None, m_start, pos_in_m);
                    let beat = beat_at(&mut song.tracks[ti].measures[mi], b_start);
                    beat.text = Some(txt.clone());
                }
            }
            0xB7 => {
                // Ending / repeat
                let flags = c[6];
                let num = flags & 0x07;
                if (flags & 0x40) != 0 {
                    song.headers[mi].repeat_open = true;
                }
                if (flags & 0x80) != 0 && num >= 2 {
                    song.headers[mi].repeat_close = num - 1;
                } else if song.headers[mi].repeat_close == 0 && (1..=16).contains(&num) {
                    song.headers[mi].repeat_alternative |= 1 << (num - 1);
                }
            }
            0xFE => {
                // Tempo change
                let bpm = u16::from_le_bytes([c[5], c[6]]);
                if bpm > 0 {
                    let t = Tempo::quarter(f32::from(bpm).clamp(Tempo::MIN_BPM, Tempo::MAX_BPM));
                    for h in &mut song.headers[mi..] {
                        h.tempo = t;
                    }
                }
            }
            other => {
                let lo = other & 0x1F;
                if (1..=25).contains(&lo) && str_idx < song.tracks[ti].strings.len() {
                    let fret = lo - 1;
                    let dur = decode_duration(c[5] & 0x1F);
                    let dyn_val = c[5] >> 5;
                    let eff1 = c[6] & 0x0F;
                    let eff2 = c[8];
                    let mut effect = NoteEffect::default();
                    apply_effects(eff1, eff2, &mut effect);
                    let tied = (c[6] & 0x30) == 0x20;
                    let b_start = precise_start(Some(dur), m_start, pos_in_m);
                    let beat = beat_at(&mut song.tracks[ti].measures[mi], b_start);
                    push_note_to_beat(
                        beat,
                        Note { fret, string: (str_idx + 1) as u8, velocity: decode_velocity(dyn_val), tied, effect },
                        dur,
                    );
                }
            }
        }
    }

    Ok(song)
}
