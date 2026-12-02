//! Standard MIDI File chunk and event parsing (port of TuxGuitar's
//! `MidiFileReader`).
//!
//! The reader is fully bounds-checked: every read goes through [`Reader`],
//! which returns `None` instead of reading past the end of its slice. A
//! malformed or truncated *track* ends that track (the events read so far are
//! kept, which recovers most of a damaged file); only a broken *header* is a
//! hard error.
//!
//! Differences from the Java reader (bugs fixed):
//! - SMPTE divisions were always rejected: Java negated the unsigned high byte
//!   (`-(0xE8)` = -232) instead of sign-extending it, so no frame rate ever
//!   matched. Here the byte is read as `i8` and SMPTE files are accepted.
//! - Java padded unknown chunks to an even length (an IFF/RIFF rule that SMF
//!   does not have), misaligning every chunk after an odd-length alien chunk.
//! - Java read events past a track's declared length (into the next chunk)
//!   and could allocate a sysex/meta buffer of any declared size. Here each
//!   track is parsed from its own slice only, and data lengths are bounded by
//!   the bytes actually present.
//! - Format 0 files with more than one track and files declaring zero tracks
//!   are tolerated instead of rejected; tracks missing from a truncated file
//!   are simply absent.
//! - RIFF-wrapped files (`.rmi`, `RIFF....RMID` with a `data` chunk) are
//!   unwrapped.

use crate::MidiImportError;

/// Absolute tick positions saturate here. Keeps every later conversion
/// (`tick * QUARTER`) far away from `i64` overflow; such files would be
/// thousands of hours long anyway.
pub const MAX_TICK: u64 = 1 << 40;
/// Track chunks parsed at most.
const MAX_TRACKS: usize = 1024;
/// Events kept at most over the whole file.
const MAX_EVENTS: usize = 4_000_000;

/// Time base of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timing {
    /// Ticks per quarter note (always > 0).
    Ppq(u16),
    /// SMPTE: `fps` is 24, 25, 29 (= 29.97 drop frame) or 30, `subframes`
    /// ticks per frame (always > 0).
    Smpte { fps: u8, subframes: u8 },
}

/// A parsed SMF: one event list per track chunk, each sorted by tick.
#[derive(Clone, Debug, PartialEq)]
pub struct Smf {
    pub format: u16,
    pub timing: Timing,
    pub tracks: Vec<Vec<Event>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// Absolute tick from the start of the track (saturates at [`MAX_TICK`]).
    pub tick: u64,
    pub kind: EventKind,
}

/// The events the importer uses. Everything else (aftertouch, pitch bend,
/// sysex, unknown meta events) is skipped while parsing.
#[derive(Clone, Debug, PartialEq)]
pub enum EventKind {
    /// Note-on with velocity 0 is reported as a note-off.
    NoteOff {
        channel: u8,
        key: u8,
    },
    /// Velocity is always > 0.
    NoteOn {
        channel: u8,
        key: u8,
        velocity: u8,
    },
    ProgramChange {
        channel: u8,
        program: u8,
    },
    ControlChange {
        channel: u8,
        controller: u8,
        value: u8,
    },
    /// Microseconds per quarter note.
    Tempo(u32),
    /// `denominator_pow`: the denominator is `2^denominator_pow`.
    TimeSignature {
        numerator: u8,
        denominator_pow: u8,
    },
    KeySignature {
        sharps: i8,
        minor: bool,
    },
    Text(String),
    Copyright(String),
    TrackName(String),
    Marker(String),
    EndOfTrack,
}

/// True if the bytes start like a Standard MIDI File (plain or RIFF-wrapped).
pub fn is_smf(bytes: &[u8]) -> bool {
    unwrap_riff(bytes).starts_with(b"MThd")
}

/// Return the SMF payload of an RMID (`.rmi`) container, or `bytes` itself.
fn unwrap_riff(bytes: &[u8]) -> &[u8] {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"RMID" {
        return bytes;
    }
    let mut r = Reader::new(&bytes[12..]);
    while let (Some(id), Some(len)) = (r.take(4), r.u32_le()) {
        let len = len as usize;
        if id == b"data" {
            let avail = r.remaining().min(len);
            return r.take(avail).unwrap_or(&[]);
        }
        // RIFF chunks are padded to an even size.
        if r.take(len.saturating_add(len & 1)).is_none() {
            break;
        }
    }
    bytes
}

