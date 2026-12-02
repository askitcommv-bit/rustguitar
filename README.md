# RustGuitar

A Rust rewrite of [TuxGuitar](https://github.com/helge17/tuxguitar), the open-source tablature editor and player.
It opens Guitar Pro 3–8, TuxGuitar and MIDI files, renders standard notation and tablature, edits them, and plays them through
a built-in SoundFont synthesizer or any system MIDI port.

```powershell
cargo run --release -p rustguitar -- samples\demo.gp5
```

Put any `.sf2` SoundFont in `soundfont/` (next to the executable or the working directory), or pick one in **Player → Choose SoundFont**.
Without one, RustGuitar plays through the first system MIDI port (on Windows, *Microsoft GS Wavetable Synth*).

## Workspace

| Crate | What it does |
|---|---|
| `tg-model` | Song model, exact timing, repeat expansion, editing operations (measure manager) |
| `tg-midi` | Song → timed MIDI performance (all effects, repeats, tempo map, channel routing), MIDI file export |
| `tg-player` | Real-time transport: lock-free engine, built-in synth (rustysynth + cpal), system MIDI (midir) |
| `tg-layout` | Toolkit-independent score layout: line breaking, justification, beat positions, hit testing |
| `tg-io` | Format detection and dispatch, atomic saving |
| `formats/tg-format-gtp` | Guitar Pro 3/4/5 reader, GP5 writer |
| `formats/tg-format-gpif` | Guitar Pro 6 (`.gpx`) and 7/8 (`.gp`) reader |
| `formats/tg-format-tg` | TuxGuitar `.tg` 2.0 reader and writer |
| `formats/tg-format-midi` | Standard MIDI file importer |
| `rustguitar-app` | The egui desktop application |

Every crate below the app is free of GUI code and has its own tests (`cargo test --workspace`, about 150 tests).

## MIDI player: what changed

TuxGuitar's sequencer woke up every 10 ms and advanced its tick counter by `round(elapsed ticks)`. That rounding accumulated
(at 120 BPM: 19.2 ticks per wake rounded to 19, about 1% slow), and every event was quantised to the 10 ms grid.

* **Sample-accurate:** with the built-in synth, the transport runs *inside* the audio callback and each event is applied at its exact
  sample. There is no timer thread. Tests check exact event times for any audio block size.
* **No drift:** every event has an absolute time from an exact tempo map, computed once.
* **Instant controls:** speed, mute/solo, metronome and loop changes apply immediately, with no re-parse.
* **Correct seeking:** controllers, programs and pitch bends are chased to the new position, and notes still sounding there are re-struck.
  TuxGuitar reset the synth instead.
* **No stuck notes:** the engine tracks exactly which notes sound; stop, seek and mute release just those. Overlapping same-pitch notes are
  resolved when the sequence is built.
* **Bends:** 14-bit pitch bend with a 12-semitone range set on every channel. TuxGuitar used 7-bit steps and a fudge factor
  (full bends about 3% sharp), and set the range only in exported files.
* **Better effects:** vibrato is time-based (5.5 Hz, ±¼ tone; TuxGuitar's was inaudible), slide in/out and legato slides play,
  and dead/palm-muted lengths are in real time.
* **Count-in** with an accented first click; **loop** any measure range; edits during playback are rebuilt in the background and swapped in at
  the same musical position.
* The UI never blocks on the audio thread or vice versa: commands go through a lock-free ring buffer, and retired memory is freed on the UI thread.
  The play cursor is extrapolated per frame and corrected for output latency, so it moves smoothly and matches what you hear.

## Bugs fixed (selection)

* **Timing:** one exact time base. Legacy 960-PPQ ticks could not represent 7-, 11- or 13-tuplets, and TuxGuitar kept two time bases that could
  drift apart.
* **Tempo:** non-quarter tempos are no longer truncated (eighth = 125 played as 62 instead of 62.5 quarter BPM).
* **Repeats:** some alternate-ending layouts never ended (`1 << n` wraps in Java), which hung the player. Now bounded and tested.
* **Transpose and swing:** transpose no longer shifts drum tracks and now applies to grace notes and trills. Swing follows the measure,
  not the song, so it is correct after odd-meter bars.
* **Editing:** a note longer than a measure no longer loops forever appending measures; it is split at the barline and tied. Edits in voice 2 keep
  voices consistent.
* **Saving and opening:** saving is atomic (write to a temp file, then rename). Files are detected by content, not just extension.
* **Robustness:** format readers never panic on malformed or truncated input; this is fuzzed in tests with every truncation and thousands of
  corruptions. Each format crate documents its own Java bug fixes at the top of its source.

## Performance

These figures come from a 2000-measure, 3-track, 50,000-note song (about 72 minutes), release build, measured with
`cargo run --release -p tg-io --example bench -- samples/big/demo.gp5`:

| Operation | Median |
|---|---|
| Parse GP5 | 27 ms |
| Parse `.tg` (8 MB XML) | 92 ms |
| Build full MIDI sequence (130k events) | 11 ms |
| Layout a track | 0.2 ms |
| Undo snapshot (one track) | 1.2 ms |
| UI frame (status bar readout) | 0.3–0.5 ms |

* **Allocator:** mimalloc replaces the Windows system allocator, giving 2–4× faster parsing, cloning and sequence builds.
* **Layout:** computed once per change and cached. Only visible systems and visible measure-grid cells are painted.
* **Startup:** the window shows first. The audio device opens and the 71 MB SoundFont parses on a background thread. Play pressed before then starts
  as soon as it is ready.

## Not ported yet

TuxGuitar has about 268k lines of Java. These parts are not in RustGuitar yet:

* Printing, and PDF/SVG/LilyPond/MusicXML/ASCII export.
* Power Tab (`.ptb`) and TablEdit (`.tef`) import.
* Audio (WAV) export.
* Chord editor, tuner, lyrics editing and display.
* Multi-track score view, measure copy/paste and selection ranges.
* Plugins, translations, and the Android app.

The model and format crates already carry chords, lyrics and markers, so most of these are UI work on top of the existing crates.

License: LGPL-2.1-or-later, same as TuxGuitar.
