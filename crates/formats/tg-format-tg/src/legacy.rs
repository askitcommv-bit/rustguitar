//! Legacy binary TuxGuitar reader (`.tg` versions 1.0, 1.1, 1.2, 1.3 and 1.5).
//!
//! Ported from TuxGuitar's `TuxGuitar-compat` (`app.tuxguitar.io.tg.v10..v15`).
//! Files are big-endian Java `DataInputStream` streams starting with a
//! length-prefixed UTF-16BE version string (`"TuxGuitar File Format - 1.x"`).
//! Every read is bounds-checked and counts are capped so malformed or truncated
//! files return [`TgError::Content`] instead of panicking or over-allocating.

use tg_model::{
    Beat, Bend, Channel, Chord, Clef, Color, CurvePoint, Division, Duration, Grace, GraceTransition, GuitarString, Harmonic, HarmonicKind,
    Lyrics, MAX_VOICES, Marker, Measure, MeasureHeader, Note, NoteEffect, NoteValue, QUARTER, Slide, Song, SongInfo, Stroke,
    StrokeDirection, Tempo, Tick, TimeSignature, Track, TremoloBar, TremoloPicking, Trill, TripletFeel, VoiceDirection, velocity,
};

use crate::TgError;
use crate::tags::{grace_duration_read, key_signature_read};

const PREFIX: &str = "TuxGuitar File Format - ";

// Safety bounds for untrusted binary inputs.
const MAX_STRING_CHARS: usize = 1 << 20;
const MAX_CHANNELS: usize = 256;
const MAX_MEASURES: usize = 16_384;
const MAX_TRACKS: usize = 128;
const MAX_BEATS_PER_MEASURE: usize = 4096;
const MAX_NOTES_PER_VOICE: usize = 64;
const MAX_POINTS: usize = 64;
const MAX_CHANNEL_PARAMS: usize = 256;

// Track header flags
const TRACK_SOLO: u8 = 0x01;
const TRACK_MUTE: u8 = 0x02;
const TRACK_LYRICS: u8 = 0x04;
// v1.0 put solo/mute on the channel header byte instead of the track header
const CHANNEL_SOLO_V10: u8 = 0x01;
const CHANNEL_MUTE_V10: u8 = 0x02;

// Measure header flags
const MH_TIME_SIGNATURE: u8 = 0x01;
const MH_TEMPO: u8 = 0x02;
const MH_REPEAT_OPEN: u8 = 0x04;
const MH_REPEAT_CLOSE: u8 = 0x08;
const MH_REPEAT_ALTERNATIVE: u8 = 0x10;
const MH_MARKER: u8 = 0x20;
const MH_TRIPLET_FEEL: u8 = 0x40;

// Measure flags
const MEASURE_CLEF: u8 = 0x01;
const MEASURE_KEY_SIGNATURE: u8 = 0x02;

// Beat flags (v1.1+)
const BEAT_HAS_NEXT: u8 = 0x01;
const BEAT_HAS_STROKE: u8 = 0x02;
const BEAT_HAS_CHORD: u8 = 0x04;
const BEAT_HAS_TEXT: u8 = 0x08;
const BEAT_HAS_VOICE: u8 = 0x10;
const BEAT_HAS_VOICE_CHANGES: u8 = 0x20;

// Beat flags (v1.0 single-voice)
const BEAT_HAS_NOTES_V10: u8 = 0x02;
const BEAT_NEXT_DURATION_V10: u8 = 0x04;
const BEAT_HAS_CHORD_V10: u8 = 0x08;
const BEAT_HAS_TEXT_V10: u8 = 0x10;

// Voice flags (v1.1+)
const VOICE_HAS_NOTES: u8 = 0x01;
const VOICE_NEXT_DURATION: u8 = 0x02;
const VOICE_DIRECTION_UP: u8 = 0x04;
const VOICE_DIRECTION_DOWN: u8 = 0x08;

// Note flags
const NOTE_HAS_NEXT: u8 = 0x01;
const NOTE_TIED: u8 = 0x02;
const NOTE_EFFECT: u8 = 0x04;
const NOTE_VELOCITY: u8 = 0x08;

// Duration flags
const DURATION_DOTTED: u8 = 0x01;
const DURATION_DOUBLE_DOTTED: u8 = 0x02;
const DURATION_TUPLET: u8 = 0x04;

