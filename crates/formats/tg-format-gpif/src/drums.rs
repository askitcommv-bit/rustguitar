//! Guitar Pro 6 drum element/variation -> General MIDI key
//! (TuxGuitar's `GPXDrumkit` table).

/// (MIDI key, element, variation).
const DRUMKIT: &[(u8, i32, i32)] = &[
    (36, 0, 0),  // bass drum
    (37, 1, 2),  // side stick
    (38, 1, 0),  // snare
    (41, 5, 0),  // low floor tom
    (42, 10, 0), // closed hi-hat
    (43, 6, 0),  // high floor tom
    (44, 11, 0), // pedal hi-hat
    (45, 7, 0),  // low tom
    (46, 10, 2), // open hi-hat
    (47, 8, 0),  // low-mid tom
    (48, 9, 0),  // hi-mid tom
    (49, 12, 0), // crash 1
    (50, 9, 0),  // high tom (TuxGuitar maps element 9 twice; the last wins)
    (51, 15, 0), // ride
    (52, 16, 0), // china
    (53, 15, 2), // ride bell
    (55, 14, 0), // splash
    (56, 3, 0),  // cowbell
    (57, 13, 0), // crash 2
    (59, 15, 1), // ride 2 / edge
];

/// MIDI key for a GP6 drum element/variation. TuxGuitar dropped notes with
/// an unknown variation; this falls back to the element's variation 0.
pub fn midi_key(element: i32, variation: i32) -> Option<u8> {
    let find = |v: i32| DRUMKIT.iter().rev().find(|&&(_, e, var)| e == element && var == v).map(|&(k, _, _)| k);
    find(variation).or_else(|| find(0))
}

#[cfg(test)]
mod tests {
    #[test]
    fn lookup() {
        assert_eq!(super::midi_key(0, 0), Some(36));
        assert_eq!(super::midi_key(10, 2), Some(46));
        assert_eq!(super::midi_key(9, 0), Some(50));
        assert_eq!(super::midi_key(10, 1), Some(42));
        assert_eq!(super::midi_key(99, 0), None);
    }
}
