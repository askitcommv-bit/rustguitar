//! Byte-level reader for a Power Tab 1.7 body (everything after `ptab-4`).
//!
//! Counts and string lengths are checked before anything is allocated, and a
//! short read is an error rather than a zero. The field order is
//! `PTInputStream`.

use tg_model::TripletFeel;

const MAX_ITEMS: usize = 100_000;
const MAX_STRING: usize = 1 << 20;
const MAX_SECTION: usize = 4_096;

#[derive(Debug, thiserror::Error)]
pub enum PtbError {
    #[error("not a Power Tab 1.7 file")]
    NotPtb,
    #[error("unexpected end of Power Tab file at byte {offset}")]
    Eof { offset: usize },
    #[error("invalid Power Tab file at byte {offset}: {reason}")]
    Invalid { offset: usize, reason: String },
}

pub struct File {
    pub info: Info,
    pub guitar: Score,
    pub bass: Score,
}

pub struct Info {
    pub name: String,
    pub artist: String,
    pub album: String,
    pub author: String,
    pub copyright: String,
    pub writer: String,
    pub transcriber: String,
    pub comments: String,
}

pub struct Score {
    pub infos: Vec<TrackInfo>,
    pub sections: Vec<Section>,
}

pub struct TrackInfo {
    pub number: u8,
    pub name: String,
    pub instrument: u8,
    pub volume: u8,
    pub balance: u8,
    pub reverb: u8,
    pub chorus: u8,
    pub tremolo: u8,
    pub phaser: u8,
    pub capo: u8,
    pub strings: Vec<u8>,
}

#[derive(Clone)]
pub struct Section {
    pub staffs: usize,
    pub positions: Vec<Position>,
}

#[derive(Clone)]
pub struct Position {
    pub number: u8,
    pub components: Vec<Component>,
}

#[derive(Clone)]
pub enum Component {
    Bar(Bar),
    GuitarIn { staff: u8, info: u8 },
    Tempo { bpm: u16, feel: TripletFeel },
    Beat(Beat),
}

#[derive(Clone)]
pub struct Bar {
    pub numerator: i32,
    pub denominator: i32,
    pub repeat_start: bool,
    pub repeat_close: i32,
}

#[derive(Clone)]
pub struct Beat {
    pub staff: u8,
    pub voice: u8,
    pub duration: u8,
    pub dotted: bool,
    pub double_dotted: bool,
    pub vibrato: bool,
    pub grace: bool,
    pub arpeggio_up: bool,
    pub arpeggio_down: bool,
    pub enters: u8,
    pub times: u8,
    pub multi_bar_rest: u16,
    pub notes: Vec<PtbNote>,
}

