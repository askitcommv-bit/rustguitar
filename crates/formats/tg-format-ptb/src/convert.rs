//! Turn the Power Tab structures into a song.
//!
//! Timing follows TuxGuitar's `TrackStartHelper`, except the floor of
//! `getMaxStart` is tick 0 rather than a quarter note: this model's song
//! starts at the beginning. A bar's time signature is stored on the
//! measure, which the Java parser never did.

use crate::read::{Bar, Beat as PtbBeat, Component, File, PtbNote, Score, TrackInfo};
use tg_model::*;

struct Ev {
    start: Tick,
    voice: usize,
    duration: Duration,
    notes: Vec<Note>,
    stroke: Stroke,
}

struct Helper {
    voices: Vec<[Tick; 2]>,
    measure_empty: bool,
    measure_rest: bool,
    bar_start: Tick,
    bar_length: Tick,
}

impl Helper {
    fn reset(&mut self, staffs: usize) {
        self.voices = vec![[0; 2]; staffs];
        self.measure_empty = true;
        self.measure_rest = false;
        self.bar_start = 0;
        self.bar_length = 0;
    }

    fn init_voices(&mut self, start: Tick) {
        let start = fix_value(start);
        self.voices.fill([start, start]);
        self.measure_empty = true;
        self.measure_rest = false;
    }

    /// Latest voice position. The Java helper floored this at one quarter
    /// note, which would shift a song whose first measure starts at tick 0.
    fn max_start(&self) -> Tick {
        let mut result = 0;
        for voice in &self.voices {
            result = result.max(voice[0]).max(voice[1]);
        }
        if self.measure_rest && self.measure_empty {
            result = result.max(self.bar_start + self.bar_length);
        }
        fix_value(result)
    }

    fn check_beat(&mut self, rest: bool) {
        self.measure_empty = self.measure_empty && rest;
        self.measure_rest = true;
    }
}

/// Snap to the eighth-note grid, with the Java reader's `+ 10` bias.
fn fix_value(value: Tick) -> Tick {
    let grid = QUARTER / 2;
    let rem = value.rem_euclid(grid);
    if rem + 10 > grid { value + (grid - rem) } else { value }
}

pub fn to_song(file: File) -> Song {
    let mut song = Song::empty();
    let mut events: Vec<Vec<Ev>> = Vec::new();
    let mut staffs: Vec<usize> = Vec::new();
    let mut helper = Helper { voices: Vec::new(), measure_empty: true, measure_rest: false, bar_start: 0, bar_length: 0 };
    parse_score(&mut song, &mut events, &mut staffs, &mut helper, &file.guitar);
    staffs.clear();
    parse_score(&mut song, &mut events, &mut staffs, &mut helper, &file.bass);
    apply_info(&mut song, &file.info);
    if song.tracks.is_empty() {
        let mut fresh = Song::new_default();
        fresh.info = song.info.clone();
        return fresh;
    }
    materialize(&mut song, &events);
    song.normalize();
    song
}

fn apply_info(song: &mut Song, info: &crate::read::Info) {
    if !info.name.is_empty() {
        song.info.name = info.name.clone();
    }
    song.info.artist = info.artist.clone();
    song.info.album = info.album.clone();
    song.info.author = info.author.clone();
    song.info.copyright = info.copyright.clone();
    song.info.writer = info.writer.clone();
    song.info.transcriber = info.transcriber.clone();
    song.info.comments = info.comments.clone();
}

fn parse_score(song: &mut Song, events: &mut Vec<Vec<Ev>>, staffs: &mut Vec<usize>, helper: &mut Helper, score: &Score) {
    let mut start = 0;
    for section in &score.sections {
        let mut positions = section.positions.clone();
        positions.sort_by_key(|p| p.number);
        helper.reset(section.staffs);
        helper.init_voices(start);
        for position in &positions {
            for component in &position.components {
                match component {
                    Component::Bar(bar) => parse_bar(song, helper, bar),
                    Component::GuitarIn { staff, info } => guitar_in(song, events, staffs, score, *staff, *info),
                    Component::Tempo { bpm, feel } => parse_tempo(song, helper, *bpm, *feel),
                    Component::Beat(beat) => parse_beat(song, events, staffs, helper, score, beat),
                }
            }
        }
        start = helper.max_start();
    }
}

fn parse_bar(song: &mut Song, helper: &mut Helper, bar: &Bar) {
    helper.init_voices(helper.max_start());
    if bar.numerator > 0 && bar.denominator > 0 {
        let start = helper.max_start();
        helper.bar_start = start;
        let denom = NoteValue::from_denominator(bar.denominator as u32).unwrap_or(NoteValue::Quarter);
        let ts = TimeSignature::new(bar.numerator.max(1) as u8, denom);
        helper.bar_length = ts.measure_length();
        let mi = ensure(song, start);
        song.headers[mi].time_signature = ts;
        if bar.repeat_start {
            song.headers[mi].repeat_open = true;
        }
        if bar.repeat_close > 0 {
            song.headers[mi].repeat_close = bar.repeat_close.min(255) as u8;
        }
        song.update_starts();
    } else if bar.repeat_close > 0 {
        let at = helper.max_start().saturating_sub(1);
        if let Some(mi) = song.header_index_at(at) {
            song.headers[mi].repeat_close = bar.repeat_close.min(255) as u8;
        }
    }
}

