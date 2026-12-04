//! Render a page with every clef, accidentals and rests, to check symbol
//! placement: `cargo run -p tg-render --example clefs -- out.pdf`

use tg_model::*;
use tg_render::page::{Pages, PrintOptions};

fn main() {
    let out = std::env::args().nth(1).expect("out.pdf");
    let mut song = Song::new_default();
    for _ in 0..3 {
        song.push_measure();
    }
    song.info.name = "Clefs".into();
    let clefs = [Clef::Treble, Clef::Bass, Clef::Alto, Clef::Tenor];
    for (m, &clef) in clefs.iter().enumerate() {
        song.headers[m].line_break = true;
        let h = song.headers[m].clone();
        let meas = &mut song.tracks[0].measures[m];
        meas.clef = clef;
        meas.key_signature = if m % 2 == 0 { 3 } else { -3 };
        meas.beats.clear();
        let q = QUARTER;
        let mut b = Beat::rest(h.start, Duration::new(NoteValue::Quarter));
        meas.beats.push(b.clone());
        // a note with an accidental outside the key, an eighth rest, eighths, a sixteenth rest
        b = Beat::rest(h.start + q, Duration::new(NoteValue::Quarter));
        b.voices[0].notes.push(Note::new(3, 1));
        meas.beats.push(b);
        b = Beat::rest(h.start + 2 * q, Duration::new(NoteValue::Eighth));
        meas.beats.push(b);
        b = Beat::rest(h.start + 2 * q + q / 2, Duration::new(NoteValue::Eighth));
        b.voices[0].notes.push(Note::new(2, 3));
        meas.beats.push(b);
        b = Beat::rest(h.start + 3 * q, Duration::new(NoteValue::Sixteenth));
        meas.beats.push(b);
        b = Beat::rest(h.start + 3 * q + q / 4, Duration::new(NoteValue::Sixteenth));
        b.voices[0].notes.push(Note::new(4, 2));
        meas.beats.push(b);
        b = Beat::rest(h.start + 3 * q + q / 2, Duration::new(NoteValue::Eighth));
        b.voices[0].notes.push(Note::new(1, 0));
        meas.beats.push(b);
    }
    song.normalize();
    let mut o = PrintOptions::new(vec![0]);
    o.tab = false;
    o.size = 1.6;
    o.title_block = false;
    let pages = Pages::new(&song, &o);
    let bytes = tg_render::pdf::write_pdf(&pages, &song, true, &Default::default()).unwrap();
    std::fs::write(&out, bytes).unwrap();
}
