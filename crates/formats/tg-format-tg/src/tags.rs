//! XML tag names and enum value maps shared by reader and writer
//! (TuxGuitar `TGStream`).

use tg_model::{Clef, GraceTransition, HarmonicKind, NoteValue, PickStroke, StrokeDirection, TripletFeel, VoiceDirection};

pub const TUXGUITAR_FILE: &str = "TuxGuitarFile";
pub const TG_VERSION: &str = "TGVersion";
pub const SONG: &str = "TGSong";
pub const NAME: &str = "name";
pub const ARTIST: &str = "artist";
pub const ALBUM: &str = "album";
pub const AUTHOR: &str = "author";
pub const DATE: &str = "date";
pub const COPYRIGHT: &str = "copyright";
pub const WRITER: &str = "writer";
pub const TRANSCRIBER: &str = "transcriber";
pub const COMMENTS: &str = "comments";
pub const CHANNEL: &str = "TGChannel";
pub const ID: &str = "id";
pub const BANK: &str = "bank";
pub const PROGRAM: &str = "program";
pub const VOLUME: &str = "volume";
pub const BALANCE: &str = "balance";
pub const CHORUS: &str = "chorus";
pub const REVERB: &str = "reverb";
pub const PHASER: &str = "phaser";
pub const TREMOLO: &str = "tremolo";
pub const VALUE: &str = "value";
pub const MEASURE_HEADER: &str = "TGMeasureHeader";
pub const TIME_SIGNATURE: &str = "timeSignature";
pub const NUMERATOR: &str = "numerator";
pub const DENOMINATOR: &str = "denominator";
pub const TEMPO: &str = "tempo";
pub const TEMPO_BASE: &str = "base";
pub const TEMPO_DOTTED: &str = "dotted";
pub const REPEAT_OPEN: &str = "repeatOpen";
pub const REPEAT_CLOSE: &str = "repeatClose";
pub const REPEAT_ALTERNATIVE: &str = "repeatAlternative";
pub const ALTERNATIVE: &str = "alternative";
pub const MARKER: &str = "marker";
pub const COLOR_R: &str = "R";
pub const COLOR_G: &str = "G";
pub const COLOR_B: &str = "B";
pub const TRIPLET_FEEL: &str = "tripletFeel";
pub const LINE_BREAK: &str = "lineBreak";
pub const TRACK: &str = "TGTrack";
pub const MAX_FRET: &str = "maxFret";
pub const SOLO_MUTE: &str = "soloMute";
pub const VAL_SOLO: &str = "solo";
pub const VAL_MUTE: &str = "mute";
pub const CHANNEL_ID: &str = "channelId";
pub const OFFSET: &str = "offset";
pub const COLOR: &str = "color";
pub const STRING_TUNING: &str = "TGString";
pub const LYRIC: &str = "TGLyric";
pub const FROM: &str = "from";
pub const MEASURE: &str = "TGMeasure";
pub const CLEF: &str = "clef";
pub const KEY_SIGNATURE: &str = "keySignature";
pub const BEAT: &str = "TGBeat";
pub const PRECISE_START: &str = "preciseStart";
pub const STROKE: &str = "stroke";
pub const DIRECTION: &str = "direction";
pub const CHORD: &str = "chord";
pub const STRING: &str = "string";
pub const FIRST_FRET: &str = "firstFret";
pub const TEXT: &str = "text";
pub const VOICE: &str = "voice";
pub const DURATION: &str = "duration";
pub const DOTTED: &str = "dotted";
pub const VAL_DOTTED: &str = "dotted";
pub const VAL_DOUBLE_DOTTED: &str = "doubleDotted";
pub const DIVISION_TYPE: &str = "divisionType";
pub const ENTERS: &str = "enters";
pub const TIMES: &str = "times";
pub const EMPTY: &str = "empty";
pub const NOTE: &str = "note";
pub const VELOCITY: &str = "velocity";
pub const TIED_NOTE: &str = "tiedNote";
pub const VIBRATO: &str = "vibrato";
pub const DEAD_NOTE: &str = "deadNote";
pub const SLIDE: &str = "slide";
pub const HAMMER: &str = "hammer";
pub const GHOST_NOTE: &str = "ghostNote";
pub const ACCENTUATED_NOTE: &str = "accentuatedNote";
pub const HEAVY_ACCENTUATED_NOTE: &str = "heavyAccentuatedNote";
pub const PALM_MUTE: &str = "palmMute";
pub const STACCATO: &str = "staccato";
pub const TAPPING: &str = "tapping";
pub const SLAPPING: &str = "slapping";
pub const POPPING: &str = "popping";
pub const FADE_IN: &str = "fadeIn";
pub const LET_RING: &str = "letRing";
pub const BEND: &str = "bend";
pub const TREMOLO_BAR: &str = "tremoloBar";
pub const HARMONIC: &str = "harmonic";
pub const GRACE: &str = "grace";
pub const TRILL: &str = "trill";
pub const TREMOLO_PICKING: &str = "tremoloPicking";
pub const POINT: &str = "point";
pub const POSITION: &str = "position";
pub const TYPE: &str = "type";
pub const DATA: &str = "data";
pub const FRET: &str = "fret";
pub const DYNAMIC: &str = "dynamic";
pub const ON_BEAT: &str = "onBeat";
pub const DEAD: &str = "dead";
pub const TRANSITION: &str = "transition";
pub const PICK_STROKE: &str = "pickStroke";