// Note effect flags (24-bit)
const EFF_BEND: u32 = 0x00_0001;
const EFF_TREMOLO_BAR: u32 = 0x00_0002;
const EFF_HARMONIC: u32 = 0x00_0004;
const EFF_GRACE: u32 = 0x00_0008;
const EFF_TRILL: u32 = 0x00_0010;
const EFF_TREMOLO_PICKING: u32 = 0x00_0020;
const EFF_VIBRATO: u32 = 0x00_0040;
const EFF_DEAD: u32 = 0x00_0080;
const EFF_SLIDE: u32 = 0x00_0100;
const EFF_HAMMER: u32 = 0x00_0200;
const EFF_GHOST: u32 = 0x00_0400;
const EFF_ACCENTUATED: u32 = 0x00_0800;
const EFF_HEAVY_ACCENTUATED: u32 = 0x00_1000;
const EFF_PALM_MUTE: u32 = 0x00_2000;
const EFF_STACCATO: u32 = 0x00_4000;
const EFF_TAPPING: u32 = 0x00_8000;
const EFF_SLAPPING: u32 = 0x01_0000;
const EFF_POPPING: u32 = 0x02_0000;
const EFF_FADE_IN: u32 = 0x04_0000;
const EFF_LET_RING: u32 = 0x08_0000;

const GRACE_DEAD: u8 = 0x01;
const GRACE_ON_BEAT: u8 = 0x02;

const TRACK_MIN_OFFSET: i16 = -24;
const TREMOLO_BAR_MAX_VALUE: i16 = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum LegacyVersion {
    V10,
    V11,
    V12,
    V13,
    V15,
}

impl LegacyVersion {
    fn from_header(header: &str) -> Option<Self> {
        let rest = header.strip_prefix(PREFIX)?;
        let mut parts = rest.split('.');
        let major: u32 = parts.next()?.parse().ok()?;
        let minor: u32 = parts.next()?.parse().ok()?;
        if major != 1 {
            return None;
        }
        match minor {
            0 => Some(Self::V10),
            1 => Some(Self::V11),
            2 => Some(Self::V12),
            3 | 4 => Some(Self::V13),
            5 => Some(Self::V15),
            _ => None,
        }
    }

    fn has_voices(self) -> bool {
        self >= Self::V11
    }

    fn has_extended_info(self) -> bool {
        self >= Self::V12
    }

    fn has_shared_channels(self) -> bool {
        self >= Self::V13
    }

    fn has_let_ring(self) -> bool {
        self >= Self::V12
    }
}

/// Inspect the start of a byte slice for a binary TuxGuitar UTF-16BE header
/// (`<u8 char_len><UTF-16BE chars>`). Returns the header string and byte
/// offset right after it if it begins with `"TuxGuitar File Format"`.
pub(crate) fn probe_utf16_header(bytes: &[u8]) -> Option<(String, usize)> {
    let char_len = *bytes.first()? as usize;
    if !(21..=64).contains(&char_len) {
        return None;
    }
    let end = 1 + char_len * 2;
    let slice = bytes.get(1..end)?;
    let units: Vec<u16> = slice.as_chunks::<2>().0.iter().map(|&c| u16::from_be_bytes(c)).collect();
    let s = String::from_utf16(&units).ok()?;
    s.starts_with("TuxGuitar File Format").then_some((s, end))
}

/// True if `bytes` begins with a supported legacy binary TuxGuitar 1.0–1.5 header.
pub(crate) fn is_supported_legacy(bytes: &[u8]) -> bool {
    probe_utf16_header(bytes).and_then(|(h, _)| LegacyVersion::from_header(&h)).is_some()
}

/// Read a legacy binary TuxGuitar 1.0–1.5 file.
pub(crate) fn read_legacy(bytes: &[u8]) -> Result<Song> {
    let (header, pos) = probe_utf16_header(bytes).ok_or_else(|| TgError::Content("missing legacy TuxGuitar header".into()))?;
    let version = LegacyVersion::from_header(&header).ok_or(TgError::LegacyFormat(header))?;
    let mut r = BinReader { data: bytes, pos, version };
    let mut song = r.read_song()?;
    song.update_starts();
    song.normalize();
    Ok(song)
}