/// Parse a Standard MIDI File.
pub fn parse(bytes: &[u8]) -> Result<Smf, MidiImportError> {
    let bytes = unwrap_riff(bytes);
    let mut r = Reader::new(bytes);
    if r.take(4) != Some(b"MThd".as_slice()) {
        return Err(MidiImportError::NotMidi);
    }
    let header_len = r.u32_be().ok_or(MidiImportError::Truncated)? as usize;
    if header_len < 6 {
        return Err(MidiImportError::Corrupt("header chunk shorter than 6 bytes"));
    }
    let header = r.take(header_len).ok_or(MidiImportError::Truncated)?;
    let mut h = Reader::new(header);
    let (Some(format), Some(declared_tracks), Some(division)) = (h.u16_be(), h.u16_be(), h.u16_be()) else {
        return Err(MidiImportError::Truncated);
    };
    match format {
        0 | 1 => {}
        // Format 2 (independent sequential patterns) has no common timeline;
        // TuxGuitar rejects it too.
        _ => return Err(MidiImportError::UnsupportedFormat(format)),
    }
    let timing = if division & 0x8000 != 0 {
        let fps = (-((division >> 8) as u8 as i8) as i16) as u8;
        let subframes = (division & 0xFF) as u8;
        if !matches!(fps, 24 | 25 | 29 | 30) || subframes == 0 {
            return Err(MidiImportError::InvalidDivision);
        }
        Timing::Smpte { fps, subframes }
    } else {
        // Java divided by zero here.
        if division == 0 {
            return Err(MidiImportError::InvalidDivision);
        }
        Timing::Ppq(division)
    };

    let mut tracks = Vec::new();
    let mut event_budget = MAX_EVENTS;
    let wanted = (declared_tracks as usize).min(MAX_TRACKS);
    'chunks: while tracks.len() < wanted {
        // Find the next MTrk chunk, skipping alien chunks.
        let data = loop {
            let (Some(id), Some(len)) = (r.take(4), r.u32_be()) else {
                break 'chunks;
            };
            let len = len as usize;
            if id == b"MTrk" {
                // A declared length past the end of the file is clamped: the
                // track is parsed from whatever bytes are present.
                let avail = r.remaining().min(len);
                break r.take(avail).unwrap_or(&[]);
            }
            if r.take(len).is_none() {
                break 'chunks;
            }
        };
        tracks.push(parse_track(data, &mut event_budget));
    }
    if tracks.is_empty() {
        return Err(MidiImportError::NoTracks);
    }
    Ok(Smf { format, timing, tracks })
}

/// Parse the events of one track chunk. Stops at End Of Track, at the end of
/// the data, or at the first malformed / truncated event.
fn parse_track(data: &[u8], budget: &mut usize) -> Vec<Event> {
    let mut r = Reader::new(data);
    let mut events = Vec::new();
    let mut tick: u64 = 0;
    let mut running: Option<u8> = None;
    while !r.is_empty() && *budget > 0 {
        let Some(delta) = r.vlq() else { break };
        tick = tick.saturating_add(delta as u64).min(MAX_TICK);
        let Some(byte) = r.u8() else { break };
        let (status, first_data) = if byte < 0x80 {
            // Running status; a data byte without a previous status is
            // corrupt (Java aborted the whole file, we end the track).
            match running {
                Some(s) => (s, Some(byte)),
                None => break,
            }
        } else {
            (byte, None)
        };
        let kind = match status {
            0x80..=0xEF => {
                if first_data.is_none() {
                    running = Some(status);
                }
                let Some(d1) = first_data.or_else(|| r.u8()) else {
                    break;
                };
                let d1 = d1 & 0x7F;
                let channel = status & 0x0F;
                let command = status & 0xF0;
                let d2 = if matches!(command, 0xC0 | 0xD0) {
                    0
                } else {
                    match r.u8() {
                        Some(b) => b & 0x7F,
                        None => break,
                    }
                };
                match command {
                    0x80 => Some(EventKind::NoteOff { channel, key: d1 }),
                    0x90 if d2 == 0 => Some(EventKind::NoteOff { channel, key: d1 }),
                    0x90 => Some(EventKind::NoteOn { channel, key: d1, velocity: d2 }),
                    0xB0 => Some(EventKind::ControlChange { channel, controller: d1, value: d2 }),
                    0xC0 => Some(EventKind::ProgramChange { channel, program: d1 }),
                    _ => None, // aftertouch, channel pressure, pitch bend
                }
            }
            0xF0 | 0xF7 => {
                running = None;
                let Some(len) = r.vlq() else { break };
                if r.take(len as usize).is_none() {
                    break;
                }
                None
            }
            0xFF => {
                running = None;
                let (Some(kind), Some(len)) = (r.u8(), r.vlq()) else {
                    break;
                };
                let Some(payload) = r.take(len as usize) else {
                    break;
                };
                let event = parse_meta(kind, payload);
                if event == Some(EventKind::EndOfTrack) {
                    events.push(Event { tick, kind: EventKind::EndOfTrack });
                    *budget -= 1;
                    break;
                }
                event
            }
            // System common messages do not belong in a file; skip their
            // data bytes so parsing stays aligned. They cancel running status.
            0xF1 | 0xF3 => {
                running = None;
                if r.take(1).is_none() {
                    break;
                }
                None
            }
            0xF2 => {
                running = None;
                if r.take(2).is_none() {
                    break;
                }
                None
            }
            0xF4..=0xF6 => {
                running = None;
                None
            }
            // Real-time bytes (0xF8..=0xFE) carry no data.
            _ => None,
        };
        if let Some(kind) = kind {
            events.push(Event { tick, kind });
            *budget -= 1;
        }
    }
    events
}

