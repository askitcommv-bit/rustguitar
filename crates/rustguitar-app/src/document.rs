//! The open song, its file and undo history.
//!
//! Undo stores snapshots of what an edit can touch: for note/beat edits that
//! is one track plus the measure headers (edits may append measures), which
//! keeps each undo step small even for big scores. Structural edits store the
//! whole song. The song lives in an `Arc` so the background sequence builder
//! can read a snapshot while the user keeps editing (copy-on-write).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tg_model::{MeasureHeader, Song, Track, fill_with_rests};

const MAX_UNDO: usize = 200;

/// A fresh song revision, unique across every document of this process.
///
/// Caches (the score layout, the playback sequence) are keyed on the
/// revision alone, so two different songs must never share one. A
/// per-document counter restarting at 1 made a newly opened file look
/// identical to the default song it replaced: the player kept the old
/// one-measure sequence and Play stayed silent in measure 1.
fn next_revision() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

enum Snapshot {
    Partial { track: usize, data: Box<Track>, headers: Vec<MeasureHeader> },
    Full(Box<Song>),
}

struct UndoEntry {
    label: &'static str,
    before: Snapshot,
    after: Snapshot,
}

pub struct Document {
    pub song: Arc<Song>,
    pub path: Option<PathBuf>,
    pub dirty: bool,
    /// Identifies the song content: changes on every edit and is unique
    /// across documents (drives layout/sequence caches). Never 0.
    pub revision: u64,
    undo: Vec<UndoEntry>,
    redo: Vec<UndoEntry>,
}

impl Document {
    pub fn new(song: Song, path: Option<PathBuf>) -> Self {
        Document { song: Arc::new(song), path, dirty: false, revision: next_revision(), undo: Vec::new(), redo: Vec::new() }
    }

    pub fn title(&self) -> String {
        let name = self
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_else(|| if self.song.info.name.is_empty() { "Untitled".into() } else { self.song.info.name.clone() });
        if self.dirty { format!("{name} *") } else { name }
    }

    fn partial(song: &Song, track: usize) -> Snapshot {
        Snapshot::Partial { track, data: Box::new(song.tracks[track].clone()), headers: song.headers.clone() }
    }

    fn restore(song: &mut Song, snap: &Snapshot) {
        match snap {
            Snapshot::Full(s) => *song = (**s).clone(),
            Snapshot::Partial { track, data, headers } => {
                song.headers = headers.clone();
                if let Some(t) = song.tracks.get_mut(*track) {
                    *t = (**data).clone();
                }
                // Other tracks may have gained/lost appended (rest-only) measures.
                let n = song.headers.len();
                song.update_starts();
                for (ti, t) in song.tracks.iter_mut().enumerate() {
                    if ti == *track {
                        continue;
                    }
                    for mi in 0..n {
                        if t.measures[mi].beats.is_empty() {
                            let h = &song.headers[mi];
                            fill_with_rests(&mut t.measures[mi], h.start, h.length());
                        }
                    }
                }
            }
        }
    }

    fn push(&mut self, entry: UndoEntry) {
        self.undo.push(entry);
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.dirty = true;
        self.revision = next_revision();
    }

    /// Edit notes/beats of one track. `f` returns whether anything changed.
    pub fn edit_track(&mut self, label: &'static str, track: usize, f: impl FnOnce(&mut Song) -> bool) -> bool {
        if track >= self.song.tracks.len() {
            return false;
        }
        let before = Self::partial(&self.song, track);
        let song = Arc::make_mut(&mut self.song);
        if !f(song) {
            return false;
        }
        let after = Self::partial(&self.song, track);
        self.push(UndoEntry { label, before, after });
        true
    }

