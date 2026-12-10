//! Shared helpers for TEF v2 and v3 decoding.

use tg_model::{
    Beat, Bend, CurvePoint, Division, Duration, Harmonic, HarmonicKind, Measure, Note, NoteEffect, NoteValue, QUARTER, Slide, Tick,
    TremoloPicking, velocity,
};

pub const PERCUSSION_TUNINGS: &[&[u8]] =
    &[&[49, 41, 32], &[49, 51, 42, 50], &[49, 42, 50, 37, 32], &[49, 51, 42, 50, 45, 37], &[49, 51, 42, 50, 45, 37, 41]];

/// Decode a Latin-1 byte slice, stripping trailing NULs and trimming whitespace.
pub fn latin1_trim(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    bytes[..end].iter().map(|&b| b as char).collect::<String>().trim().to_string()
}

/// Convert TEF duration code (0..=31) to a model [`Duration`].
pub fn decode_duration(code: u8) -> Duration {
    match code {
        20 | 23 | 26 | 29 => return Duration::new(NoteValue::Sixteenth),
        21 | 24 | 27 | 30 => return Duration::new(NoteValue::SixtyFourth),
        31 => return Duration::new(NoteValue::Whole).with_dots(true, false),
        _ => {}
    }
    let mut d = code;
    let double_dotted = d > 18;
    if double_dotted {
        d -= 18;
    }
    let shift = (d / 3).min(6);
    let mut denom: u32 = 1 << shift;
    let mut dotted = false;
    let mut division = Division::NORMAL;
    match d % 3 {
        1 => {
            denom = (denom * 2).min(64);
            if !double_dotted {
                dotted = true;
            }
        }
        2 => {
            division = Division::TRIPLET;
        }
        _ => {}
    }
    Duration { value: NoteValue::nearest(denom), dotted, double_dotted, division }
}

/// Convert TEF dynamic (0 = fff .. 7 = ppp) to MIDI velocity.
pub fn decode_velocity(dynamic: u8) -> u8 {
    match dynamic {
        0 => velocity::FFF,
        1 => velocity::FF,
        2 => velocity::F,
        3 => velocity::MF,
        4 => velocity::MP,
        5 => velocity::P,
        6 => velocity::PP,
        7 => velocity::PPP,
        _ => velocity::DEFAULT,
    }
}

/// Convert a measure-local TEF position (resolution = whole / 256) into an
/// absolute tick inside `measure_start`, compensating for triplet alignment.
pub fn precise_start(dur: Option<Duration>, measure_start: Tick, pos_in_measure: i32) -> Tick {
    let whole = QUARTER * 4;
    let mut local = whole * i64::from(pos_in_measure.max(0)) / 256;
    if let Some(d) = dur
        && d.division != Division::NORMAL
    {
        let half = d.ticks() * 3 / 4;
        if half > 0 {
            let idx = (local / half) % 4;
            if idx == 1 || idx == 2 {
                local += idx * d.ticks() / 4;
            }
        }
    }
    measure_start + local
}

/// Find or insert a beat at `start` in `measure`.
pub fn beat_at(measure: &mut Measure, start: Tick) -> &mut Beat {
    if let Some(idx) = measure.beats.iter().position(|b| b.start == start) {
        return &mut measure.beats[idx];
    }
    let pos = measure.beats.partition_point(|b| b.start < start);
    measure.beats.insert(pos, Beat::new(start));
    &mut measure.beats[pos]
}

/// Apply TEF note effect1 & effect2 nibbles onto a [`NoteEffect`].
pub fn apply_effects(eff1: u8, eff2: u8, out: &mut NoteEffect) {
    match eff1 {
        1 | 2 => out.hammer = true,
        3 => out.slide = Some(Slide::Shift),
        6 => out.harmonic = Some(Harmonic { kind: HarmonicKind::Natural, data: 0 }),
        7 => out.harmonic = Some(Harmonic { kind: HarmonicKind::Artificial, data: 0 }),
        8 => out.palm_mute = true,
        9 => out.tapping = true,
        10 => out.vibrato = true,
        11 => out.tremolo_picking = Some(TremoloPicking { duration: Duration::new(NoteValue::ThirtySecond) }),
        12 => {
            out.bend = Some(Bend { points: vec![CurvePoint::new(0, 0), CurvePoint::new(6, 2), CurvePoint::new(12, 2)] });
        }
        13 => {
            out.bend = Some(Bend {
                points: vec![
                    CurvePoint::new(0, 0),
                    CurvePoint::new(3, 2),
                    CurvePoint::new(6, 2),
                    CurvePoint::new(9, 0),
                    CurvePoint::new(12, 0),
                ],
            });
        }
        15 => out.dead_note = true,
        _ => {}
    }

    let lo = eff2 & 0x0F;
    let hi = eff2 >> 4;
    match lo {
        1 => out.let_ring = true,
        2 => out.slapping = true,
        4 => out.ghost_note = true,
        7 => out.staccato = true,
        8 => out.fade_in = true,
        _ => {}
    }
    if lo != 3 {
        match hi {
            1 | 2 => out.hammer = true,
            6 => out.harmonic = Some(Harmonic { kind: HarmonicKind::Natural, data: 0 }),
            7 => out.harmonic = Some(Harmonic { kind: HarmonicKind::Artificial, data: 0 }),
            8 => out.let_ring = true,
            9 => out.ghost_note = true,
            10 => out.dead_note = true,
            _ => {}
        }
    }
}

/// Place a note into voice 0 of a beat, merging durations by keeping the shortest.
pub fn push_note_to_beat(beat: &mut Beat, note: Note, dur: Duration) {
    let v = &mut beat.voices[0];
    if v.empty || dur.ticks() < v.duration.ticks() {
        v.duration = dur;
    }
    v.empty = false;
    if !v.notes.iter().any(|n| n.string == note.string) {
        v.notes.push(note);
    }
}
