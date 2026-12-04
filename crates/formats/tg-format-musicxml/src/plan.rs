//! What each exported part looks like: its staves, clef octave, MIDI
//! channel and (for drums) the drum sounds it uses.
//!
//! Decided once per export, before any XML is written, so the header
//! (part-list) and the measures agree.

use crate::{Staves, pitch};
use tg_model::{Channel, Song};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StaffKind {
    /// Standard notation (treble/bass/C clef, octave-shifted for guitars).
    Notation,
    /// Tablature with `<technical>` string/fret.
    Tab,
    /// Five-line percussion staff with unpitched notes.
    Percussion,
}

pub(crate) struct PartPlan<'a> {
    pub track: usize,
    /// "P1", "P2", ...
    pub id: String,
    pub staves: Vec<StaffKind>,
    /// Notation staff written an octave above sounding pitch.
    pub octave_down: bool,
    pub channel: Option<&'a Channel>,
    /// 1-based MIDI channel (drums: 10).
    pub midi_channel: u8,
    /// GM keys used by a drum part, sorted (one score-instrument each).
    pub drum_keys: Vec<u8>,
}

impl PartPlan<'_> {
    pub fn is_percussion(&self) -> bool {
        self.staves.first() == Some(&StaffKind::Percussion)
    }

    /// `<staff>` number to write, `None` for a single-staff part (where the
    /// element is redundant).
    pub fn staff_number(&self, staff_index: usize) -> Option<usize> {
        (self.staves.len() > 1).then_some(staff_index + 1)
    }

    /// Instrument id of the part's (melodic) sound or of one drum key.
    pub fn instrument_id(&self, drum_key: Option<u8>) -> String {
        match drum_key {
            Some(k) => format!("{}-I{}", self.id, k),
            None => format!("{}-I1", self.id),
        }
    }
}

/// MIDI channel per song channel, assigned the way the player's router
/// does it (song order, channel 10 reserved for drum kits), so a reader
/// that plays the MusicXML uses the same channels as RustGuitar.
fn midi_channels(song: &Song) -> Vec<(u16, u8)> {
    let mut free = (1u8..=16).filter(|&c| c != 10);
    song.channels
        .iter()
        .filter(|c| song.tracks.iter().any(|t| t.channel_id == c.id))
        .map(|c| (c.id, if c.is_percussion() { 10 } else { free.next().unwrap_or(1) }))
        .collect()
}

pub(crate) fn plan<'a>(song: &'a Song, tracks: &[usize], staves: Staves) -> Vec<PartPlan<'a>> {
    let channels = midi_channels(song);
    tracks
        .iter()
        .enumerate()
        .filter_map(|(k, &ti)| {
            let track = song.tracks.get(ti)?;
            let channel = song.channel(track.channel_id);
            let percussion = channel.is_some_and(Channel::is_percussion);
            let fretted = !track.strings.is_empty() && channel.is_none_or(|c| tg_model::gm::is_fretted(c.program));
            let kinds = if percussion {
                vec![StaffKind::Percussion]
            } else if fretted {
                match staves {
                    Staves::NotationAndTab => vec![StaffKind::Notation, StaffKind::Tab],
                    Staves::NotationOnly => vec![StaffKind::Notation],
                    Staves::TabOnly => vec![StaffKind::Tab],
                }
            } else {
                vec![StaffKind::Notation]
            };
            let mut drum_keys = Vec::new();
            if percussion {
                let mut used = [false; 128];
                for n in track.measures.iter().flat_map(|m| &m.beats).flat_map(|b| b.notes()) {
                    used[n.fret.min(127) as usize] = true;
                }
                drum_keys = (0u8..128).filter(|&k| used[k as usize]).collect();
                if drum_keys.is_empty() {
                    drum_keys.push(36);
                }
            }
            let midi_channel = channels.iter().find(|(id, _)| *id == track.channel_id).map_or(1, |&(_, c)| c);
            Some(PartPlan {
                track: ti,
                id: format!("P{}", k + 1),
                staves: kinds,
                octave_down: !percussion && pitch::octave_down(track),
                channel,
                midi_channel,
                drum_keys,
            })
        })
        .collect()
}