    /// Edit anything (tracks, headers, channels, info).
    pub fn edit_song(&mut self, label: &'static str, f: impl FnOnce(&mut Song) -> bool) -> bool {
        let before = Snapshot::Full(Box::new((*self.song).clone()));
        let song = Arc::make_mut(&mut self.song);
        if !f(song) {
            return false;
        }
        let after = Snapshot::Full(Box::new((*self.song).clone()));
        self.push(UndoEntry { label, before, after });
        true
    }

    /// Change that should not be undoable (mixer moves, solo/mute) but still
    /// marks the file modified.
    pub fn tweak(&mut self, f: impl FnOnce(&mut Song)) {
        f(Arc::make_mut(&mut self.song));
        self.dirty = true;
        self.revision = next_revision();
    }

    /// Turn a series of `tweak`s made since `before` (e.g. while a dialog was
    /// open and applying changes live) into one undo step. Nothing is
    /// recorded if the song ended up unchanged.
    pub fn record_since(&mut self, label: &'static str, before: Song) {
        if *self.song == before {
            return;
        }
        let after = Snapshot::Full(Box::new((*self.song).clone()));
        self.push(UndoEntry { label, before: Snapshot::Full(Box::new(before)), after });
    }

    /// Put the song back to `before` after live tweaks were cancelled.
    pub fn revert_to(&mut self, before: Song) {
        if *self.song != before {
            self.tweak(|s| *s = before);
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo_label(&self) -> Option<&'static str> {
        self.undo.last().map(|e| e.label)
    }

    pub fn redo_label(&self) -> Option<&'static str> {
        self.redo.last().map(|e| e.label)
    }

    pub fn undo(&mut self) -> bool {
        let Some(e) = self.undo.pop() else { return false };
        Self::restore(Arc::make_mut(&mut self.song), &e.before);
        self.redo.push(e);
        self.dirty = true;
        self.revision = next_revision();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(e) = self.redo.pop() else { return false };
        Self::restore(Arc::make_mut(&mut self.song), &e.after);
        self.undo.push(e);
        self.dirty = true;
        self.revision = next_revision();
        true
    }

    pub fn mark_saved(&mut self, path: PathBuf) {
        self.path = Some(path);
        self.dirty = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_model::{BeatRef, Duration, NoteValue};

    #[test]
    fn revisions_are_unique_across_documents() {
        // The app starts with a default document, then replaces it with an
        // opened file. Playback and layout caches compare revisions only,
        // so the replacement must not reuse the old document's revision,
        // edited or not.
        let mut first = Document::new(Song::new_default(), None);
        let opened = Document::new(Song::new_default(), None);
        assert_ne!(first.revision, opened.revision);
        assert_ne!(first.revision, 0);

        let before = first.revision;
        first.tweak(|s| s.info.name = "x".into());
        assert_ne!(first.revision, before);
        let reopened = Document::new(Song::new_default(), None);
        assert!(![before, first.revision, opened.revision].contains(&reopened.revision));
    }

    #[test]
    fn undo_redo_partial_with_appended_measures() {
        let mut song = Song::new_default();
        song.tracks.push(song.tracks[0].clone());
        let mut doc = Document::new(song, None);
        let r = BeatRef { track: 0, measure: 0, beat: 0 };
        doc.edit_track("note", 0, |s| s.set_note(r, 0, 1, 5));
        doc.edit_track("dur", 0, |s| s.set_duration(r, 0, Duration::new(NoteValue::Whole).with_dots(true, false)));
        assert_eq!(doc.song.measure_count(), 2);
        assert_eq!(doc.song.tracks[1].measures.len(), 2);
        doc.undo();
        assert_eq!(doc.song.measure_count(), 1);
        assert_eq!(doc.song.tracks[1].measures.len(), 1);
        doc.redo();
        assert_eq!(doc.song.measure_count(), 2);
        assert!(!doc.song.tracks[1].measures[1].beats.is_empty());
        doc.undo();
        doc.undo();
        assert!(doc.song.note(r, 0, 1).is_none());
        assert!(!doc.can_undo());
    }
}