struct BinReader<'a> {
    data: &'a [u8],
    pos: usize,
    version: LegacyVersion,
}

type Result<T> = std::result::Result<T, TgError>;

fn err(msg: impl Into<String>) -> TgError {
    TgError::Content(msg.into())
}

impl<'a> BinReader<'a> {
    fn read_u8(&mut self) -> Result<u8> {
        let b = *self.data.get(self.pos).ok_or_else(|| err("unexpected end of legacy .tg file"))?;
        self.pos += 1;
        Ok(b)
    }

    fn read_i8(&mut self) -> Result<i8> {
        Ok(self.read_u8()? as i8)
    }

    fn read_i16(&mut self) -> Result<i16> {
        let s = self.data.get(self.pos..self.pos + 2).ok_or_else(|| err("unexpected end of legacy .tg file"))?;
        self.pos += 2;
        Ok(i16::from_be_bytes([s[0], s[1]]))
    }

    fn read_i32(&mut self) -> Result<i32> {
        let s = self.data.get(self.pos..self.pos + 4).ok_or_else(|| err("unexpected end of legacy .tg file"))?;
        self.pos += 4;
        Ok(i32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }

    fn read_header_bytes(&mut self, count: usize) -> Result<u32> {
        let mut h = 0u32;
        for _ in 0..count {
            h = (h << 8) | u32::from(self.read_u8()?);
        }
        Ok(h)
    }

    fn read_utf16_string(&mut self, char_len: usize) -> Result<String> {
        if char_len > MAX_STRING_CHARS {
            return Err(err(format!("string length {char_len} exceeds limit")));
        }
        let byte_len = char_len.checked_mul(2).ok_or_else(|| err("string length overflow"))?;
        let slice = self.data.get(self.pos..self.pos + byte_len).ok_or_else(|| err("unexpected end of string in legacy .tg file"))?;
        self.pos += byte_len;
        let units: Vec<u16> = slice.as_chunks::<2>().0.iter().map(|&c| u16::from_be_bytes(c)).collect();
        Ok(String::from_utf16_lossy(&units))
    }

    fn read_u8_string(&mut self) -> Result<String> {
        let len = usize::from(self.read_u8()?);
        self.read_utf16_string(len)
    }

    fn read_i32_string(&mut self) -> Result<String> {
        let len = self.read_i32()?;
        if len < 0 {
            return Err(err(format!("negative string length {len}")));
        }
        self.read_utf16_string(len as usize)
    }

    fn read_color(&mut self) -> Result<Color> {
        Ok(Color::rgb(self.read_u8()?, self.read_u8()?, self.read_u8()?))
    }

    fn read_song(&mut self) -> Result<Song> {
        let mut info = SongInfo {
            name: self.read_u8_string()?,
            artist: self.read_u8_string()?,
            album: self.read_u8_string()?,
            author: self.read_u8_string()?,
            ..Default::default()
        };
        if self.version.has_extended_info() {
            info.date = self.read_u8_string()?;
            info.copyright = self.read_u8_string()?;
            info.writer = self.read_u8_string()?;
            info.transcriber = self.read_u8_string()?;
            info.comments = self.read_i32_string()?;
        }

        let mut channels = Vec::new();
        if self.version.has_shared_channels() {
            let count = usize::from(self.read_u8()?);
            if count > MAX_CHANNELS {
                return Err(err(format!("channel count {count} exceeds limit")));
            }
            for _ in 0..count {
                channels.push(self.read_shared_channel()?);
            }
        }

        let header_count = self.read_i16()?;
        if header_count < 0 || header_count as usize > MAX_MEASURES {
            return Err(err(format!("invalid measure header count {header_count}")));
        }
        let mut headers = Vec::with_capacity(header_count as usize);
        let mut last_header: Option<MeasureHeader> = None;
        let mut start: Tick = 0;
        for _ in 0..header_count {
            let h = self.read_measure_header(start, last_header.as_ref())?;
            start += h.length();
            last_header = Some(h.clone());
            headers.push(h);
        }

        let track_count = usize::from(self.read_u8()?);
        if track_count > MAX_TRACKS {
            return Err(err(format!("track count {track_count} exceeds limit")));
        }
        let mut tracks = Vec::with_capacity(track_count);
        for _ in 0..track_count {
            tracks.push(self.read_track(&headers, &mut channels)?);
        }

        Ok(Song { info, channels, headers, tracks })
    }

    fn read_shared_channel(&mut self) -> Result<Channel> {
        let id = self.read_i16()?.max(0) as u16;
        let bank = self.read_u8()?;
        let program = self.read_u8()?;
        let volume = self.read_u8()?;
        let balance = self.read_u8()?;
        let chorus = self.read_u8()?;
        let reverb = self.read_u8()?;
        let phaser = self.read_u8()?;
        let tremolo = self.read_u8()?;
        let name = self.read_u8_string()?;
        let param_count = self.read_i16()?;
        if param_count < 0 || param_count as usize > MAX_CHANNEL_PARAMS {
            return Err(err(format!("invalid channel parameter count {param_count}")));
        }
        for _ in 0..param_count {
            let _key = self.read_u8_string()?;
            let _val = self.read_i32_string()?;
        }
        Ok(Channel { id, name, bank, program, volume, balance, chorus, reverb, phaser, tremolo })
    }

    fn read_inline_channel(&mut self, channels: &mut Vec<Channel>) -> Result<(u16, bool, bool)> {
        let v10_flags = if !self.version.has_voices() { Some(self.read_u8()?) } else { None };
        let ch1 = self.read_u8()?;
        let _ch2 = self.read_u8()?;
        let bank = if ch1 == 9 { Channel::PERCUSSION_BANK } else { 0 };
        let program = self.read_u8()?;
        let volume = self.read_u8()?;
        let balance = self.read_u8()?;
        let chorus = self.read_u8()?;
        let reverb = self.read_u8()?;
        let phaser = self.read_u8()?;
        let tremolo = self.read_u8()?;
        let id = (channels.len() + 1) as u16;
        let name =
            if bank == Channel::PERCUSSION_BANK { "Drum Kit".to_string() } else { tg_model::gm::instrument_name(program).to_string() };
        channels.push(Channel { id, name, bank, program, volume, balance, chorus, reverb, phaser, tremolo });
        let (solo, mute) = match v10_flags {
            Some(f) => ((f & CHANNEL_SOLO_V10) != 0, (f & CHANNEL_MUTE_V10) != 0),
            None => (false, false),
        };
        Ok((id, solo, mute))
    }

    fn read_measure_header(&mut self, start: Tick, last: Option<&MeasureHeader>) -> Result<MeasureHeader> {
        let flags = self.read_u8()?;
        let time_signature =
            if (flags & MH_TIME_SIGNATURE) != 0 { self.read_time_signature()? } else { last.map(|h| h.time_signature).unwrap_or_default() };
        let tempo = if (flags & MH_TEMPO) != 0 {
            let bpm = f32::from(self.read_i16()?).clamp(Tempo::MIN_BPM, Tempo::MAX_BPM);
            Tempo::quarter(bpm)
        } else {
            last.map(|h| h.tempo).unwrap_or_default()
        };
        let repeat_open = (flags & MH_REPEAT_OPEN) != 0;
        let repeat_close = if (flags & MH_REPEAT_CLOSE) != 0 { self.read_i16()?.clamp(0, u8::MAX as i16) as u8 } else { 0 };
        let repeat_alternative = if (flags & MH_REPEAT_ALTERNATIVE) != 0 { u16::from(self.read_u8()?) } else { 0 };
        let marker =
            if (flags & MH_MARKER) != 0 { Some(Marker { title: self.read_u8_string()?, color: self.read_color()? }) } else { None };
        let triplet_feel = if (flags & MH_TRIPLET_FEEL) != 0 {
            match self.read_u8()? {
                2 => TripletFeel::Eighth,
                3 => TripletFeel::Sixteenth,
                _ => TripletFeel::None,
            }
        } else {
            last.map(|h| h.triplet_feel).unwrap_or_default()
        };
        Ok(MeasureHeader {
            start,
            time_signature,
            tempo,
            repeat_open,
            repeat_close,
            repeat_alternative,
            marker,
            triplet_feel,
            line_break: false,
        })
    }

    fn read_track(&mut self, headers: &[MeasureHeader], channels: &mut Vec<Channel>) -> Result<Track> {
        let flags = self.read_u8()?;
        let name = self.read_u8_string()?;
        let mut solo = false;
        let mut mute = false;
        if self.version.has_voices() {
            solo = (flags & TRACK_SOLO) != 0;
            mute = (flags & TRACK_MUTE) != 0;
        }
        let channel_id = if self.version.has_shared_channels() {
            self.read_i16()?.max(0) as u16
        } else {
            let (id, s, m) = self.read_inline_channel(channels)?;
            if !self.version.has_voices() {
                solo = s;
                mute = m;
            }
            id
        };

        let mut measures = Vec::with_capacity(headers.len());
        let mut last_clef = Clef::Treble;
        let mut last_key = 0i8;
        for h in headers {
            let m = self.read_measure(h, last_clef, last_key)?;
            last_clef = m.clef;
            last_key = m.key_signature;
            measures.push(m);
        }

        let string_count = usize::from(self.read_u8()?);
        let mut strings = Vec::with_capacity(string_count.min(Track::MAX_STRINGS));
        for i in 0..string_count {
            let value = self.read_u8()?;
            if i < Track::MAX_STRINGS {
                strings.push(GuitarString { value });
            }
        }

        let raw_offset = i16::from(self.read_i8()?);
        let offset = (TRACK_MIN_OFFSET + raw_offset).clamp(i16::from(i8::MIN), i16::from(i8::MAX)) as i8;
        let color = self.read_color()?;
        let lyrics = if (flags & TRACK_LYRICS) != 0 {
            let from = self.read_i16()?.max(1) as u32;
            let text = self.read_i32_string()?;
            Lyrics { from, text }
        } else {
            Lyrics { from: 1, text: String::new() }
        };

        Ok(Track { name, channel_id, strings, offset, color, solo, mute, max_fret: Track::DEFAULT_MAX_FRET, lyrics, measures })
    }

    fn read_measure(&mut self, header: &MeasureHeader, prev_clef: Clef, prev_key: i8) -> Result<Measure> {
        let flags = self.read_u8()?;
        let beats = if self.version.has_voices() { self.read_beats_v11(header)? } else { self.read_beats_v10(header)? };
        let clef = if (flags & MEASURE_CLEF) != 0 {
            match self.read_u8()? {
                2 => Clef::Bass,
                3 => Clef::Tenor,
                4 => Clef::Alto,
                _ => Clef::Treble,
            }
        } else {
            prev_clef
        };
        let key_signature = if (flags & MEASURE_KEY_SIGNATURE) != 0 { key_signature_read(i64::from(self.read_u8()?)) } else { prev_key };
        Ok(Measure { clef, key_signature, beats })
    }

    fn read_beats_v10(&mut self, header: &MeasureHeader) -> Result<Vec<Beat>> {
        let mut beats = Vec::new();
        let mut start = header.start;
        let mut dur = Duration::default();
        let mut vel = velocity::DEFAULT;
        let mut flags = BEAT_HAS_NEXT;
        while (flags & BEAT_HAS_NEXT) != 0 {
            if beats.len() >= MAX_BEATS_PER_MEASURE {
                return Err(err("too many beats in legacy measure"));
            }
            flags = self.read_u8()?;
            let mut beat = Beat::new(start);
            beat.voices[0].empty = false;
            if (flags & BEAT_NEXT_DURATION_V10) != 0 {
                dur = self.read_duration()?;
            }
            if (flags & BEAT_HAS_NOTES_V10) != 0 {
                beat.voices[0].notes = self.read_notes(&mut vel)?;
            }
            if (flags & BEAT_HAS_CHORD_V10) != 0 {
                beat.chord = Some(self.read_chord()?);
            }
            if (flags & BEAT_HAS_TEXT_V10) != 0 {
                beat.text = Some(self.read_u8_string()?);
            }
            beat.voices[0].duration = dur;
            start = start.saturating_add(dur.ticks());
            beats.push(beat);
        }
        Ok(beats)
    }

    fn read_beats_v11(&mut self, header: &MeasureHeader) -> Result<Vec<Beat>> {
        let mut beats = Vec::new();
        let mut current_start = header.start;
        let mut voice_start = [header.start; MAX_VOICES];
        let mut voice_dur = [Duration::default(); MAX_VOICES];
        let mut voice_vel = [velocity::DEFAULT; MAX_VOICES];
        let mut voice_flags = [0u8; MAX_VOICES];

        let mut flags = BEAT_HAS_NEXT;
        while (flags & BEAT_HAS_NEXT) != 0 {
            if beats.len() >= MAX_BEATS_PER_MEASURE {
                return Err(err("too many beats in legacy measure"));
            }
            flags = self.read_u8()?;

            // Advance current_start to the earliest voice end past current_start (TGBeatData.getCurrentStart).
            let mut min_next: Option<Tick> = None;
            for &vs in &voice_start {
                if vs > current_start {
                    min_next = Some(match min_next {
                        Some(m) => m.min(vs),
                        None => vs,
                    });
                }
            }
            if let Some(m) = min_next {
                current_start = m;
            }

            let mut beat = Beat::new(current_start);
            for i in 0..MAX_VOICES {
                let shift = i * 2;
                beat.voices[i].empty = true;
                if (flags & (BEAT_HAS_VOICE << shift)) != 0 {
                    if (flags & (BEAT_HAS_VOICE_CHANGES << shift)) != 0 {
                        voice_flags[i] = self.read_u8()?;
                    }
                    let vf = voice_flags[i];
                    if (vf & VOICE_NEXT_DURATION) != 0 {
                        voice_dur[i] = self.read_duration()?;
                    }
                    if (vf & VOICE_HAS_NOTES) != 0 {
                        beat.voices[i].notes = self.read_notes(&mut voice_vel[i])?;
                    }
                    if (vf & VOICE_DIRECTION_UP) != 0 {
                        beat.voices[i].direction = VoiceDirection::Up;
                    } else if (vf & VOICE_DIRECTION_DOWN) != 0 {
                        beat.voices[i].direction = VoiceDirection::Down;
                    }
                    beat.voices[i].duration = voice_dur[i];
                    voice_start[i] = voice_start[i].saturating_add(voice_dur[i].ticks());
                    beat.voices[i].empty = false;
                }
            }

            if (flags & BEAT_HAS_STROKE) != 0 {
                let direction = match self.read_u8()? {
                    1 => StrokeDirection::Up,
                    2 => StrokeDirection::Down,
                    _ => StrokeDirection::None,
                };
                let value = self.read_u8()?;
                beat.stroke = Stroke { direction, value };
            }
            if (flags & BEAT_HAS_CHORD) != 0 {
                beat.chord = Some(self.read_chord()?);
            }
            if (flags & BEAT_HAS_TEXT) != 0 {
                beat.text = Some(self.read_u8_string()?);
            }
            beats.push(beat);
        }
        Ok(beats)
    }

    fn read_notes(&mut self, vel: &mut u8) -> Result<Vec<Note>> {
        let mut notes = Vec::new();
        let mut flags = NOTE_HAS_NEXT;
        while (flags & NOTE_HAS_NEXT) != 0 {
            if notes.len() >= MAX_NOTES_PER_VOICE {
                return Err(err("too many notes in legacy voice"));
            }
            flags = self.read_u8()?;
            let fret = self.read_u8()?;
            let string = self.read_u8()?;
            let tied = (flags & NOTE_TIED) != 0;
            if (flags & NOTE_VELOCITY) != 0 {
                *vel = self.read_u8()?.min(127);
            }
            let effect = if (flags & NOTE_EFFECT) != 0 { self.read_note_effect()? } else { NoteEffect::default() };
            notes.push(Note { fret, string, velocity: *vel, tied, effect });
        }
        Ok(notes)
    }

    fn read_chord(&mut self) -> Result<Chord> {
        let count = usize::from(self.read_u8()?);
        let name = self.read_u8_string()?;
        let first_fret = self.read_u8()?;
        let mut strings = Vec::with_capacity(count.min(Track::MAX_STRINGS));
        for i in 0..count {
            let v = self.read_i8()?;
            if i < Track::MAX_STRINGS {
                strings.push((v >= 0).then_some(v as u8));
            }
        }
        Ok(Chord { name, first_fret, strings })
    }

    fn read_time_signature(&mut self) -> Result<TimeSignature> {
        let numerator = self.read_u8()?.max(1);
        let denom = self.read_duration()?;
        Ok(TimeSignature::new(numerator, denom.value))
    }

    fn read_duration(&mut self) -> Result<Duration> {
        let flags = self.read_u8()?;
        let dotted = (flags & DURATION_DOTTED) != 0;
        let double_dotted = (flags & DURATION_DOUBLE_DOTTED) != 0;
        let value = NoteValue::nearest(u32::from(self.read_u8()?));
        let division =
            if (flags & DURATION_TUPLET) != 0 { Division::sanitized(self.read_u8()?, self.read_u8()?) } else { Division::NORMAL };
        Ok(Duration { value, dotted, double_dotted, division })
    }

    fn read_note_effect(&mut self) -> Result<NoteEffect> {
        let h = self.read_header_bytes(3)?;
        let bend = if (h & EFF_BEND) != 0 {
            let count = usize::from(self.read_u8()?).min(MAX_POINTS);
            let mut points = Vec::with_capacity(count);
            for _ in 0..count {
                let pos = self.read_u8()?;
                let val = self.read_i8()?;
                points.push(CurvePoint::new(pos, val));
            }
            Some(Bend { points })
        } else {
            None
        };
        let tremolo_bar = if (h & EFF_TREMOLO_BAR) != 0 {
            let count = usize::from(self.read_u8()?).min(MAX_POINTS);
            let mut points = Vec::with_capacity(count);
            for _ in 0..count {
                let pos = self.read_u8()?;
                let raw = i16::from(self.read_u8()?) - TREMOLO_BAR_MAX_VALUE;
                points.push(CurvePoint::new(pos, raw.clamp(i16::from(i8::MIN), i16::from(i8::MAX)) as i8));
            }
            Some(TremoloBar { points })
        } else {
            None
        };
        let harmonic = if (h & EFF_HARMONIC) != 0 {
            let raw_kind = self.read_u8()?;
            let kind = match raw_kind {
                1 => HarmonicKind::Natural,
                2 => HarmonicKind::Artificial,
                3 => HarmonicKind::Tapped,
                4 => HarmonicKind::Pinch,
                5 => HarmonicKind::Semi,
                _ => HarmonicKind::Natural,
            };
            let data = if raw_kind != 1 { self.read_u8()? } else { 0 };
            Some(Harmonic { kind, data })
        } else {
            None
        };
        let grace = if (h & EFF_GRACE) != 0 {
            let gf = self.read_u8()?;
            let fret = self.read_u8()?;
            let duration = grace_duration_read(i64::from(self.read_u8()?));
            let vel = self.read_u8()?.min(127);
            let transition = match self.read_u8()? {
                1 => GraceTransition::Slide,
                2 => GraceTransition::Bend,
                3 => GraceTransition::Hammer,
                _ => GraceTransition::None,
            };
            Some(Grace { fret, duration, velocity: vel, transition, on_beat: (gf & GRACE_ON_BEAT) != 0, dead: (gf & GRACE_DEAD) != 0 })
        } else {
            None
        };
        let trill = if (h & EFF_TRILL) != 0 {
            let fret = self.read_u8()?;
            let duration = Duration::new(NoteValue::nearest(u32::from(self.read_u8()?)));
            Some(Trill { fret, duration })
        } else {
            None
        };
        let tremolo_picking = if (h & EFF_TREMOLO_PICKING) != 0 {
            let duration = Duration::new(NoteValue::nearest(u32::from(self.read_u8()?)));
            Some(TremoloPicking { duration })
        } else {
            None
        };
        let _ = QUARTER;
        Ok(NoteEffect {
            bend,
            tremolo_bar,
            harmonic,
            grace,
            trill,
            tremolo_picking,
            vibrato: (h & EFF_VIBRATO) != 0,
            dead_note: (h & EFF_DEAD) != 0,
            slide: ((h & EFF_SLIDE) != 0).then_some(Slide::Shift),
            hammer: (h & EFF_HAMMER) != 0,
            ghost_note: (h & EFF_GHOST) != 0,
            accentuated: (h & EFF_ACCENTUATED) != 0,
            heavy_accentuated: (h & EFF_HEAVY_ACCENTUATED) != 0,
            palm_mute: (h & EFF_PALM_MUTE) != 0,
            staccato: (h & EFF_STACCATO) != 0,
            tapping: (h & EFF_TAPPING) != 0,
            slapping: (h & EFF_SLAPPING) != 0,
            popping: (h & EFF_POPPING) != 0,
            fade_in: (h & EFF_FADE_IN) != 0,
            let_ring: self.version.has_let_ring() && (h & EFF_LET_RING) != 0,
        })
    }
}
