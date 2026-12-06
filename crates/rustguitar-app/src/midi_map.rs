//! Controller layouts: a piano, a guitar neck, or a drum kit.
//!
//! Each layout is a picture. While it is being mapped, one item is
//! highlighted. A controller note that is not in the layout yet is stored
//! on that item, and the highlight moves on. A note that is already mapped
//! plays. Clicking an item chooses that one for the next tap. The same key
//! can mean something else in another layout.

use serde::{Deserialize, Serialize};
use tg_model::drums;

/// Which picture the controller is mapped onto.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayoutKind {
    Keyboard,
    Guitar,
    Drums,
}

impl LayoutKind {
    pub const ALL: [LayoutKind; 3] = [LayoutKind::Keyboard, LayoutKind::Guitar, LayoutKind::Drums];

    pub fn label(self) -> &'static str {
        match self {
            LayoutKind::Keyboard => "Keyboard",
            LayoutKind::Guitar => "Guitar",
            LayoutKind::Drums => "Drum kit",
        }
    }
}

/// What one controller note does while a layout is on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapAction {
    /// The note already has a binding: enter that item.
    Play(LayoutItem),
    /// Store the note on this item. `from_click` asked for it, or the note
    /// was not in the layout yet.
    Learn(LayoutItem),
}

/// One place on a layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayoutItem {
    /// Piano key, a MIDI pitch (A0 is 21, C8 is 108).
    Pitch(u8),
    /// Neck position. String 1 is the highest, fret 0 is open.
    Fret { string: u8, fret: u8 },
    /// GM drum key.
    Drum(u8),
}

impl LayoutItem {
    pub fn label(self) -> String {
        match self {
            LayoutItem::Pitch(n) => tg_model::gm::note_name(n as i32),
            LayoutItem::Fret { string, fret } => format!("string {string}, fret {fret}"),
            LayoutItem::Drum(k) => drums::label(k),
        }
    }
}

/// Full piano, matching the on-screen keyboard.
pub const PIANO_LO: u8 = 21;
pub const PIANO_HI: u8 = 108;

/// The guitar picture: six strings, one octave (open through the 12th fret).
pub const GUITAR_STRINGS: u8 = 6;
pub const GUITAR_FRETS: u8 = 12;

/// Bindings for the three layouts. Within one layout a controller note and
/// an item are each stored once. Layouts do not share bindings, so one pad
/// can be a kick in the drum kit and a fret on the guitar.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct LayoutMaps {
    /// Incoming note, then the piano key it plays.
    pub keyboard: Vec<(u8, u8)>,
    /// Incoming note, string, fret.
    pub guitar: Vec<(u8, u8, u8)>,
    /// Incoming note, then the GM drum key.
    pub drums: Vec<(u8, u8)>,
}

impl LayoutMaps {
    pub fn get(&self, kind: LayoutKind, incoming: u8) -> Option<LayoutItem> {
        match kind {
            LayoutKind::Keyboard => self.keyboard.iter().find(|(n, _)| *n == incoming).map(|(_, p)| LayoutItem::Pitch(*p)),
            LayoutKind::Guitar => {
                self.guitar.iter().find(|(n, _, _)| *n == incoming).map(|(_, s, f)| LayoutItem::Fret { string: *s, fret: *f })
            }
            LayoutKind::Drums => self.drums.iter().find(|(n, _)| *n == incoming).map(|(_, k)| LayoutItem::Drum(*k)),
        }
    }

    pub fn is_mapped(&self, item: LayoutItem) -> bool {
        match item {
            LayoutItem::Pitch(p) => self.keyboard.iter().any(|(_, q)| *q == p),
            LayoutItem::Fret { string, fret } => self.guitar.iter().any(|(_, s, f)| *s == string && *f == fret),
            LayoutItem::Drum(k) => self.drums.iter().any(|(_, d)| *d == k),
        }
    }

    /// The controller note currently stored on `item`, if it has one.
    pub fn incoming_of(&self, item: LayoutItem) -> Option<u8> {
        match item {
            LayoutItem::Pitch(p) => self.keyboard.iter().find(|(_, q)| *q == p).map(|(n, _)| *n),
            LayoutItem::Fret { string, fret } => self.guitar.iter().find(|(_, s, f)| *s == string && *f == fret).map(|(n, _, _)| *n),
            LayoutItem::Drum(k) => self.drums.iter().find(|(_, d)| *d == k).map(|(n, _)| *n),
        }
    }

    pub fn clear(&mut self, kind: LayoutKind) {
        match kind {
            LayoutKind::Keyboard => self.keyboard.clear(),
            LayoutKind::Guitar => self.guitar.clear(),
            LayoutKind::Drums => self.drums.clear(),
        }
    }

    /// A click-armed item takes the next note. Otherwise a note that is
    /// already in the layout plays, and a new note is stored on `armed`.
    pub fn interpret(&self, kind: LayoutKind, note: u8, armed: Option<LayoutItem>, from_click: bool) -> Option<MapAction> {
        if from_click {
            return armed.map(MapAction::Learn);
        }
        if let Some(item) = self.get(kind, note) {
            return Some(MapAction::Play(item));
        }
        armed.map(MapAction::Learn)
    }

    /// Store `incoming → item`, clearing any previous binding of that note
    /// or that item in the same layout.
    pub fn assign(&mut self, incoming: u8, item: LayoutItem) {
        match item {
            LayoutItem::Pitch(p) => {
                self.keyboard.retain(|(n, q)| *n != incoming && *q != p);
                self.keyboard.push((incoming, p));
            }
            LayoutItem::Fret { string, fret } => {
                self.guitar.retain(|(n, s, f)| *n != incoming && !(*s == string && *f == fret));
                self.guitar.push((incoming, string, fret));
            }
            LayoutItem::Drum(k) => {
                self.drums.retain(|(n, d)| *n != incoming && *d != k);
                self.drums.push((incoming, k));
            }
        }
    }

