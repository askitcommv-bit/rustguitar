//! Assignment of model channels to the 64 MIDI channel slots of a GP file.
//!
//! The model has no notion of MIDI ports or channel numbers, so slots are
//! regenerated on every write: percussion channels take the drum channel
//! (MIDI channel 10) of each port, every other channel takes a free
//! melodic slot plus, when one is left in the same port, a second slot
//! as its effect channel (GP uses it for bends).
//!
//! TuxGuitar's writer only copied program, volume and balance into the
//! table (and wrote the balance of the effect channel into the main slot
//! by mistake); here all six mixer values go to both slots.

use tg_model::{Channel, Song};

use crate::codec::{GP_CHANNELS, mixer_to_gp};

/// Drum channel (MIDI channel 10) of each of the four ports.
const DRUM_SLOTS: [usize; 4] = [9, 25, 41, 57];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    pub slot: usize,
    pub effect_slot: usize,
    pub percussion: bool,
}

impl Route {
    pub fn port(&self) -> i32 {
        (self.slot / 16) as i32 + 1
    }
    pub fn channel(&self) -> i32 {
        (self.slot % 16) as i32 + 1
    }
    pub fn effect_channel(&self) -> i32 {
        (self.effect_slot % 16) as i32 + 1
    }
}

/// One entry of the channel table as written to the file.
#[derive(Clone, Copy)]
pub struct SlotSettings {
    pub program: i32,
    pub mixer: [i8; 6],
}

impl Default for SlotSettings {
    /// Values TuxGuitar writes for unused slots.
    fn default() -> Self {
        SlotSettings { program: 24, mixer: [13, 8, 0, 0, 0, 0] }
    }
}

pub struct Routing {
    routes: Vec<(u16, Route)>,
    pub table: [SlotSettings; GP_CHANNELS],
}

impl Routing {
    pub fn route(&self, channel_id: u16) -> Route {
        self.routes.iter().find(|(id, _)| *id == channel_id).map(|&(_, r)| r).expect("every track channel is routed in Routing::assign")
    }

    /// Route the channels referenced by the song's tracks (in track
    /// order, so the reader recreates them with the same ids). A track
    /// referencing a missing channel gets a default instrument.
    pub fn assign(song: &Song) -> Routing {
        let mut channels: Vec<Channel> = Vec::new();
        for t in &song.tracks {
            if channels.iter().any(|c| c.id == t.channel_id) {
                continue;
            }
            channels.push(song.channel(t.channel_id).cloned().unwrap_or_else(|| Channel::new(t.channel_id, 25)));
        }

        let melodic: Vec<usize> = (0..GP_CHANNELS).filter(|s| !DRUM_SLOTS.contains(s)).collect();
        let mut used = [false; GP_CHANNELS];
        let (mut next_drum, mut next_melodic) = (0usize, 0usize);
        let mut routes: Vec<(u16, Route)> = Vec::with_capacity(channels.len());
        for c in &channels {
            // When slots run out they are shared, which merges channels on
            // read-back (only possible with more than 60 sounds).
            let slot = if c.is_percussion() {
                next_drum += 1;
                DRUM_SLOTS[(next_drum - 1) % DRUM_SLOTS.len()]
            } else {
                next_melodic += 1;
                melodic[(next_melodic - 1) % melodic.len()]
            };
            used[slot] = true;
            routes.push((c.id, Route { slot, effect_slot: slot, percussion: c.is_percussion() }));
        }
        for (_, r) in routes.iter_mut().filter(|(_, r)| !r.percussion) {
            let port = r.slot / 16;
            if let Some(&free) = melodic.iter().find(|&&s| s / 16 == port && !used[s]) {
                used[free] = true;
                r.effect_slot = free;
            }
        }

        let mut table = [SlotSettings::default(); GP_CHANNELS];
        for (c, (_, r)) in channels.iter().zip(&routes) {
            let settings = SlotSettings {
                program: if c.is_percussion() { 0 } else { c.program as i32 },
                mixer: [c.volume, c.balance, c.chorus, c.reverb, c.phaser, c.tremolo].map(mixer_to_gp),
            };
            table[r.slot] = settings;
            table[r.effect_slot] = settings;
        }
        Routing { routes, table }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_model::Track;

    #[test]
    fn percussion_gets_drum_channel_and_melodic_gets_pairs() {
        let mut song = Song::empty();
        song.channels.push(Channel::new(1, 30));
        song.channels.push(Channel::percussion(2));
        song.tracks.push(Track::new("a", 1, &[64]));
        song.tracks.push(Track::new("b", 2, &[0]));
        song.tracks.push(Track::new("c", 7, &[64]));
        let r = Routing::assign(&song);
        assert_eq!(r.route(1), Route { slot: 0, effect_slot: 2, percussion: false });
        assert_eq!(r.route(2).slot, 9);
        assert_eq!(r.route(7).slot, 1);
        assert_eq!(r.table[0].program, 30);
        assert_eq!(r.table[1].program, 25);
    }
}
