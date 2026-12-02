//! Guitar Pro 3/4/5 reader.
//!
//! GP3, GP4 and GP5 are one binary format that grew field by field, so
//! instead of three near-identical copies (as in TuxGuitar's
//! `GP3InputStream`/`GP4InputStream`/`GP5InputStream`) a single [`Parser`]
//! is parametrised by [`GtpVersion`] and branches only where the layout
//! differs. This module reads the song-level structure (info, channels,
//! measure headers, tracks); [`body`] reads measures, beats, notes and
//! effects.

mod body;

use tg_model::{
    Channel, Clef, Color, GuitarString, Lyrics, MAX_VOICES, Marker, MeasureHeader, NoteValue, Song, Tempo, TimeSignature, Track,
    TripletFeel,
};

use crate::codec::{GP_CHANNELS, GP_MAX_STRINGS, MAX_MEASURES, MAX_TRACKS, key_from_gp, mixer_from_gp};
use crate::cursor::Cursor;
use crate::error::Result;
use crate::version::{GtpVersion, read_version};

const MAX_COMMENT_LINES: usize = 4_096;

/// Read a complete song.
pub(crate) fn read_song(data: &[u8]) -> Result<Song> {
    let mut c = Cursor::new(data);
    let v = read_version(&mut c)?;
    Parser::new(c, v).song()
}

/// One entry of the 64-channel MIDI table stored in the file header.
#[derive(Clone, Copy, Default)]
struct GpChannel {
    program: i32,
    volume: i8,
    balance: i8,
    chorus: i8,
    reverb: i8,
    phaser: i8,
    tremolo: i8,
}

/// Per-track state needed while reading measures.
struct TrackState {
    string_count: usize,
    clef: Clef,
    /// Last fret read per voice and string, to resolve tied notes.
    last_fret: [[Option<u8>; GP_MAX_STRINGS]; MAX_VOICES],
}

struct Parser<'a> {
    c: Cursor<'a>,
    v: GtpVersion,
    song: Song,
    /// Key signature per measure (GP stores it on the measure header).
    key_signatures: Vec<i8>,
    /// GP3/4 store the triplet feel once for the whole song.
    triplet_feel: TripletFeel,
    gp_channels: Vec<GpChannel>,
    /// (GP channel index, percussion) -> model channel id.
    channel_ids: Vec<(usize, bool, u16)>,
    tracks: Vec<TrackState>,
    /// Running tempo, changed by mix tables.
    tempo: Tempo,
}

impl<'a> Parser<'a> {
    fn new(c: Cursor<'a>, v: GtpVersion) -> Self {
        Parser {
            c,
            v,
            song: Song::empty(),
            key_signatures: Vec::new(),
            triplet_feel: TripletFeel::None,
            gp_channels: Vec::new(),
            channel_ids: Vec::new(),
            tracks: Vec::new(),
            tempo: Tempo::default(),
        }
    }

    fn gp5(&self) -> bool {
        self.v.major() == 5
    }

    fn song(mut self) -> Result<Song> {
        self.info()?;
        if !self.gp5() {
            self.triplet_feel = if self.c.u8()? == 1 { TripletFeel::Eighth } else { TripletFeel::None };
        }
        let mut lyric_track = 0;
        let mut lyrics = default_lyrics();
        if self.v.major() >= 4 {
            lyric_track = self.c.i32()?;
            lyrics = self.lyrics()?;
        }
        if self.gp5() {
            self.page_setup()?;
        }
        let tempo = self.c.i32()?;
        if tempo > 0 {
            self.tempo = Tempo::quarter(tempo as f32);
        }
        if self.v.is_510() {
            self.c.skip(1)?; // hide tempo
        }
        let key = key_from_gp(self.c.i8()?);
        self.c.skip(3)?;
        if self.v.major() >= 4 {
            self.c.skip(1)?; // octave
        }
        self.channels()?;
        if self.gp5() {
            self.c.skip(42)?; // musical directions + master reverb
        }
        let measure_count = self.c.count(MAX_MEASURES, 1, "measure")?;
        let track_count = self.c.count(MAX_TRACKS, 1, "track")?;

        self.measure_headers(measure_count, key)?;
        self.read_tracks(track_count, lyric_track, lyrics)?;
        self.measures()?;
        self.song.normalize();
        Ok(self.song)
    }

