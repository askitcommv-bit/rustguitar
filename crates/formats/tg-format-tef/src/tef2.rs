//! TablEdit v2 (`.tef`) binary reader and converter.

use tg_model::{
    Channel, Chord, GuitarString, Measure, MeasureHeader, Note, NoteEffect, NoteValue, Song, SongInfo, Tempo, TimeSignature, Track,
};

use crate::TefError;
use crate::common::{
    PERCUSSION_TUNINGS, apply_effects, beat_at, decode_duration, decode_velocity, latin1_trim, precise_start, push_note_to_beat,
};

const MAX_MEASURES: usize = 8192;
const MAX_TRACKS: usize = 64;
const MAX_COMPONENTS: usize = 200_000;

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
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

    fn skip(&mut self, n: usize) -> Result<(), TefError> {
        let _ = self.read_bytes(n)?;
        Ok(())
    }
}

enum Comp {
    Note { pos: i32, measure: usize, string: usize, fret: u8, dur: u8, dyn_val: u8, eff1: u8, eff2: u8 },
    Chord { pos: i32, measure: usize, string: usize, idx: usize },
    Tempo { measure: usize, bpm: u16 },
    Ending { measure: usize, open: bool, close: bool, number: u8 },
}

struct TeTrack {
    percussion: bool,
    instrument: u8,
    capo: i8,
    pan: u8,
    volume: u8,
    strings: Vec<u8>,
    name: String,
}

struct TeChord {
    strings: [i8; 14],
    name: String,
}