fn parse_tempo(song: &mut Song, helper: &Helper, bpm: u16, feel: TripletFeel) {
    let mi = ensure(song, helper.max_start());
    song.headers[mi].tempo = Tempo::quarter(bpm as f32);
    song.headers[mi].triplet_feel = feel;
}

fn parse_beat(song: &mut Song, events: &mut Vec<Vec<Ev>>, staffs: &mut Vec<usize>, helper: &mut Helper, score: &Score, beat: &PtbBeat) {
    if beat.grace {
        return;
    }
    let staff = beat.staff as usize;
    let voice = (beat.voice as usize).min(1);
    if beat.multi_bar_rest > 1 {
        let start = helper.bar_start;
        let duration = i64::from(beat.multi_bar_rest) * helper.bar_length;
        if staff < helper.voices.len() {
            helper.voices[staff][voice] = fix_value(start + duration);
        }
        ensure(song, (start + duration).saturating_sub(1).max(start));
        return;
    }
    if staff >= helper.voices.len() {
        return;
    }
    let start = helper.voices[staff][voice];
    ensure(song, start);
    let ti = staff_track(song, events, staffs, score, staff);
    let string_count = song.tracks[ti].strings.len() as u8;
    let notes: Vec<Note> = beat.notes.iter().filter_map(|n| build_note(n, beat, string_count)).collect();
    let duration = beat_duration(beat);
    let rest = notes.is_empty();
    if !rest {
        let stroke = if beat.arpeggio_up {
            Stroke { direction: StrokeDirection::Down, value: 16 }
        } else if beat.arpeggio_down {
            Stroke { direction: StrokeDirection::Up, value: 16 }
        } else {
            Stroke::default()
        };
        events[ti].push(Ev { start, voice, duration, notes, stroke });
    }
    helper.check_beat(rest);
    let mut advance = duration.ticks();
    if rest && start == helper.bar_start && helper.bar_length > 0 && advance > helper.bar_length {
        advance = helper.bar_length;
    }
    helper.voices[staff][voice] = fix_value(start + advance);
}

fn beat_duration(beat: &PtbBeat) -> Duration {
    let value = NoteValue::from_denominator(u32::from(beat.duration)).unwrap_or(NoteValue::Quarter);
    let division = Division::sanitized(beat.enters.max(1), beat.times.max(1));
    Duration { value, dotted: beat.dotted && !beat.double_dotted, double_dotted: beat.double_dotted, division }
}

fn build_note(note: &PtbNote, beat: &PtbBeat, strings: u8) -> Option<Note> {
    if note.string == 0 || note.string > strings {
        return None;
    }
    let mut built = Note::new(note.string, note.value);
    built.tied = note.tied;
    built.effect.dead_note = note.dead;
    built.effect.vibrato = beat.vibrato;
    if note.slide {
        built.effect.slide = Some(Slide::Shift);
    }
    built.effect.bend = make_bend(note.bend);
    Some(built)
}

/// Bend shapes from the Java parser. `SEMITONE_LENGTH` is 1 there, and bend
/// points here are quarter-tones, so a full step of 4 is a whole tone.
fn make_bend(value: u8) -> Option<Bend> {
    const FULL: i8 = 4;
    let points: &[i8] = match value {
        1 | 3 => &[0, 0, 6, FULL, 12, FULL],
        2 => &[0, 0, 3, FULL, 6, FULL, 9, 0, 12, 0],
        4 => &[0, FULL, 12, FULL],
        5 | 7 | 8 => &[0, FULL, 4, FULL, 8, 0, 12, 0],
        6 => &[0, 8, 12, 8],
        _ => return None,
    };
    Some(Bend { points: points.chunks(2).map(|p| CurvePoint::new(p[0] as u8, p[1])).collect() })
}

fn guitar_in(song: &mut Song, events: &mut Vec<Vec<Ev>>, staffs: &mut Vec<usize>, score: &Score, staff: u8, mask: u8) {
    let Some(info) = score.infos.iter().find(|i| i.number < 31 && (1u32 << i.number) & u32::from(mask) != 0) else { return };
    let staff = staff as usize;
    while staffs.len() > staff {
        staffs.pop();
    }
    if let Some(idx) = song.tracks.iter().position(|t| same_info(song, t, info))
        && !staffs.contains(&idx)
    {
        staffs.push(idx);
        return;
    }
    create_track(song, events, staffs, Some(info));
}