    fn info(&mut self) -> Result<()> {
        let c = &mut self.c;
        let info = &mut self.song.info;
        info.name = c.string_byte_size_of_int()?;
        c.string_byte_size_of_int()?; // subtitle (no model field)
        info.artist = c.string_byte_size_of_int()?;
        info.album = c.string_byte_size_of_int()?;
        info.author = c.string_byte_size_of_int()?; // "words by"
        if self.v.major() == 5 {
            // TuxGuitar dropped "music by" and stored the tab author in
            // `writer`. The model has both fields, so map them properly.
            info.writer = c.string_byte_size_of_int()?;
        }
        info.copyright = c.string_byte_size_of_int()?;
        info.transcriber = c.string_byte_size_of_int()?; // "tab by"
        c.string_byte_size_of_int()?; // instructions
        let lines = c.count(MAX_COMMENT_LINES, 5, "comment line")?;
        let mut comments = Vec::with_capacity(lines);
        for _ in 0..lines {
            comments.push(c.string_byte_size_of_int()?);
        }
        // TuxGuitar concatenated the lines without a separator.
        info.comments = comments.join("\n");
        Ok(())
    }

    fn lyrics(&mut self) -> Result<Lyrics> {
        let from = self.c.i32()?;
        let text = self.c.string_int()?;
        for _ in 0..4 {
            self.c.i32()?;
            self.c.string_int()?;
        }
        Ok(Lyrics { from: from.max(0) as u32, text })
    }

    fn page_setup(&mut self) -> Result<()> {
        self.c.skip(if self.v.is_510() { 49 } else { 30 })?;
        for _ in 0..11 {
            self.c.skip(4)?;
            self.c.string_byte(0)?;
        }
        Ok(())
    }

    fn channels(&mut self) -> Result<()> {
        self.gp_channels.reserve(GP_CHANNELS);
        for _ in 0..GP_CHANNELS {
            let program = self.c.i32()?;
            let b = self.c.take(8)?;
            let v = |i: usize| b[i] as i8;
            self.gp_channels.push(GpChannel {
                program,
                volume: v(0),
                balance: v(1),
                chorus: v(2),
                reverb: v(3),
                phaser: v(4),
                tremolo: v(5),
            });
        }
        Ok(())
    }

    fn measure_headers(&mut self, count: usize, key: i8) -> Result<()> {
        self.song.headers.reserve(count);
        self.key_signatures = vec![key; count];
        let mut ts = TimeSignature::default();
        for i in 0..count {
            if self.gp5() && i > 0 {
                self.c.skip(1)?;
            }
            if i > 0 {
                self.key_signatures[i] = self.key_signatures[i - 1];
            }
            let header = if self.gp5() { self.header_gp5(i, &mut ts)? } else { self.header_gp3(i, &mut ts)? };
            self.song.headers.push(header);
        }
        self.song.update_starts();
        Ok(())
    }

    fn time_signature(&mut self, flags: u8, ts: &mut TimeSignature) -> Result<()> {
        if flags & 0x01 != 0 {
            ts.numerator = (self.c.i8()? as i32).clamp(1, 127) as u8;
        }
        if flags & 0x02 != 0 {
            let d = self.c.i8()?;
            if d > 0 {
                ts.denominator = NoteValue::nearest(d as u32);
            }
        }
        Ok(())
    }

