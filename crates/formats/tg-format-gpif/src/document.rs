//! Intermediate GPIF document: a faithful, loosely typed image of
//! `score.gpif` (TuxGuitar's `io.gpx.score.*` classes). Optional data is
//! `Option` instead of TuxGuitar's `-1` / `null` sentinels; cross references
//! stay as raw ids and are resolved (or skipped) by [`crate::convert`].

use std::collections::HashMap;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Document {
    pub score: Score,
    /// Master-track automations (tempo, ...).
    pub automations: Vec<Automation>,
    pub tracks: Vec<Track>,
    pub master_bars: Vec<MasterBar>,
    pub bars: HashMap<i32, Bar>,
    pub voices: HashMap<i32, Voice>,
    pub beats: HashMap<i32, Beat>,
    pub notes: HashMap<i32, Note>,
    pub rhythms: HashMap<i32, Rhythm>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Score {
    pub title: String,
    pub sub_title: String,
    pub artist: String,
    pub album: String,
    pub words: String,
    pub music: String,
    pub words_and_music: String,
    pub copyright: String,
    pub tabber: String,
    pub instructions: String,
    pub notices: String,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Automation {
    pub kind: String,
    pub bar: i32,
    /// Position inside the bar (fraction of the bar).
    pub position: f64,
    pub linear: bool,
    pub values: Vec<f64>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Track {
    pub id: i32,
    pub name: String,
    pub color: Option<[i32; 3]>,
    pub program: i32,
    /// MIDI channels as stored in the file (GP6 `GeneralMidi`, GP7 `MidiConnection`).
    pub primary_channel: Option<i32>,
    pub secondary_channel: Option<i32>,
    /// GP7 `InstrumentSet` name/type mentions drums.
    pub drum_instrument_set: bool,
    /// Open-string MIDI pitches, lowest string first (GPIF order).
    pub tuning: Option<Vec<i32>>,
    pub capo: i32,
    pub chords: Vec<Chord>,
    /// GP7 drum articulations flattened in file order: index = the note's
    /// `InstrumentArticulation`, value = output MIDI key.
    pub articulations: Vec<i32>,
    /// First lyrics line: (bar offset, text).
    pub lyrics: Option<(i32, String)>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Chord {
    pub id: i32,
    pub name: String,
    pub string_count: usize,
    pub base_fret: i32,
    /// Fret per string, lowest string first, relative to `base_fret`.
    pub frets: Vec<Option<i32>>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct MasterBar {
    /// Bar id per track (index = track position).
    pub bar_ids: Vec<i32>,
    pub time: Option<(i32, i32)>,
    pub repeat_start: bool,
    pub repeat_end: bool,
    pub repeat_count: Option<i32>,
    pub key_accidentals: Option<i32>,
    pub triplet_feel: Option<String>,
    pub alternate_endings: Vec<i32>,
    pub section: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Bar {
    pub clef: Option<String>,
    pub voice_ids: Vec<i32>,
    pub simile: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Voice {
    pub beat_ids: Vec<i32>,
}

/// Bend / whammy curve as stored in GPIF properties. Values: 100 = one whole
/// tone; offsets: 0..=100 along the note.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Curve {
    pub enabled: bool,
    pub origin_value: Option<f64>,
    pub middle_value: Option<f64>,
    pub destination_value: Option<f64>,
    pub origin_offset: Option<f64>,
    pub middle_offset1: Option<f64>,
    pub middle_offset2: Option<f64>,
    pub destination_offset: Option<f64>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Beat {
    pub rhythm_id: Option<i32>,
    pub note_ids: Vec<i32>,
    pub dynamic: Option<String>,
    pub text: Option<String>,
    /// Tremolo picking as `num/den` (e.g. 1/8).
    pub tremolo: Option<(i32, i32)>,
    pub chord_id: Option<i32>,
    pub fadding: Option<String>,
    /// `OnBeat` / `BeforeBeat` when this beat holds grace notes.
    pub grace_notes: Option<String>,
    pub pick_stroke: Option<String>,
    pub brush: Option<String>,
    pub slapped: bool,
    pub popped: bool,
    pub whammy: Curve,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Note {
    pub tie_destination: bool,
    pub ghost: bool,
    /// Accent bit flags: 1 staccato, 4 heavy accent, 8 accent.
    pub accent: i32,
    /// MIDI key of the trill partner note (0 = none).
    pub trill: i32,
    /// Trill speed in 480-per-quarter ticks.
    pub trill_duration: i32,
    pub let_ring: bool,
    pub vibrato: bool,
    /// GPIF string index, 0 = lowest string.
    pub string: Option<i32>,
    pub fret: Option<i32>,
    pub midi: Option<i32>,
    pub tone: Option<i32>,
    pub octave: Option<i32>,
    pub element: Option<i32>,
    pub variation: Option<i32>,
    pub articulation: Option<i32>,
    pub muted: bool,
    pub palm_muted: bool,
    /// Present when the note has a `Slide` property.
    pub slide_flags: Option<i32>,
    pub tapped: bool,
    pub bend: Curve,
    pub hopo_origin: bool,
    pub harmonic_fret: Option<f64>,
    pub harmonic_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rhythm {
    pub note_value: String,
    pub tuplet_num: i32,
    pub tuplet_den: i32,
    pub dots: i32,
}

impl Default for Rhythm {
    fn default() -> Self {
        Rhythm { note_value: "Quarter".into(), tuplet_num: 1, tuplet_den: 1, dots: 0 }
    }
}