fn staff_track(song: &mut Song, events: &mut Vec<Vec<Ev>>, staffs: &mut Vec<usize>, score: &Score, staff: usize) -> usize {
    if let Some(&idx) = staffs.get(staff) {
        return idx;
    }
    let info = score.infos.iter().min_by_key(|i| i.number);
    create_track(song, events, staffs, info)
}

fn create_track(song: &mut Song, events: &mut Vec<Vec<Ev>>, staffs: &mut Vec<usize>, info: Option<&TrackInfo>) -> usize {
    let id = song.next_channel_id();
    let fallback = format!("Track {}", song.tracks.len() + 1);
    let (name, program, volume, balance, reverb, chorus, tremolo, phaser, capo, strings) = match info {
        Some(info) => {
            let name = if info.name.is_empty() { fallback } else { info.name.clone() };
            let strings = if info.strings.is_empty() { tuning::GUITAR_STANDARD.to_vec() } else { info.strings.clone() };
            (name, info.instrument, info.volume, info.balance, info.reverb, info.chorus, info.tremolo, info.phaser, info.capo, strings)
        }
        None => (fallback, 25, 127, 64, 0, 0, 0, 0, 0, tuning::GUITAR_STANDARD.to_vec()),
    };
    let mut channel = Channel::new(id, program);
    channel.volume = volume;
    channel.balance = balance;
    channel.reverb = reverb;
    channel.chorus = chorus;
    channel.tremolo = tremolo;
    channel.phaser = phaser;
    song.channels.push(channel);
    let mut track = Track::new(name, id, &strings);
    track.offset = if capo <= 24 { capo as i8 } else { 0 };
    while track.measures.len() < song.headers.len() {
        track.measures.push(Measure::default());
    }
    let idx = song.tracks.len();
    song.tracks.push(track);
    events.push(Vec::new());
    staffs.push(idx);
    idx
}

fn same_info(song: &Song, track: &Track, info: &TrackInfo) -> bool {
    let Some(channel) = song.channel(track.channel_id) else { return false };
    track.name == info.name
        && channel.program == info.instrument
        && channel.volume == info.volume
        && channel.balance == info.balance
        && track.strings.len() == info.strings.len()
        && track.strings.iter().zip(&info.strings).all(|(s, v)| s.value == *v)
}

fn ensure(song: &mut Song, start: Tick) -> usize {
    let start = start.max(0);
    for _ in 0..20_000 {
        song.update_starts();
        if let Some(i) = song.headers.iter().position(|h| start >= h.start && start < h.end()) {
            return i;
        }
        song.push_measure();
    }
    song.headers.len().saturating_sub(1)
}

fn materialize(song: &mut Song, events: &[Vec<Ev>]) {
    song.update_starts();
    let headers: Vec<(Tick, Tick)> = song.headers.iter().map(|h| (h.start, h.length())).collect();
    for (ti, track) in song.tracks.iter_mut().enumerate() {
        while track.measures.len() < headers.len() {
            track.measures.push(Measure::default());
        }
        track.measures.truncate(headers.len());
        for measure in &mut track.measures {
            measure.beats.clear();
        }
        for ev in events.get(ti).into_iter().flatten() {
            let Some(mi) = headers.iter().position(|(s, len)| ev.start >= *s && ev.start < s + len) else { continue };
            let measure = &mut track.measures[mi];
            let beat = if let Some(i) = measure.beats.iter().position(|b| b.start == ev.start) {
                &mut measure.beats[i]
            } else {
                measure.beats.push(Beat::new(ev.start));
                measure.beats.last_mut().unwrap()
            };
            if ev.stroke.direction != StrokeDirection::None {
                beat.stroke = ev.stroke;
            }
            let voice = &mut beat.voices[ev.voice.min(1)];
            voice.empty = false;
            voice.duration = ev.duration;
            voice.notes.extend(ev.notes.iter().cloned());
        }
        for (mi, measure) in track.measures.iter_mut().enumerate() {
            fill_gaps(measure, headers[mi].0, headers[mi].1);
        }
    }
}

fn fill_gaps(measure: &mut Measure, origin: Tick, length: Tick) {
    let end = origin + length;
    let spans: Vec<(Tick, Tick)> = measure
        .beats
        .iter()
        .filter_map(|b| {
            let dur = b.voices.iter().filter(|v| !v.empty).map(|v| v.duration.ticks()).max()?;
            Some((b.start, dur.max(1)))
        })
        .collect();
    let mut pos = origin;
    let mut rests = Vec::new();
    for (start, dur) in spans {
        if start > pos {
            for d in Duration::split(start - pos) {
                rests.push(Beat::rest(pos, d));
                pos += d.ticks();
            }
        }
        pos = pos.max(start + dur);
    }
    if pos < end {
        for d in Duration::split(end - pos) {
            rests.push(Beat::rest(pos, d));
            pos += d.ticks();
        }
    }
    measure.beats.extend(rests);
    measure.sort_beats();
}