    fn header_gp3(&mut self, index: usize, ts: &mut TimeSignature) -> Result<MeasureHeader> {
        let flags = self.c.u8()?;
        let mut h = MeasureHeader {
            tempo: self.tempo,
            triplet_feel: self.triplet_feel,
            repeat_open: flags & 0x04 != 0,
            ..MeasureHeader::default()
        };
        self.time_signature(flags, ts)?;
        h.time_signature = *ts;
        if flags & 0x08 != 0 {
            h.repeat_close = self.c.i8()?.max(0) as u8;
        }
        if flags & 0x10 != 0 {
            let count = self.c.u8()?;
            h.repeat_alternative = alternative_from_count(&self.song.headers, count);
        }
        if flags & 0x20 != 0 {
            h.marker = Some(self.marker()?);
        }
        if flags & 0x40 != 0 {
            self.key_signatures[index] = key_from_gp(self.c.i8()?);
            self.c.skip(1)?;
        }
        Ok(h)
    }

    fn header_gp5(&mut self, index: usize, ts: &mut TimeSignature) -> Result<MeasureHeader> {
        let flags = self.c.u8()?;
        let mut h = MeasureHeader { tempo: self.tempo, repeat_open: flags & 0x04 != 0, ..MeasureHeader::default() };
        self.time_signature(flags, ts)?;
        h.time_signature = *ts;
        if flags & 0x08 != 0 {
            // GP5 stores the total number of plays. TuxGuitar subtracted one
            // and so dropped a repeat sign stored as "1 play"; keep at least
            // one extra pass since the file does mark a repeat end here.
            h.repeat_close = (self.c.u8()? as i32 - 1).clamp(1, 255) as u8;
        }
        if flags & 0x20 != 0 {
            h.marker = Some(self.marker()?);
        }
        if flags & 0x40 != 0 {
            self.key_signatures[index] = key_from_gp(self.c.i8()?);
            self.c.skip(1)?;
        }
        if flags & 0x03 != 0 {
            self.c.skip(4)?; // beam grouping
        }
        if flags & 0x10 != 0 {
            h.repeat_alternative = self.c.u8()? as u16;
        } else {
            self.c.skip(1)?;
        }
        h.triplet_feel = match self.c.i8()? {
            1 => TripletFeel::Eighth,
            2 => TripletFeel::Sixteenth,
            _ => TripletFeel::None,
        };
        Ok(h)
    }

    fn marker(&mut self) -> Result<Marker> {
        let title = self.c.string_byte_size_of_int()?;
        Ok(Marker { title, color: self.color()? })
    }

    fn color(&mut self) -> Result<Color> {
        let b = self.c.take(4)?;
        Ok(Color::rgb(b[0], b[1], b[2]))
    }

    fn read_tracks(&mut self, count: usize, lyric_track: i32, lyrics: Lyrics) -> Result<()> {
        self.song.tracks.reserve(count);
        let mut lyrics = Some(lyrics);
        for number in 1..=count {
            let l = if number as i32 == lyric_track { lyrics.take() } else { None };
            self.track(number, l.unwrap_or_else(default_lyrics))?;
        }
        if self.gp5() {
            self.c.skip(if self.v.is_510() { 1 } else { 2 })?;
        }
        Ok(())
    }

