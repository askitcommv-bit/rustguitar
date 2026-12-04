//! How a track's lyric text maps onto its notes.
//!
//! A track keeps its lyrics as one plain text ([`Lyrics`]), the way TuxGuitar
//! and Guitar Pro store them. The text is split into syllables:
//!
//! * whitespace (spaces, line breaks) separates words;
//! * `-` inside a word separates its syllables, and the hyphen is drawn
//!   between them (`gon-na` is two notes, "gon -  na");
//! * a lone `_` takes a note without any text, to skip a note.
//!
//! Starting at bar [`Lyrics::from`], each beat that starts a new note in
//! voice 1 takes the next syllable. Rests and beats whose notes are all tied
//! take none: a tied note carries on the syllable before it, which is also
//! how Guitar Pro places lyrics.
//!
//! Every consumer (score, print, MusicXML) uses [`place`] so they agree on
//! which note gets which syllable, and the editor changes one syllable in
//! place with [`replace_syllable`], keeping the rest of the text (line
//! breaks included) as the user wrote it.

use crate::song::{Beat, Lyrics, Track};
use std::ops::Range;

/// One syllable of the lyric text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Syllable {
    /// Byte range of the syllable in the text (empty for `_`).
    pub range: Range<usize>,
    /// The word continues on the next syllable (draw a hyphen after it).
    pub hyphen: bool,
}

impl Syllable {
    pub fn text<'a>(&self, text: &'a str) -> &'a str {
        &text[self.range.clone()]
    }
}

/// Split a lyric text into syllables.
pub fn syllables(text: &str) -> Vec<Syllable> {
    let mut out = Vec::new();
    let mut i = 0;
    let bytes = text.as_bytes();
    while i < bytes.len() {
        // skip whitespace
        let Some(c) = text[i..].chars().next() else { break };
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }
        // one word: up to the next whitespace
        let start = i;
        let end = text[i..].find(char::is_whitespace).map_or(text.len(), |k| i + k);
        let word = &text[start..end];
        if word == "_" {
            out.push(Syllable { range: start..start, hyphen: false });
        } else {
            let mut pos = start;
            for (k, part) in word.split('-').enumerate() {
                let part_start = if k == 0 { pos } else { pos + 1 };
                pos = part_start + part.len();
                if part.is_empty() {
                    continue;
                }
                // a hyphen follows when this part is not the word's end
                out.push(Syllable { range: part_start..pos, hyphen: pos < end });
            }
        }
        i = end;
    }
    out
}

/// Whether a beat takes a syllable: voice 1 starts at least one new
/// (untied) note there.
pub fn takes_syllable(beat: &Beat) -> bool {
    let v = &beat.voices[0];
    !v.empty && v.notes.iter().any(|n| !n.tied)
}

/// A syllable placed on a beat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub measure: usize,
    pub beat: usize,
    /// Index into [`syllables`] of the track's text.
    pub index: usize,
    /// Syllable text (empty for `_`).
    pub text: String,
    pub hyphen: bool,
}

/// The beats that can take syllables, in order, from the lyrics' start bar.
pub fn slots(track: &Track) -> impl Iterator<Item = (usize, usize)> + '_ {
    let first = (track.lyrics.from.max(1) - 1) as usize;
    track
        .measures
        .iter()
        .enumerate()
        .skip(first)
        .flat_map(|(m, measure)| measure.beats.iter().enumerate().filter(|(_, b)| takes_syllable(b)).map(move |(b, _)| (m, b)))
}

/// Every syllable of a track with the beat it falls on, in score order.
/// Syllables beyond the last note are not placed.
pub fn place(track: &Track) -> Vec<Placed> {
    let text = &track.lyrics.text;
    let syl = syllables(text);
    if syl.is_empty() {
        return Vec::new();
    }
    slots(track)
        .zip(syl.iter().enumerate())
        .map(|((measure, beat), (index, s))| Placed { measure, beat, index, text: s.text(text).to_string(), hyphen: s.hyphen })
        .collect()
}