pub fn read(bytes: &[u8]) -> Result<Song, TefError> {
    if bytes.len() < 260 {
        return Err(TefError::Truncated);
    }
    let mut r = Reader { data: bytes, pos: 0 };

    // 200-byte info block: 3 NUL-terminated strings (title, author, comments)
    let info_raw = r.read_bytes(200)?;
    let mut parts = [String::new(), String::new(), String::new()];
    let mut off = 0usize;
    for slot in &mut parts {
        let rem = &info_raw[off..];
        let len = rem.iter().position(|&b| b == 0).unwrap_or(rem.len());
        *slot = latin1_trim(&rem[..len]);
        off = (off + len + 1).min(info_raw.len());
    }

    let measures = usize::from(r.read_u16_le()?);
    if measures == 0 || measures > MAX_MEASURES {
        return Err(TefError::Invalid(format!("invalid TEF v2 measure count {measures}")));
    }

    let ts_num = r.read_u8()?.max(1);
    r.skip(1)?;
    let ts_den = r.read_u8()?.max(1);
    let default_ts = TimeSignature::new(ts_num, NoteValue::nearest(u32::from(ts_den)));

    r.skip(15)?;
    let tempo_bpm = f32::from(r.read_u16_le()?).clamp(Tempo::MIN_BPM, Tempo::MAX_BPM);

    let repeats_count = usize::from(r.read_u8()?);
    r.skip(5)?;
    let texts_count = usize::from(r.read_u8()?);
    r.skip(5)?;
    let perc_count = usize::from(r.read_u8()?);
    let rhythm_count = usize::from(r.read_u8()?);
    let chords_count = usize::from(r.read_u8()?);
    r.skip(1)?;
    let has_notes = r.read_u8()? > 0;
    r.skip(1)?;
    let total_strings = usize::from(r.read_u8()?);
    if total_strings == 0 {
        return Err(TefError::Invalid("TEF v2 declares 0 strings".into()));
    }
    let track_count = usize::from(r.read_u8()?) + 1;
    if track_count > MAX_TRACKS {
        return Err(TefError::Invalid(format!("TEF v2 track count {track_count} too large")));
    }
    r.skip(14)?;

    // Components
    let ts_size = (256usize * usize::from(ts_num)) / usize::from(ts_den).max(1);
    if ts_size == 0 {
        return Err(TefError::Invalid("zero measure size in TEF v2".into()));
    }
    let comp_count = usize::from(r.read_u16_le()?);
    if comp_count > MAX_COMPONENTS {
        return Err(TefError::Invalid(format!("TEF v2 component count {comp_count} too large")));
    }

    let mut comps = Vec::with_capacity(comp_count);
    let mut ts_changes: Vec<(usize, TimeSignature)> = Vec::new();
    let mut ts_move: i32 = 0;
    let mut m_index: usize = 0;
    let mut m_data: usize = 0;

    for _ in 0..comp_count {
        let d = r.read_bytes(6)?;
        let mut loc = usize::from(d[0]) + 256 * (m_data + usize::from(d[1]));
        let stride = ts_size * total_strings;
        if loc / stride < m_index {
            m_data += 256;
            loc = usize::from(d[0]) + 256 * (m_data + usize::from(d[1]));
        }
        let mut position = (loc % ts_size) as i32;
        let string = (loc / ts_size) % total_strings;
        let measure = loc / stride;
        if m_index != measure {
            ts_move = 0;
        }
        position -= ts_move;

        let kind = d[2] & 0x1F;
        if (1..=25).contains(&kind) {
            let mut fret = kind - 1;
            if ((d[2] >> 5) & 0x01) != 0 {
                fret = fret.saturating_add(d[5]);
            }
            comps.push(Comp::Note { pos: position, measure, string, fret, dur: d[3] & 0x1F, dyn_val: d[3] >> 5, eff1: d[4], eff2: d[5] });
        } else if kind == 27 {
            ts_move = 4 * i32::from(d[3]);
            let pow = u32::from(d[2] >> 5).min(6);
            let denom = ((1u32 << pow) / 2).max(1);
            let num_raw = ((ts_size as i32 / 4) - i32::from(d[3])).max(1) as u32;
            let num = ((num_raw * denom) / 64).clamp(1, 255) as u8;
            ts_changes.push((measure, TimeSignature::new(num, NoteValue::nearest(denom))));
        } else if kind == 28 && (d[2] & 0x20) == 0 {
            comps.push(Comp::Chord { pos: position, measure, string, idx: usize::from(d[3]) });
        } else if d[2] == 0xFE {
            let bpm = (u16::from(d[4]) << 8) | u16::from(d[3]);
            comps.push(Comp::Tempo { measure, bpm });
        } else if d[2] == 0x5E {
            comps.push(Comp::Ending { measure, open: (d[4] & 0x40) != 0, close: (d[4] & 0x80) != 0, number: d[4] & 0x07 });
        }
        m_index = measure;
    }

    // Repeats (2 bytes each)
    r.skip(repeats_count * 2)?;
    // Texts
    for _ in 0..texts_count {
        let len = usize::from(r.read_u8()?);
        r.skip(len)?;
        r.skip(1)?;
    }
    // Percussions
    if perc_count > 0 {
        r.skip(perc_count * 108)?;
        r.skip(measures)?;
    }
    // Chords
    let mut chords = Vec::with_capacity(chords_count);
    for _ in 0..chords_count {
        let s_raw = r.read_bytes(14)?;
        let n_raw = r.read_bytes(16)?;
        r.skip(2)?;
        let mut strings = [-1i8; 14];
        for (dst, &src) in strings.iter_mut().zip(s_raw) {
            *dst = src as i8;
        }
        chords.push(TeChord { strings, name: latin1_trim(n_raw) });
    }
    // Rhythms
    if rhythm_count > 0 {
        r.skip(rhythm_count * 108)?;
        r.skip(measures)?;
    }
    // Song notes
    if has_notes {
        let len = usize::from(r.read_u16_le()?);
        r.skip(len)?;
    }
    // Tracks
    let mut te_tracks = Vec::with_capacity(track_count);
    for _ in 0..track_count {
        let sc = usize::from(r.read_u8()?).min(12);
        r.skip(5)?;
        let t_type = r.read_u8()?;
        r.skip(1)?;
        let instrument = r.read_u8()?;
        r.skip(3)?;
        let capo = r.read_u8()?.min(24) as i8;
        r.skip(4)?; // 1 + clefType + clefNumber + 1
        let pan = r.read_u8()?;
        let volume = r.read_u8()?;
        let _flags = r.read_u8()?;
        let mut strings = Vec::with_capacity(sc);
        for _ in 0..sc {
            strings.push(r.read_u8()?);
        }
        r.skip(12 - sc)?;
        let name = latin1_trim(r.read_bytes(16)?);
        r.skip(2)?;
        te_tracks.push(TeTrack { percussion: t_type == 98, instrument, capo, pan, volume, strings, name });
    }

    // Build Song
    let mut song = Song::empty();
    song.info = SongInfo { name: parts[0].clone(), author: parts[1].clone(), comments: parts[2].clone(), ..Default::default() };

    let mut cur_ts = default_ts;
    let mut start = 0;
    for mi in 0..measures {
        if let Some((_, ts)) = ts_changes.iter().rev().find(|(m, _)| *m == mi) {
            cur_ts = *ts;
        }
        let h = MeasureHeader { start, time_signature: cur_ts, tempo: Tempo::quarter(tempo_bpm), ..Default::default() };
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
            .strings
            .iter()
            .take(Track::MAX_STRINGS)
            .map(|&v| GuitarString { value: if tt.percussion { 0 } else { 96u8.saturating_sub(v) } })
            .collect();
        let mut track = Track {
            name: if tt.name.is_empty() { format!("Track {}", ti + 1) } else { tt.name.clone() },
            channel_id: id,
            strings,
            offset: tt.capo,
            measures: (0..measures).map(|_| Measure::default()).collect(),
            ..Track::new("", id, &[])
        };
        if track.strings.is_empty() {
            track.strings = tg_model::tuning::GUITAR_STANDARD.iter().map(|&v| GuitarString { value: v }).collect();
        }
        song.tracks.push(track);
    }

    // Apply components
    for comp in comps {
        match comp {
            Comp::Tempo { measure, bpm } => {
                if measure < song.headers.len() && bpm > 0 {
                    let t = Tempo::quarter(f32::from(bpm).clamp(Tempo::MIN_BPM, Tempo::MAX_BPM));
                    for h in &mut song.headers[measure..] {
                        h.tempo = t;
                    }
                }
            }
            Comp::Ending { measure, open, close, number } => {
                if let Some(h) = song.headers.get_mut(measure) {
                    if open {
                        h.repeat_open = true;
                    }
                    if close && number >= 2 {
                        h.repeat_close = number - 1;
                    } else if h.repeat_close == 0 && (1..=16).contains(&number) {
                        h.repeat_alternative |= 1 << (number - 1);
                    }
                }
            }
            Comp::Note { pos, measure, string, fret, dur, dyn_val, eff1, eff2 } => {
                if measure >= song.headers.len() {
                    continue;
                }
                let mut offset = 0usize;
                for (ti, tt) in te_tracks.iter().enumerate() {
                    let sc = tt.strings.len();
                    if string >= offset && string < offset + sc {
                        let local_str = string - offset;
                        if local_str >= song.tracks[ti].strings.len() {
                            break;
                        }
                        let mut val = fret;
                        if tt.percussion {
                            let idx = sc.saturating_sub(3).min(PERCUSSION_TUNINGS.len() - 1);
                            if let Some(&base) = PERCUSSION_TUNINGS[idx].get(local_str) {
                                val = val.saturating_add(base);
                            }
                        }
                        let mut effect = NoteEffect::default();
                        apply_effects(eff1, eff2, &mut effect);
                        let duration = decode_duration(dur);
                        let m_start = song.headers[measure].start;
                        let b_start = precise_start(Some(duration), m_start, pos);
                        let beat = beat_at(&mut song.tracks[ti].measures[measure], b_start);
                        push_note_to_beat(
                            beat,
                            Note { fret: val, string: (local_str + 1) as u8, velocity: decode_velocity(dyn_val), tied: false, effect },
                            duration,
                        );
                        break;
                    }
                    offset += sc;
                }
            }
            Comp::Chord { pos, measure, string, idx } => {
                let Some(ch) = chords.get(idx) else { continue };
                if measure >= song.headers.len() {
                    continue;
                }
                let mut offset = 0usize;
                for (ti, tt) in te_tracks.iter().enumerate() {
                    let sc = tt.strings.len();
                    if string >= offset && string < offset + sc {
                        let n_str = song.tracks[ti].strings.len();
                        let frets: Vec<Option<u8>> =
                            (0..n_str).map(|i| ch.strings.get(i).and_then(|&v| (v >= 0).then_some(v as u8))).collect();
                        if frets.iter().any(Option::is_some) {
                            let m_start = song.headers[measure].start;
                            let b_start = precise_start(None, m_start, pos);
                            let beat = beat_at(&mut song.tracks[ti].measures[measure], b_start);
                            beat.chord = Some(Chord { name: ch.name.clone(), first_fret: 1, strings: frets });
                        }
                        break;
                    }
                    offset += sc;
                }
            }
        }
    }

    Ok(song)
}