fn parse_meta(kind: u8, d: &[u8]) -> Option<EventKind> {
    match kind {
        0x01 => Some(EventKind::Text(decode_text(d))),
        0x02 => Some(EventKind::Copyright(decode_text(d))),
        0x03 => Some(EventKind::TrackName(decode_text(d))),
        0x06 => Some(EventKind::Marker(decode_text(d))),
        0x2F => Some(EventKind::EndOfTrack),
        0x51 if d.len() >= 3 => Some(EventKind::Tempo(((d[0] as u32) << 16) | ((d[1] as u32) << 8) | d[2] as u32)),
        0x58 if d.len() >= 2 => Some(EventKind::TimeSignature { numerator: d[0], denominator_pow: d[1] }),
        0x59 if d.len() >= 2 => Some(EventKind::KeySignature { sharps: d[0] as i8, minor: d[1] != 0 }),
        _ => None,
    }
}

/// Text meta events have no declared encoding: use UTF-8 when valid and fall
/// back to Latin-1 (the most common legacy encoding) instead of Java's lossy
/// UTF-8 decoding, which turned accented names into U+FFFD.
fn decode_text(d: &[u8]) -> String {
    let d = match d.iter().rposition(|&b| b != 0) {
        Some(end) => &d[..=end],
        None => &[],
    };
    match std::str::from_utf8(d) {
        Ok(s) => s.trim().to_string(),
        Err(_) => d.iter().map(|&b| b as char).collect::<String>().trim().to_string(),
    }
}

/// Bounds-checked big-endian reader.
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    fn is_empty(&self) -> bool {
        self.remaining() == 0
    }

    fn u8(&mut self) -> Option<u8> {
        let b = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let s = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(s)
    }

    fn u16_be(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }

    fn u32_be(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u32_le(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Variable-length quantity, at most 4 bytes (28 bits).
    fn vlq(&mut self) -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..4 {
            let b = self.u8()?;
            v = (v << 7) | (b & 0x7F) as u32;
            if b & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vlq_limits() {
        assert_eq!(Reader::new(&[0x00]).vlq(), Some(0));
        assert_eq!(Reader::new(&[0x81, 0x00]).vlq(), Some(128));
        assert_eq!(Reader::new(&[0xFF, 0xFF, 0xFF, 0x7F]).vlq(), Some(0x0FFF_FFFF));
        assert_eq!(Reader::new(&[0xFF, 0xFF, 0xFF, 0xFF, 0x7F]).vlq(), None);
        assert_eq!(Reader::new(&[0x81]).vlq(), None);
    }

    #[test]
    fn smpte_division_is_sign_extended() {
        // 0xE7 = -25 fps, 40 subframes
        let mut f = b"MThd\0\0\0\x06\0\0\0\x01\xE7\x28".to_vec();
        f.extend_from_slice(b"MTrk\0\0\0\x04\0\xFF\x2F\0");
        let smf = parse(&f).unwrap();
        assert_eq!(smf.timing, Timing::Smpte { fps: 25, subframes: 40 });
        assert_eq!(smf.tracks.len(), 1);
    }

    #[test]
    fn odd_alien_chunk_is_not_padded() {
        let mut f = b"MThd\0\0\0\x06\0\0\0\x01\x01\xE0".to_vec();
        f.extend_from_slice(b"XYZW\0\0\0\x03abc");
        f.extend_from_slice(b"MTrk\0\0\0\x08\0\x90\x3C\x40\x10\x80\x3C\0");
        let smf = parse(&f).unwrap();
        assert_eq!(smf.tracks[0].len(), 2);
    }

    #[test]
    fn rmid_wrapper() {
        let mut smf = b"MThd\0\0\0\x06\0\0\0\x01\x01\xE0".to_vec();
        smf.extend_from_slice(b"MTrk\0\0\0\x04\0\xFF\x2F\0");
        let mut f = b"RIFF".to_vec();
        f.extend_from_slice(&((smf.len() + 12) as u32).to_le_bytes());
        f.extend_from_slice(b"RMIDdata");
        f.extend_from_slice(&(smf.len() as u32).to_le_bytes());
        f.extend_from_slice(&smf);
        assert!(is_smf(&f));
        assert_eq!(parse(&f).unwrap().tracks.len(), 1);
    }

    #[test]
    fn latin1_fallback() {
        assert_eq!(decode_text(&[b'C', 0xE9, b'u', 0]), "C\u{e9}u");
        assert_eq!(decode_text("Été".as_bytes()), "Été");
    }
}
