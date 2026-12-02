//! Assignment of song channels (sounds) to the 16 MIDI channels.
//!
//! Each melodic sound gets a *main* MIDI channel and, if any of its notes
//! use pitch-bend effects, a separate *effect* channel so that bending one
//! string doesn't detune the other strings of a chord. Drum kits always go
//! to MIDI channel 10. When channels run out, the effect channel falls back
//! to the main channel (still correct pitch, just shared bends).

use crate::message::PERCUSSION_CHANNEL;
use tg_model::Song;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    pub main: u8,
    pub effect: u8,
}

/// Routing table indexed by song-channel id.
#[derive(Clone, Debug, Default)]
pub struct Router {
    routes: Vec<(u16, Route)>,
}

impl Router {
    pub fn new(song: &Song) -> Self {
        let mut needs_effect: Vec<(u16, bool)> = song.channels.iter().map(|c| (c.id, false)).collect();
        for track in &song.tracks {
            let uses = track.measures.iter().flat_map(|m| m.beats.iter()).flat_map(|b| b.notes()).any(|n| n.effect.uses_pitch_bend());
            if uses && let Some(e) = needs_effect.iter_mut().find(|(id, _)| *id == track.channel_id) {
                e.1 = true;
            }
        }
        let used: Vec<u16> = song.tracks.iter().map(|t| t.channel_id).collect();
        let mut free: Vec<u8> = (0u8..16).filter(|&c| c != PERCUSSION_CHANNEL).collect();
        free.reverse(); // pop() yields the lowest first
        let mut routes = Vec::new();
        // First pass: main channels for every used sound, in song order.
        for c in &song.channels {
            if !used.contains(&c.id) {
                continue;
            }
            let main = if c.is_percussion() { PERCUSSION_CHANNEL } else { free.pop().unwrap_or(0) };
            routes.push((c.id, Route { main, effect: main }));
        }
        // Second pass: effect channels while any remain.
        for (id, route) in &mut routes {
            if route.main == PERCUSSION_CHANNEL {
                continue;
            }
            if needs_effect.iter().any(|(cid, n)| cid == id && *n)
                && let Some(e) = free.pop()
            {
                route.effect = e;
            }
        }
        Router { routes }
    }

    pub fn route(&self, channel_id: u16) -> Route {
        self.routes.iter().find(|(id, _)| *id == channel_id).map(|(_, r)| *r).unwrap_or(Route { main: 0, effect: 0 })
    }

    pub fn iter(&self) -> impl Iterator<Item = (u16, Route)> + '_ {
        self.routes.iter().copied()
    }
}