/// Index of the syllable slot at a beat (`None` when the beat takes no
/// syllable or lies before the lyrics' start bar).
pub fn slot_index(track: &Track, measure: usize, beat: usize) -> Option<usize> {
    slots(track).position(|s| s == (measure, beat))
}

/// The syllable index a beat edits, and the lyrics to edit: when the beat
/// lies before the start bar, the start moves back to the beat's bar and `_`
/// placeholders keep the existing syllables on their notes. An empty text
/// starts at the beat's bar. `None` when the beat takes no syllable.
pub fn edit_target(track: &Track, measure: usize, beat: usize) -> Option<(Lyrics, usize)> {
    let b = track.measures.get(measure)?.beats.get(beat)?;
    if !takes_syllable(b) {
        return None;
    }
    let bar = measure as u32 + 1;
    let lyrics = &track.lyrics;
    if lyrics.text.trim().is_empty() {
        return Some((Lyrics { from: bar, text: String::new() }, 0));
    }
    if bar >= lyrics.from.max(1) {
        return slot_index(track, measure, beat).map(|i| (lyrics.clone(), i));
    }
    // slots from this bar up to the old start: placeholders before the text
    let mut moved = track.clone();
    moved.lyrics.from = bar;
    let old_first = (lyrics.from.max(1) - 1) as usize;
    let gap = slots(&moved).take_while(|&(m, _)| m < old_first).count();
    let index = slot_index(&moved, measure, beat)?;
    let text = format!("{}{}", "_ ".repeat(gap), lyrics.text);
    Some((Lyrics { from: bar, text }, index))
}

/// Replace syllable `index` of `lyrics` with `new` (no whitespace; `-` is
/// not allowed inside it), followed by a hyphen when `hyphen` is set.
/// Missing syllables up to `index` are filled with `_`. An empty `new`
/// becomes `_` so the following syllables stay on their notes.
pub fn replace_syllable(lyrics: &Lyrics, index: usize, new: &str, hyphen: bool) -> Lyrics {
    let text = &lyrics.text;
    let new: String = new.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    let syl = syllables(text);
    let mut out = String::with_capacity(text.len() + new.len() + 4);
    if index < syl.len() {
        let s = &syl[index];
        // the syllable itself plus its separator (up to the next syllable)
        // (a `_` has an empty range at its own position)
        let start = s.range.start;
        let sep_end = syl.get(index + 1).map_or(text.len(), |n| n.range.start);
        let old_sep = &text[s.range.end..sep_end];
        let old_sep = if s.range.is_empty() { old_sep.strip_prefix('_').unwrap_or(old_sep) } else { old_sep };
        out.push_str(&text[..start]);
        push_syllable(&mut out, &new);
        out.push_str(&separator(old_sep, hyphen, index + 1 < syl.len()));
        out.push_str(&text[sep_end..]);
    } else {
        out.push_str(text.trim_end());
        let trailing_hyphen = syl.last().is_some_and(|s| s.hyphen) || text.trim_end().ends_with('-');
        for _ in syl.len()..index {
            if !out.is_empty() && !out.ends_with('-') {
                out.push(' ');
            }
            out.push('_');
        }
        if !out.is_empty() && !(trailing_hyphen && index == syl.len()) {
            out.push(' ');
        }
        push_syllable(&mut out, &new);
        if hyphen {
            out.push('-');
        }
    }
    Lyrics { from: lyrics.from, text: out }
}

fn push_syllable(out: &mut String, s: &str) {
    out.push_str(if s.is_empty() { "_" } else { s });
}