    fn track(&mut self, number: usize, lyrics: Lyrics) -> Result<()> {
        if self.gp5() && (number == 1 || !self.v.is_510()) {
            self.c.skip(1)?;
        }
        let flags = self.c.u8()?;
        let name = self.c.string_byte(40)?;
        let string_count = self.c.i32()?.clamp(0, GP_MAX_STRINGS as i32) as usize;
        let mut tuning = Vec::with_capacity(string_count);
        for i in 0..GP_MAX_STRINGS {
            let value = self.c.i32()?;
            if i < string_count {
                tuning.push(value.clamp(0, 127) as u8);
            }
        }
        let port = self.c.i32()?;
        let channel1 = self.c.i32()?;
        self.c.i32()?; // effect channel: regenerated on write
        let frets = self.c.i32()?;
        let offset = self.c.i32()?;
        let color = self.color()?;

        // TuxGuitar ignored the port and indexed the channel table with the
        // channel number alone, so tracks on ports 2-4 picked up the
        // instrument and mixer settings of port 1.
        let port_base = if (1..=4).contains(&port) { (port as usize - 1) * 16 } else { 0 };
        let drums_flag = flags & 0x01 != 0;
        let channel = match channel1 {
            1..=16 => channel1 as usize - 1,
            _ if drums_flag => 9,
            _ => 0,
        };
        let gm_index = port_base + channel;
        let percussion = drums_flag || channel == 9;
        let channel_id = self.channel_for(gm_index, percussion);

        let mut clef = Clef::Treble;
        if self.gp5() {
            self.c.skip(5)?;
            if self.c.i32()? == 12 {
                clef = Clef::Bass;
            }
            self.c.skip(if self.v.is_510() { 40 } else { 35 })?;
            if self.v.is_510() {
                self.c.string_byte_size_of_int()?;
                self.c.string_byte_size_of_int()?;
            }
        } else if !percussion && tuning.iter().any(|&v| v <= 34) {
            clef = Clef::Bass;
        }

        let mut track = Track::new(name, channel_id, &[]);
        track.strings = tuning.iter().map(|&value| GuitarString { value }).collect();
        track.offset = offset.clamp(i8::MIN as i32, i8::MAX as i32) as i8;
        track.color = color;
        track.lyrics = lyrics;
        if (1..=255).contains(&frets) {
            track.max_fret = frets as u8;
        }
        if self.gp5() {
            track.solo = flags & 0x10 != 0;
            track.mute = flags & 0x20 != 0;
        }
        self.song.tracks.push(track);
        self.tracks.push(TrackState { string_count, clef, last_fret: [[None; GP_MAX_STRINGS]; MAX_VOICES] });
        Ok(())
    }

    /// Model channel for a GP channel slot, creating it on first use
    /// (tracks on the same slot share one channel, as in TuxGuitar).
    fn channel_for(&mut self, gm_index: usize, percussion: bool) -> u16 {
        if let Some(&(_, _, id)) = self.channel_ids.iter().find(|(g, p, _)| *g == gm_index && *p == percussion) {
            return id;
        }
        let id = self.song.next_channel_id();
        let gp = self.gp_channels.get(gm_index).copied().unwrap_or_default();
        let mut ch = if percussion { Channel::percussion(id) } else { Channel::new(id, gp.program.clamp(0, 127) as u8) };
        ch.volume = mixer_from_gp(gp.volume);
        ch.balance = mixer_from_gp(gp.balance);
        ch.chorus = mixer_from_gp(gp.chorus);
        ch.reverb = mixer_from_gp(gp.reverb);
        ch.phaser = mixer_from_gp(gp.phaser);
        ch.tremolo = mixer_from_gp(gp.tremolo);
        self.song.channels.push(ch);
        self.channel_ids.push((gm_index, percussion, id));
        id
    }
}

fn default_lyrics() -> Lyrics {
    Lyrics { from: 1, text: String::new() }
}

/// GP3/4 store the alternate ending as a count: the ending covers every
/// number up to `count` that no earlier measure of the same repeat section
/// already claimed (TuxGuitar `parseRepeatAlternative`).
fn alternative_from_count(previous: &[MeasureHeader], count: u8) -> u16 {
    let mut existing = 0u16;
    for h in previous {
        if h.repeat_open {
            existing = 0;
        }
        existing |= h.repeat_alternative;
    }
    (0..8u8).filter(|&i| count > i && existing & (1 << i) == 0).fold(0, |m, i| m | (1 << i))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alternative_counts() {
        let mut first = MeasureHeader { repeat_open: true, ..MeasureHeader::default() };
        assert_eq!(alternative_from_count(&[first.clone()], 1), 0b1);
        first.repeat_alternative = 0b1;
        assert_eq!(alternative_from_count(&[first.clone()], 2), 0b10);
        assert_eq!(alternative_from_count(&[first], 3), 0b110);
    }
}