/// Bidirectional string <-> enum table.
pub struct EnumMap<T: Copy + PartialEq + 'static>(pub &'static [(&'static str, T)]);

impl<T: Copy + PartialEq> EnumMap<T> {
    pub fn read(&self, s: &str) -> Option<T> {
        self.0.iter().find(|(k, _)| *k == s).map(|(_, v)| *v)
    }

    pub fn write(&self, v: T) -> &'static str {
        self.0.iter().find(|(_, x)| *x == v).map(|(k, _)| *k).unwrap_or(self.0[0].0)
    }
}

pub const TRIPLET_FEELS: EnumMap<TripletFeel> =
    EnumMap(&[("none", TripletFeel::None), ("eighth", TripletFeel::Eighth), ("sixteenth", TripletFeel::Sixteenth)]);

pub const CLEFS: EnumMap<Clef> = EnumMap(&[("treble", Clef::Treble), ("bass", Clef::Bass), ("tenor", Clef::Tenor), ("alto", Clef::Alto)]);

pub const STROKES: EnumMap<StrokeDirection> =
    EnumMap(&[("none", StrokeDirection::None), ("up", StrokeDirection::Up), ("down", StrokeDirection::Down)]);

pub const PICK_STROKES: EnumMap<PickStroke> = EnumMap(&[("up", PickStroke::Up), ("down", PickStroke::Down)]);

pub const VOICE_DIRECTIONS: EnumMap<VoiceDirection> = EnumMap(&[("up", VoiceDirection::Up), ("down", VoiceDirection::Down)]);

pub const HARMONICS: EnumMap<HarmonicKind> = EnumMap(&[
    ("N.H", HarmonicKind::Natural),
    ("A.H", HarmonicKind::Artificial),
    ("T.H", HarmonicKind::Tapped),
    ("P.H", HarmonicKind::Pinch),
    ("S.H", HarmonicKind::Semi),
]);

pub const TRANSITIONS: EnumMap<GraceTransition> = EnumMap(&[
    ("none", GraceTransition::None),
    ("slide", GraceTransition::Slide),
    ("bend", GraceTransition::Bend),
    ("hammer", GraceTransition::Hammer),
]);

/// Grace duration: XML stores a note value (64/32/16), the model the
/// TuxGuitar code (1/2/3).
pub fn grace_duration_read(value: i64) -> u8 {
    match value {
        v if v >= 64 => 1,
        v if v >= 32 => 2,
        _ => 3,
    }
}

pub fn grace_duration_write(code: u8) -> u32 {
    match code {
        1 => NoteValue::SixtyFourth as u32,
        2 => NoteValue::ThirtySecond as u32,
        _ => NoteValue::Sixteenth as u32,
    }
}

/// TuxGuitar key signatures: 0 = C, 1..=7 sharps, 8..=14 = 1..=7 flats.
pub fn key_signature_read(v: i64) -> i8 {
    match v {
        1..=7 => v as i8,
        8..=14 => -((v - 7) as i8),
        _ => 0,
    }
}

pub fn key_signature_write(k: i8) -> i64 {
    match k {
        1..=7 => k as i64,
        -7..=-1 => 7 - k as i64,
        _ => 0,
    }
}