#[derive(Clone)]
pub struct PtbNote {
    pub string: u8,
    pub value: u8,
    pub tied: bool,
    pub dead: bool,
    pub slide: bool,
    pub bend: u8,
}

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn invalid(&self, reason: impl Into<String>) -> PtbError {
        PtbError::Invalid { offset: self.pos, reason: reason.into() }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], PtbError> {
        if n > self.data.len() - self.pos {
            return Err(PtbError::Eof { offset: self.pos });
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    fn u8(&mut self) -> Result<u8, PtbError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, PtbError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn i32(&mut self) -> Result<i32, PtbError> {
        let b = self.take(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn bool(&mut self) -> Result<bool, PtbError> {
        Ok(self.u8()? > 0)
    }

    fn skip(&mut self, n: usize) -> Result<(), PtbError> {
        self.take(n).map(|_| ())
    }

    fn bytes_string(&mut self, len: usize) -> Result<String, PtbError> {
        if len > MAX_STRING {
            return Err(self.invalid(format!("string length {len}")));
        }
        Ok(self.take(len)?.iter().map(|&c| c as char).collect())
    }

    /// Length byte, or a short when the byte is `0xFF`.
    fn string(&mut self) -> Result<String, PtbError> {
        let n = self.u8()? as usize;
        let n = if n < 0xFF { n } else { self.u16()? as usize };
        self.bytes_string(n)
    }

    /// Item count. A non-zero count is followed by a header short; `0xFFFF`
    /// then carries a version short (must be 1) and a raw-length string.
    fn header_items(&mut self) -> Result<usize, PtbError> {
        let n = self.u16()? as usize;
        if n > MAX_ITEMS {
            return Err(self.invalid(format!("{n} items")));
        }
        if n != 0 {
            let header = self.u16()?;
            if header == 0xFFFF {
                if self.u16()? != 1 {
                    return Err(self.invalid("unsupported item header"));
                }
                let len = self.u16()? as usize;
                let _ = self.bytes_string(len)?;
            }
        }
        Ok(n)
    }
}

pub fn parse(bytes: &[u8]) -> Result<File, PtbError> {
    let mut c = Cursor { data: bytes, pos: 0 };
    let info = read_info(&mut c)?;
    let guitar = read_score(&mut c)?;
    let bass = read_score(&mut c)?;
    Ok(File { info, guitar, bass })
}

fn read_info(c: &mut Cursor<'_>) -> Result<Info, PtbError> {
    let mut info = Info {
        name: String::new(),
        artist: String::new(),
        album: String::new(),
        author: String::new(),
        copyright: String::new(),
        writer: String::new(),
        transcriber: String::new(),
        comments: String::new(),
    };
    match c.u8()? {
        0 => {
            c.skip(1)?;
            info.name = c.string()?;
            info.artist = c.string()?;
            match c.u8()? {
                0 => {
                    c.skip(1)?; // album type
                    info.album = c.string()?;
                    c.u16()?; // year
                    c.bool()?;
                }
                1 => {
                    info.album = c.string()?;
                    c.bool()?;
                }
                2 => {
                    info.album = c.string()?;
                    c.u16()?;
                    c.u16()?;
                    c.u16()?;
                }
                _ => return Err(c.invalid("release type")),
            }
            if c.u8()? == 0 {
                info.author = c.string()?;
                let _lyricist = c.string()?;
            }
            info.writer = c.string()?;
            let guitar = c.string()?;
            let bass = c.string()?;
            info.transcriber = join(&guitar, &bass);
            info.copyright = c.string()?;
            let lyrics = c.string()?;
            let guitar_notes = c.string()?;
            let bass_notes = c.string()?;
            info.comments = [guitar_notes, bass_notes, lyrics].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
        }
        1 => {
            info.name = c.string()?;
            info.album = c.string()?;
            c.u16()?; // style
            c.u8()?; // level
            info.author = c.string()?;
            info.comments = c.string()?;
            info.copyright = c.string()?;
        }
        _ => return Err(c.invalid("classification")),
    }
    Ok(info)
}

fn join(a: &str, b: &str) -> String {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => String::new(),
        (false, true) => a.to_string(),
        (true, false) => b.to_string(),
        (false, false) => format!("{a} - {b}"),
    }
}

fn read_score(c: &mut Cursor<'_>) -> Result<Score, PtbError> {
    let mut score = Score { infos: Vec::new(), sections: Vec::new() };
    let n = c.header_items()?;
    for j in 0..n {
        score.infos.push(read_track_info(c)?);
        if j + 1 < n {
            c.u16()?;
        }
    }
    skip_items(c, skip_chord)?;
    skip_items(c, skip_floating)?;
    let n = c.header_items()?;
    for j in 0..n {
        read_guitar_in(c, &mut score)?;
        if j + 1 < n {
            c.u16()?;
        }
    }
    let n = c.header_items()?;
    for j in 0..n {
        read_tempo(c, &mut score)?;
        if j + 1 < n {
            c.u16()?;
        }
    }
    skip_items(c, skip_dynamic)?;
    skip_items(c, skip_symbol)?;
    let n = c.header_items()?;
    for j in 0..n {
        let section = section_mut(&mut score, j)?;
        read_section(c, section)?;
        if j + 1 < n {
            c.u16()?;
        }
    }
    Ok(score)
}

fn skip_items(c: &mut Cursor<'_>, skip_one: fn(&mut Cursor<'_>) -> Result<(), PtbError>) -> Result<(), PtbError> {
    let n = c.header_items()?;
    for j in 0..n {
        skip_one(c)?;
        if j + 1 < n {
            c.u16()?;
        }
    }
    Ok(())
}

fn read_track_info(c: &mut Cursor<'_>) -> Result<TrackInfo, PtbError> {
    let number = c.u8()?;
    let name = c.string()?;
    let instrument = c.u8()?;
    let volume = c.u8()?;
    let balance = c.u8()?;
    let reverb = c.u8()?;
    let chorus = c.u8()?;
    let tremolo = c.u8()?;
    let phaser = c.u8()?;
    let capo = c.u8()?;
    let _tuning_name = c.string()?;
    c.u8()?; // notation offset, display only
    let count = c.u8()? as usize;
    if count > tg_model::Track::MAX_STRINGS {
        return Err(c.invalid(format!("{count} strings")));
    }
    let mut strings = Vec::with_capacity(count);
    for _ in 0..count {
        strings.push(c.u8()?);
    }
    Ok(TrackInfo { number, name, instrument, volume, balance, reverb, chorus, tremolo, phaser, capo, strings })
}

fn section_mut(score: &mut Score, index: usize) -> Result<&mut Section, PtbError> {
    if index > MAX_SECTION {
        return Err(PtbError::Invalid { offset: 0, reason: format!("section {index}") });
    }
    while score.sections.len() <= index {
        score.sections.push(Section { staffs: 0, positions: Vec::new() });
    }
    Ok(&mut score.sections[index])
}

fn position_mut(section: &mut Section, number: u8) -> &mut Position {
    if let Some(i) = section.positions.iter().position(|p| p.number == number) {
        return &mut section.positions[i];
    }
    section.positions.push(Position { number, components: Vec::new() });
    section.positions.last_mut().unwrap()
}

fn read_guitar_in(c: &mut Cursor<'_>, score: &mut Score) -> Result<(), PtbError> {
    let section = c.u16()? as usize;
    let staff = c.u8()?;
    let position = c.u8()?;
    c.skip(1)?;
    let info = c.u8()?;
    let section = section_mut(score, section)?;
    position_mut(section, position).components.push(Component::GuitarIn { staff, info });
    Ok(())
}

fn read_tempo(c: &mut Cursor<'_>, score: &mut Score) -> Result<(), PtbError> {
    let section = c.u16()? as usize;
    let position = c.u8()?;
    let bpm = c.u16()?;
    let data = c.u16()?;
    let _description = c.string()?;
    let feel = if data & 0x01 != 0 {
        TripletFeel::Eighth
    } else if data & 0x02 != 0 {
        TripletFeel::Sixteenth
    } else {
        TripletFeel::None
    };
    if bpm > 0 {
        let section = section_mut(score, section)?;
        position_mut(section, position).components.push(Component::Tempo { bpm, feel });
    }
    Ok(())
}

fn read_section(c: &mut Cursor<'_>, section: &mut Section) -> Result<(), PtbError> {
    c.skip(16)?; // rectangle
    let last_bar = c.u8()?;
    c.skip(4)?;
    read_barline(c, section)?;
    let n = c.header_items()?;
    for j in 0..n {
        skip_direction(c)?;
        if j + 1 < n {
            c.u16()?;
        }
    }
    skip_items(c, skip_chord_text)?;
    skip_items(c, skip_rhythm)?;
    let staffs = c.header_items()?;
    section.staffs = staffs;
    for s in 0..staffs {
        read_staff(c, s, section)?;
        if s + 1 < staffs {
            c.u16()?;
        }
    }
    let n = c.header_items()?;
    for j in 0..n {
        read_barline(c, section)?;
        if j + 1 < n {
            c.u16()?;
        }
    }
    let close = if last_bar >> 5 == 4 { i32::from(last_bar) - 128 } else { 0 };
    let next = section.positions.iter().map(|p| u16::from(p.number) + 1).max().unwrap_or(0).min(255) as u8;
    position_mut(section, next).components.push(Component::Bar(Bar {
        numerator: 0,
        denominator: 0,
        repeat_start: false,
        repeat_close: close,
    }));
    Ok(())
}

fn read_staff(c: &mut Cursor<'_>, staff: usize, section: &mut Section) -> Result<(), PtbError> {
    c.skip(5)?;
    for voice in 0..2 {
        let n = c.header_items()?;
        for j in 0..n {
            read_position(c, staff as u8, voice, section)?;
            if j + 1 < n {
                c.u16()?;
            }
        }
    }
    Ok(())
}

fn read_position(c: &mut Cursor<'_>, staff: u8, voice: u8, section: &mut Section) -> Result<(), PtbError> {
    let position = c.u8()?;
    let mut beaming = c.u8()? as i32;
    if beaming - 128 >= 0 {
        beaming -= 128;
    }
    c.u8()?;
    let data1 = c.u8()?;
    c.u8()?;
    let data3 = c.u8()?;
    let duration = c.u8()?;
    let mut multi = 1u16;
    let complex = c.u8()? as usize;
    if complex > MAX_ITEMS {
        return Err(c.invalid("complex count"));
    }
    for _ in 0..complex {
        let count = c.u16()?;
        c.u8()?;
        let kind = c.u8()?;
        if kind & 0x08 != 0 {
            multi = count;
        }
    }
    let mut beat = Beat {
        staff,
        voice,
        duration,
        dotted: data1 & 0x01 != 0,
        double_dotted: data1 & 0x02 != 0,
        vibrato: data1 & 0x08 != 0 || data1 & 0x10 != 0,
        grace: data3 & 0x01 != 0,
        arpeggio_up: data1 & 0x20 != 0,
        arpeggio_down: data1 & 0x40 != 0,
        enters: ((beaming - beaming % 8) / 8 + 1) as u8,
        times: (beaming % 8 + 1) as u8,
        multi_bar_rest: 1,
        notes: Vec::new(),
    };
    let n = c.header_items()?;
    for j in 0..n {
        beat.notes.push(read_note(c)?);
        if j + 1 < n {
            c.u16()?;
        }
    }
    beat.multi_bar_rest = if n == 0 { multi } else { 1 };
    position_mut(section, position).components.push(Component::Beat(beat));
    Ok(())
}

fn read_note(c: &mut Cursor<'_>) -> Result<PtbNote, PtbError> {
    let position = c.u8()?;
    let simple = c.u16()?;
    let symbols = c.u8()? as usize;
    if symbols > 64 {
        return Err(c.invalid("note symbols"));
    }
    let mut bend = 0u8;
    let mut slide = false;
    for _ in 0..symbols {
        c.u8()?;
        c.u8()?;
        let data3 = c.u8()?;
        let data4 = c.u8()?;
        if data4 == 101 {
            bend = data3 / 16 + 1;
        }
        if data4 == 100 {
            slide = true;
        }
    }
    Ok(PtbNote {
        value: position & 0x1F,
        string: ((position & 0xE0) >> 5) + 1,
        tied: simple & 0x01 != 0,
        dead: simple & 0x02 != 0,
        slide,
        bend,
    })
}

fn read_barline(c: &mut Cursor<'_>, section: &mut Section) -> Result<(), PtbError> {
    let position = c.u8()?;
    let kind = c.u8()?;
    c.u8()?; // key signature byte; the Java parser discards it too
    let data = c.i32()?;
    c.u8()?; // measure pulses
    c.u8()?;
    let _rehearsal = c.string()?;
    let top = (data >> 24) & 0xFF;
    let numerator = (top - top % 8) / 8 + 1;
    let denominator = 1i32 << (top % 8);
    let bar =
        Bar { numerator, denominator, repeat_start: kind >> 5 == 3, repeat_close: if kind >> 5 == 4 { i32::from(kind) - 128 } else { 0 } };
    position_mut(section, position).components.push(Component::Bar(bar));
    Ok(())
}

fn skip_direction(c: &mut Cursor<'_>) -> Result<(), PtbError> {
    c.u8()?;
    let n = c.u8()? as usize;
    if n > 256 {
        return Err(c.invalid("directions"));
    }
    c.skip(n * 2)
}

fn skip_chord(c: &mut Cursor<'_>) -> Result<(), PtbError> {
    c.u16()?;
    c.u8()?;
    c.u16()?;
    c.u8()?;
    c.u8()?;
    let n = c.u8()? as usize;
    if n > 25 {
        return Err(c.invalid("chord strings"));
    }
    c.skip(n)
}

fn skip_floating(c: &mut Cursor<'_>) -> Result<(), PtbError> {
    c.string()?;
    c.skip(16)?;
    c.u8()?;
    skip_font(c)
}

fn skip_font(c: &mut Cursor<'_>) -> Result<(), PtbError> {
    c.string()?;
    c.i32()?;
    c.i32()?;
    c.bool()?;
    c.bool()?;
    c.bool()?;
    c.i32()?;
    Ok(())
}

fn skip_dynamic(c: &mut Cursor<'_>) -> Result<(), PtbError> {
    c.u16()?;
    c.u8()?;
    c.u8()?;
    c.u16()?;
    Ok(())
}

fn skip_symbol(c: &mut Cursor<'_>) -> Result<(), PtbError> {
    c.u16()?;
    c.u8()?;
    c.i32()?;
    Ok(())
}

fn skip_chord_text(c: &mut Cursor<'_>) -> Result<(), PtbError> {
    c.u8()?;
    c.u16()?;
    c.u8()?;
    c.u16()?;
    c.u8()?;
    Ok(())
}

fn skip_rhythm(c: &mut Cursor<'_>) -> Result<(), PtbError> {
    c.u8()?;
    c.u8()?;
    c.i32()?;
    Ok(())
}