/// The separator to write after a replaced syllable.
fn separator(old: &str, hyphen: bool, has_next: bool) -> String {
    if !has_next {
        return if hyphen { "-".into() } else { old.trim_start_matches('-').to_string() };
    }
    let rest = old.trim_start_matches('-');
    if hyphen {
        // keep a word together: hyphen, no whitespace
        if rest.trim().is_empty() { "-".into() } else { format!("-{}", rest.trim_start()) }
    } else if rest.is_empty() {
        " ".into()
    } else if rest.starts_with(char::is_whitespace) {
        rest.to_string()
    } else {
        format!(" {rest}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::song::{Beat, Measure, Note, Track, Voice};
    use crate::time::Duration;

    fn texts(t: &str) -> Vec<(String, bool)> {
        syllables(t).iter().map(|s| (s.text(t).to_string(), s.hyphen)).collect()
    }

    #[test]
    fn splits_words_and_syllables() {
        assert_eq!(
            texts("I'm gon-na\nfly _ a-way-"),
            vec![
                ("I'm".into(), false),
                ("gon".into(), true),
                ("na".into(), false),
                ("fly".into(), false),
                ("".into(), false),
                ("a".into(), true),
                ("way".into(), true),
            ]
        );
        assert!(syllables("  \n ").is_empty());
        assert_eq!(texts("a--b"), vec![("a".into(), true), ("b".into(), false)]);
    }

    fn track(beats: &[(bool, bool)]) -> Track {
        // (has note, tied)
        let mut t = Track::new("t", 1, &crate::tuning::GUITAR_STANDARD);
        let mut m = Measure::default();
        for (i, &(note, tied)) in beats.iter().enumerate() {
            let mut b = Beat::new(i as i64 * 960);
            b.voices[0] = if note {
                let mut n = Note::new(1, 0);
                n.tied = tied;
                Voice { duration: Duration::default(), notes: vec![n], empty: false, direction: Default::default() }
            } else {
                Voice::rest(Duration::default())
            };
            m.beats.push(b);
        }
        t.measures = vec![m];
        t
    }

    #[test]
    fn skips_rests_and_tied_notes() {
        let mut t = track(&[(true, false), (false, false), (true, true), (true, false)]);
        t.lyrics = Lyrics { from: 1, text: "one two three".into() };
        let p = place(&t);
        assert_eq!(p.iter().map(|p| (p.beat, p.text.as_str())).collect::<Vec<_>>(), vec![(0, "one"), (3, "two")]);
        assert_eq!(slot_index(&t, 0, 3), Some(1));
        assert_eq!(slot_index(&t, 0, 1), None);
    }

    fn rep(text: &str, i: usize, new: &str, hyphen: bool) -> String {
        replace_syllable(&Lyrics { from: 1, text: text.into() }, i, new, hyphen).text
    }

    #[test]
    fn replaces_in_place() {
        assert_eq!(rep("I'm gon-na\nfly", 1, "won", true), "I'm won-na\nfly");
        assert_eq!(rep("I'm gon-na\nfly", 1, "go", false), "I'm go na\nfly");
        assert_eq!(rep("I'm gon na\nfly", 1, "gon", true), "I'm gon-na\nfly");
        assert_eq!(rep("I'm gon-na\nfly", 3, "high", false), "I'm gon-na\nhigh");
        assert_eq!(rep("a _ c", 1, "b", false), "a b c");
        assert_eq!(rep("a b c", 1, "", false), "a _ c");
    }

    #[test]
    fn edit_target_moves_the_start_back() {
        let mut t = track(&[(true, false), (true, false), (true, false)]);
        t.measures.push(t.measures[0].clone());
        t.lyrics = Lyrics { from: 2, text: "la di".into() };
        // a beat in bar 1: two placeholders for bar 1's other notes before it
        let (l, i) = edit_target(&t, 0, 1).unwrap();
        assert_eq!((l.from, l.text.as_str(), i), (1, "_ _ _ la di", 1));
        // inside the lyrics: unchanged
        let (l, i) = edit_target(&t, 1, 1).unwrap();
        assert_eq!((l.from, i), (2, 1));
        // empty lyrics start where you type
        t.lyrics.text.clear();
        assert_eq!(edit_target(&t, 1, 2).map(|(l, i)| (l.from, i)), Some((2, 0)));
    }

    #[test]
    fn appends_past_the_end() {
        assert_eq!(rep("", 0, "la", false), "la");
        assert_eq!(rep("la", 3, "di", true), "la _ _ di-");
        assert_eq!(rep("la-", 1, "da", false), "la-da");
        assert_eq!(rep("la\n", 1, "da", false), "la da");
    }
}
