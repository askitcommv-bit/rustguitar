//! The user's own tuning presets (Track properties > Tuning preset > Save
//! as preset…), kept in the settings next to the built-in ones of
//! `tg_model::tuning`.

use serde::{Deserialize, Serialize};
use tg_model::GuitarString;

/// A saved tuning: open-string MIDI notes, string 1 (highest) first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomTuning {
    pub name: String,
    pub strings: Vec<u8>,
}

pub fn values(strings: &[GuitarString]) -> Vec<u8> {
    strings.iter().map(|s| s.value).collect()
}

/// The preset these strings are tuned to, built-in or the user's.
pub fn matching_name<'a>(strings: &[GuitarString], custom: &'a [CustomTuning]) -> Option<&'a str> {
    let v = values(strings);
    tg_model::tuning::PRESETS
        .iter()
        .find(|p| p.strings == v.as_slice())
        .map(|p| p.name)
        .or_else(|| custom.iter().find(|c| c.strings == v).map(|c| c.name.as_str()))
}

/// A name for new presets: the notes from the lowest string up, as
/// guitarists say a tuning ("C G C F A D").
pub fn suggested_name(strings: &[GuitarString]) -> String {
    strings.iter().rev().map(|s| note(s.value)).collect::<Vec<_>>().join(" ")
}

fn note(midi: u8) -> String {
    tg_model::gm::note_name(midi as i32).trim_end_matches(|c: char| c.is_ascii_digit() || c == '-').to_string()
}

/// Save `strings` as `name` (replacing a preset of the same name), keeping
/// the list sorted by name. Returns false for an empty name or no strings.
pub fn save(custom: &mut Vec<CustomTuning>, name: &str, strings: &[GuitarString]) -> bool {
    let name = name.trim();
    if name.is_empty() || strings.is_empty() {
        return false;
    }
    let preset = CustomTuning { name: name.to_string(), strings: values(strings) };
    match custom.iter_mut().find(|c| c.name.eq_ignore_ascii_case(name)) {
        Some(c) => *c = preset,
        None => custom.push(preset),
    }
    custom.sort_by_key(|c| c.name.to_lowercase());
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(v: &[u8]) -> Vec<GuitarString> {
        v.iter().map(|&value| GuitarString { value }).collect()
    }

    #[test]
    fn names_and_matches() {
        let drop_c = strings(&[62, 57, 53, 48, 43, 36]);
        assert_eq!(suggested_name(&drop_c), "C G C F A D");
        assert_eq!(matching_name(&strings(&tg_model::tuning::GUITAR_DROP_D), &[]), Some("Guitar - Drop D"));
        let mut custom = Vec::new();
        assert!(matching_name(&drop_c, &custom).is_none());
        assert!(save(&mut custom, "Drop C", &drop_c));
        assert_eq!(matching_name(&drop_c, &custom), Some("Drop C"));
        // same name (any case) replaces; empty names are refused
        let drop_b = strings(&[61, 56, 52, 47, 42, 35]);
        assert!(save(&mut custom, "drop c", &drop_b));
        assert_eq!(custom.len(), 1);
        assert_eq!(custom[0].strings, values(&drop_b));
        assert!(!save(&mut custom, "  ", &drop_b));
        assert!(save(&mut custom, "Baritone", &drop_b));
        assert_eq!(custom.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Baritone", "drop c"]);
    }
}