    /// The next item with no key, starting after `after` and wrapping once.
    /// `None` starts at the first item. `None` comes back when every item
    /// in the layout already has a key.
    pub fn next_unmapped(&self, kind: LayoutKind, after: Option<LayoutItem>) -> Option<LayoutItem> {
        let items = order(kind);
        if items.is_empty() {
            return None;
        }
        let start = after.and_then(|item| items.iter().position(|i| *i == item)).map(|i| i + 1).unwrap_or(0);
        items.iter().copied().cycle().skip(start).take(items.len()).find(|item| !self.is_mapped(*item))
    }
}

/// Left to right, top to bottom, in the order the picture is drawn.
fn order(kind: LayoutKind) -> Vec<LayoutItem> {
    match kind {
        LayoutKind::Keyboard => (PIANO_LO..=PIANO_HI).map(LayoutItem::Pitch).collect(),
        LayoutKind::Guitar => {
            (1..=GUITAR_STRINGS).flat_map(|string| (0..=GUITAR_FRETS).map(move |fret| LayoutItem::Fret { string, fret })).collect()
        }
        LayoutKind::Drums => {
            use drums::Group::{Cymbals, Drums, Feet, HiHat, Percussion};
            // The pad panel draws these groups left to right, and each
            // group in kit order.
            [Feet, Drums, HiHat, Cymbals, Percussion]
                .into_iter()
                .flat_map(|group| drums::KIT.iter().filter(move |piece| piece.group == group).map(|piece| LayoutItem::Drum(piece.key)))
                .collect()
        }
    }
}

/// "C2 (36)": the pitch name and the raw note a pad actually sends.
pub fn incoming_label(note: u8) -> String {
    format!("{} ({note})", tg_model::gm::note_name(note as i32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assign_keeps_one_key_and_one_item() {
        let mut maps = LayoutMaps::default();
        maps.assign(36, LayoutItem::Drum(36));
        maps.assign(36, LayoutItem::Drum(38));
        assert_eq!(maps.get(LayoutKind::Drums, 36), Some(LayoutItem::Drum(38)));
        assert!(!maps.is_mapped(LayoutItem::Drum(36)));
        maps.assign(40, LayoutItem::Drum(38));
        assert_eq!(maps.get(LayoutKind::Drums, 36), None);
        assert_eq!(maps.incoming_of(LayoutItem::Drum(38)), Some(40));
        // a different layout keeps its own meaning for the same note
        maps.assign(40, LayoutItem::Pitch(60));
        assert_eq!(maps.get(LayoutKind::Keyboard, 40), Some(LayoutItem::Pitch(60)));
        assert_eq!(maps.get(LayoutKind::Drums, 40), Some(LayoutItem::Drum(38)));
    }

    #[test]
    fn advance_skips_what_is_mapped_and_wraps() {
        let mut maps = LayoutMaps::default();
        assert_eq!(maps.next_unmapped(LayoutKind::Keyboard, None), Some(LayoutItem::Pitch(PIANO_LO)));
        maps.assign(1, LayoutItem::Pitch(PIANO_LO));
        maps.assign(2, LayoutItem::Pitch(PIANO_LO + 1));
        assert_eq!(maps.next_unmapped(LayoutKind::Keyboard, None), Some(LayoutItem::Pitch(PIANO_LO + 2)));
        maps.assign(3, LayoutItem::Pitch(PIANO_LO + 3));
        assert_eq!(maps.next_unmapped(LayoutKind::Keyboard, Some(LayoutItem::Pitch(PIANO_LO + 2))), Some(LayoutItem::Pitch(PIANO_LO + 4)));
        assert_eq!(maps.next_unmapped(LayoutKind::Keyboard, Some(LayoutItem::Pitch(PIANO_HI))), Some(LayoutItem::Pitch(PIANO_LO + 2)));
    }

    #[test]
    fn guitar_starts_on_the_open_first_string_and_drums_follow_the_pads() {
        let maps = LayoutMaps::default();
        assert_eq!(maps.next_unmapped(LayoutKind::Guitar, None), Some(LayoutItem::Fret { string: 1, fret: 0 }));
        assert_eq!(
            maps.next_unmapped(LayoutKind::Guitar, Some(LayoutItem::Fret { string: 1, fret: GUITAR_FRETS })),
            Some(LayoutItem::Fret { string: 2, fret: 0 })
        );
        // Feet are the first pad group, and the pedal is the first of them.
        assert_eq!(maps.next_unmapped(LayoutKind::Drums, None), Some(LayoutItem::Drum(44)));
    }

    #[test]
    fn a_mapped_key_plays_unless_an_item_was_clicked() {
        let mut maps = LayoutMaps::default();
        let kick = LayoutItem::Drum(36);
        maps.assign(40, kick);
        assert_eq!(maps.interpret(LayoutKind::Drums, 40, Some(LayoutItem::Drum(38)), false), Some(MapAction::Play(kick)));
        assert_eq!(maps.interpret(LayoutKind::Drums, 41, Some(LayoutItem::Drum(38)), false), Some(MapAction::Learn(LayoutItem::Drum(38))));
        // a click asks for the next note, even one that already plays something
        assert_eq!(maps.interpret(LayoutKind::Drums, 40, Some(LayoutItem::Drum(38)), true), Some(MapAction::Learn(LayoutItem::Drum(38))));
        maps.clear(LayoutKind::Drums);
        assert!(maps.drums.is_empty());
        assert_eq!(maps.interpret(LayoutKind::Drums, 40, None, false), None);
    }
}
