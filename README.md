# RustGuitar

A Rust rewrite of [TuxGuitar](https://github.com/helge17/tuxguitar), the open-source tablature editor and player.
It opens Guitar Pro 3–8, TuxGuitar 1.x & 2.x, TablEdit (`.tef`), Power Tab 1.7, MusicXML and MIDI files, renders standard notation and tablature, edits them, saves `.tg`, `.gp` and `.gp5`, exports PDF, SVG, MusicXML, ASCII tab, LilyPond, MIDI and audio stems, and plays through
a built-in SoundFont synthesizer (with per-track guitar/bass amp & cabinet modeling) or any system MIDI port.

**❤️ [Support RustGuitar](https://askit.fun/rustguitar/support/)**: RustGuitar is free, with no ads and no tracking. If it's useful to you, a contribution keeps it going.

```powershell
cargo run --release -p rustguitar -- samples\demo.gp5
```

Put any `.sf2` SoundFont in `soundfont/` (next to the executable or the working directory), or pick one in **Player → Get SoundFonts**.
Without one, Windows plays through *Microsoft GS Wavetable Synth*. macOS and Linux have no built-in MIDI synthesizer, so the first launch offers to download GeneralUser GS, a free General MIDI SoundFont.

On Linux, download a prebuilt release tarball from GitHub Releases (`scripts/package-linux.sh`, built by `.github/workflows/linux.yml`) or build it from source with one script: see [Building on Linux](#building-on-linux).
macOS builds are made by GitHub Actions: see [Building on macOS](#building-on-macos).

## Building on Linux

RustGuitar builds from source on any common Linux desktop (Ubuntu, Debian, Mint, Fedora, Arch, openSUSE and their relatives),
under X11 or Wayland. The Windows release is a download; on Linux you build it yourself, which takes one script.

**1. Install the build tools.** Rust 1.95 or newer from [rustup](https://rustup.rs) (distribution packages of Rust are
usually older), plus a C compiler, pkg-config and the ALSA headers:

| Distribution | Build packages |
|---|---|
| Debian, Ubuntu, Mint, Pop!_OS | `sudo apt install build-essential pkg-config libasound2-dev git` |
| Fedora | `sudo dnf install gcc pkgconf-pkg-config alsa-lib-devel git` |
| Arch, Manjaro, EndeavourOS | `sudo pacman -S --needed base-devel alsa-lib git` |
| openSUSE | `sudo zypper install gcc pkg-config alsa-devel git` |

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

**2. Get the source.**

```sh
git clone https://github.com/askitcommv-bit/rustguitar && cd rustguitar
```

**3. Build and install.**

```sh
scripts/build-linux.sh --install
```

The script checks your system first and, if something is missing, prints the install command for your distribution. Then it
builds the release (a few minutes: the whole program is optimised at once) and installs it for you alone, without sudo:
the program in `~/.local/bin/rustguitar`, a **RustGuitar** entry in your applications menu (under Multimedia / Sound & Video)
with its icon, and "Open with RustGuitar" for `.gp`, `.gpx`, `.gp3`–`.gp5`, `.tg`, MIDI and `.rgproj` files.

* `scripts/build-linux.sh` without `--install` only builds `target/release/rustguitar`.
* `--check` only checks the system; `--uninstall` removes the install (your settings stay).
* `--prefix /usr/local --no-build` installs a build system-wide (run that one with sudo, after building as yourself).
* Plain cargo works too: `cargo build --release -p rustguitar`.

**4. Launch it** from the applications menu (**RustGuitar**), or from a terminal:

```sh
rustguitar samples/demo.gp5
```

**Updating:** Help → Check for updates (and the status bar) says when a new version is out. Then run
`git pull && scripts/build-linux.sh --install` again.

### Recommended extras

RustGuitar runs without these, and says what is missing when it matters. `scripts/build-linux.sh --check` lists what you
have and prints one install command for the rest.

| For | Debian / Ubuntu | Fedora | Arch |
|---|---|---|---|
| Online features: update check, SoundFont downloads, supporters' shout-outs | `curl` | `curl` | `curl` |
| Opening links; printing (through your PDF viewer) | `xdg-utils` | `xdg-utils` | `xdg-utils` |
| Clefs and rests drawn with a real music font (otherwise letters and simple shapes) | `fonts-noto-core` | `google-noto-music-fonts` | `noto-fonts` |
| MP3, FLAC, AAC, OGG and Opus audio tracks and export (WAV needs nothing) | `ffmpeg` | `ffmpeg-free` | `ffmpeg` |
| File dialogs (GNOME and KDE already have them) | `xdg-desktop-portal-gtk` or `zenity` | same | same |

### How it differs from the Windows build

* **Sound:** the built-in SoundFont synthesizer plays through ALSA, which PipeWire and PulseAudio also serve. Linux has no
  built-in MIDI synthesizer like Windows', so the first launch offers to download GeneralUser GS. **Player → Get SoundFonts…**
  lists that set and others. SoundFonts installed by the system (`fluid-soundfont-gm`, `timgm6mb-soundfont`) in `/usr/share/sounds/sf2` or
  `/usr/share/soundfonts` are found by themselves. Software synths such as FluidSynth and hardware synths show up as MIDI ports;
  ALSA's silent *Midi Through* port is never chosen on its own.
* **Online:** HTTPS goes through the system's `curl` (its certificates, and `https_proxy` / `no_proxy`), so there is still no
  TLS library in the program.
* **Updates:** the app checks GitHub and shows what's new, then gives the rebuild command (it doesn't replace itself).
* **Printing:** File → Print → **Print…** opens the pages as a PDF in your PDF viewer, whose print dialog picks the printer,
  copies and pages. **Export PDF…** is the same as on Windows.
* **FFmpeg** is your system's (`ffmpeg` on the PATH, or a copy you choose); RustGuitar shows the install command when it needs it.
* **Fonts:** text uses DejaVu Sans (or fontconfig's sans-serif). Clefs and rests use Noto Music, FreeSerif or Symbola, or any font
  fontconfig finds with the musical symbols. Without one, clefs are letters, rests simple shapes and the duration buttons
  fractions, and a one-time tip names the package to install.
* **Where things are:** settings, SoundFonts and caches in `~/.local/share/rustguitar` (`$XDG_DATA_HOME/rustguitar`). The window
  identifies itself as `fun.askit.RustGuitar` (Wayland app id, X11 class), the name of its menu entry and icon.

### Troubleshooting

* **No sound:** pick a SoundFont (Player menu). If the status bar reports an audio error, check that your sound server
  provides ALSA (`pipewire-alsa` or `pulseaudio` with `libasound2-plugins`).
* **Force X11 under Wayland:** `WAYLAND_DISPLAY= rustguitar`.
* **File dialogs don't open:** install a desktop portal backend (`xdg-desktop-portal-gtk`) or `zenity`.
* **Graphics:** it needs OpenGL 2 or GLES 2 (Mesa is enough, including its software renderer in virtual machines).
* **WSL2 (Windows Subsystem for Linux):** it runs under WSLg, with sound through WSLg's PulseAudio. The stock WSL kernel has no
  ALSA sequencer, so MIDI ports aren't available there (the built-in synth works).
* `RUST_LOG=info rustguitar` prints diagnostics to the terminal, such as which font files it uses.

## Building on macOS

The Windows and Linux machines this project is built on cannot produce a Mac app. GitHub Actions does it, the same way as the
OpenRig tools: an Apple Silicon runner builds a universal binary (Apple silicon and Intel) for macOS 11 and newer.

**Actions → macOS build → Run workflow**, or push a `v*` tag (for example `v0.1.14`). The run uploads
`RustGuitar-v<version>-macOS.dmg` and `.zip`, with `.sha256` checksums, and attaches them to the tag's GitHub release when one exists.

The app is ad-hoc signed, so the first launch needs **Open Anyway** in System Settings. macOS has no built-in MIDI synthesizer, so that same first launch offers to download a SoundFont (GeneralUser GS) before a song can be heard. Developer ID signing and notarization run
only when the repository secrets are set (`MACOS_CERT_P12_BASE64`, `MACOS_CERT_PASSWORD`, `MACOS_SIGN_IDENTITY`, `APPLE_ID`,
`APPLE_TEAM_ID`, `APPLE_APP_PASSWORD`). Every push also runs the tests on macOS, without packaging, so the Mac build cannot quietly break.

## Building for Android

RustGuitar runs on Android 10+ (API 29+) phones and tablets using the exact same Rust/egui interface over `NativeActivity`, AAudio (`cpal`), and Android's Storage Access Framework — packaged with the Android SDK tools directly (no Gradle).

**Requirements:** Android SDK (`platform-tools`, `build-tools`, platform jar), NDK r26+, JDK 17+, `cargo-ndk`, and Rust targets (`rustup target add aarch64-linux-android x86_64-linux-android`).

```powershell
# Universal release APK (arm64-v8a + x86_64) in dist\android\
powershell -ExecutionPolicy Bypass -File scripts\package-android.ps1

# Install directly to a connected tablet or emulator over ADB:
powershell -ExecutionPolicy Bypass -File scripts\package-android.ps1 -Abi arm64-v8a -Install -Device <adb-serial>
```

* **Sound:** built-in `rustysynth` + `tg-amp` DSP over AAudio. First launch offers a one-tap download of GeneralUser GS via Android's native `HttpURLConnection`.
* **Files:** Open/Save/Export use Android's Storage Access Framework (`ACTION_OPEN_DOCUMENT` / `ACTION_CREATE_DOCUMENT`), and tapping `.gp`/`.gp5`/`.gpx`/`.tg`/`.tef`/`.ptb`/`.mid` files in Android Files opens them directly in RustGuitar. A copy of `demo.gp5` is placed in `Android/data/fun.askit.rustguitar/files/Songs/` on first launch.
* **Display & navigation:** respects edge-to-edge system bars, display cutouts, and soft keyboard insets; Back dismisses open dialogs/windows before sending the app to the background.

## Building a Windows release

Every build handed out has its own version. Bump `version` under `[workspace.package]` in `Cargo.toml` (patch number: 0.1.1, 0.1.2, …),
commit, then:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\package.ps1
```

This builds into `target\package` (so a copy running from `target\release` doesn't get in the way) and writes:

* `dist\RustGuitar-v<version>.exe`: the app, with its icon and version information (Explorer → Properties → Details) built in.
* `dist\RustGuitar-v<version>.exe.sha256`: its SHA-256 in `sha256sum` format, for the GitHub release.
* `dist\build-manifest-v<version>.json`: version, build number, commit, size and SHA-256.
* `dist\symbols\RustGuitar-v<version>.pdb`: the debug symbols (line tables) of that exact build. They are not needed to run the app and
  are not shipped with it, but they turn a crash stack trace or a profile of that build into function names and line numbers.

The script refuses to overwrite an existing version. The window title shows the version, the build number (commit count) and the
short commit hash, with `+` when the build had uncommitted changes (`src/build_info.rs`, stamped by `build.rs`).
The icon is drawn by `tools/make-icon` (`cargo run -p make-icon` regenerates `assets/icon/`).

To publish, create a GitHub release tagged `v<version>` and attach `RustGuitar-v<version>.exe` and its `.sha256`.

## Updates and support

**Help → Check for updates…** asks GitHub for the latest release of the repository in `src/product.rs` (`GITHUB_REPO`; the
`RUSTGUITAR_UPDATE_REPO` environment variable overrides it, e.g. `owner/fork`). When it is newer, the window shows the release notes
and **Download & restart** downloads `RustGuitar-v<version>.exe`, checks that it is a complete Windows program (size, `MZ`/`PE`
header) and, when the release has the `.sha256` file, that its SHA-256 matches. Nothing is replaced unless every check passes.
The new exe is staged next to the running one and swapped in when RustGuitar closes (through the usual "save your changes?" prompt),
then started again. A versioned portable copy (`RustGuitar-v0.1.1.exe`) becomes `RustGuitar-v0.1.2.exe` in the same folder;
a renamed copy, or one in a folder it can't write, is replaced in place.

A quiet check also runs 5 seconds after startup. It reuses the last answer for 12 hours (`update_check.json`), says nothing when
offline, and shows an **Update v…** pill in the top bar when a new version is out. Startup never waits on the network.

RustGuitar is free; the heart in the top bar (and **Help → Support RustGuitar…**) opens the askit.fun support window: the support
page link, the supporters' shout-outs and the credits. A small welcome card asks once on first launch and never again, however it is
closed. The shout-outs are fetched only when that window opens, cached (`supporters.json`) and shown from the cache at once next
time; offline it shows the saved list with a note. The app never takes payment, it only opens the support page in the browser.

HTTPS goes through the operating system, so no HTTP or TLS crate is built in: Windows WinHTTP (system proxy, certificates and
TLS), and on Linux the `curl` program. Builds from source (Linux) only check for updates: they show what's new and the rebuild
command instead of downloading. The state files live in the app's data folder (`%APPDATA%\RustGuitar\data`,
`~/.local/share/rustguitar` on Linux). This is all in the
`rg-services` crate (no GUI code); the windows are in `rustguitar-app/src/services/`.

## Workspace

| Crate | What it does |
|---|---|
| `tg-model` | Song model, exact timing, repeat expansion, editing operations (measure manager) |
| `tg-midi` | Song → timed MIDI performance (all effects, repeats, tempo map, channel routing), MIDI file export |
| `tg-player` | Real-time transport: lock-free engine, built-in synth (rustysynth + cpal), system MIDI (midir) |
| `tg-layout` | Toolkit-independent score layout: line breaking, justification, beat positions, lyric placement, hit testing |
| `tg-render` | The score painter behind a small `Canvas` trait (screen, PDF and printer draw the same code), chord diagrams, printed pages, PDF export |
| `tg-pdf` | Minimal PDF writer: vector pages, subset-embedded TrueType text shaped like egui's (selectable and searchable) |
| `tg-chords` | Chord naming, spelling, parsing, playable voicings for any tuning, fingering and barres |
| `tg-tuner` | Microphone capture and pitch detection for the tuner |
| `tg-audio` | WAV and FLAC writers (streaming, dithered, MD5-verified FLAC), WAV reading, FFmpeg decode/encode |
| `tg-amp` | Real-time guitar/bass amp & cabinet DSP: 2× oversampled tube drive, 3-band EQ + presence, built-in cab or custom `.wav` IR convolution, stereo reverb |
| `tg-stretch` | Real-time pitch-preserving time-stretching for audio tracks (phase vocoder with phase locking and transient lock) |
| `tg-io` | Format detection and dispatch, atomic saving, ASCII tab and LilyPond exporters |
| `formats/tg-format-gtp` | Guitar Pro 3/4/5 reader, GP5 writer |
| `formats/tg-format-gpif` | Guitar Pro 6 (`.gpx`) and 7/8 (`.gp`) reader, Guitar Pro 7/8 (`.gp`) writer |
| `formats/tg-format-tg` | TuxGuitar `.tg` 1.0–1.5 binary reader and 2.0 XML reader/writer |
| `formats/tg-format-midi` | Standard MIDI file importer |
| `formats/tg-format-musicxml` | MusicXML 4.0 reader and writer (`.musicxml`, compressed `.mxl`) |
| `formats/tg-format-ptb` | Power Tab 1.7 (`.ptb`) reader |
| `formats/tg-format-tef` | TablEdit v2 and v3 (`.tef`) reader |
| `rg-services` | GitHub Releases updater and askit.fun support wall: release check, verified download, self-swap, cached shout-outs; FFmpeg and SoundFont downloads (HTTPS through WinHTTP or curl, no GUI) |
| `rustguitar-app` | The egui desktop & Android application |

Every crate below the app is free of GUI code and has its own tests (`cargo test --workspace`, about 400 tests).

## Selection, clipboard and multi-track view

* **Select** beats by dragging across the tablature or an empty part of the staff, with Shift+drag from a note,
  Shift+Left/Right or Shift+click, whole measures with
  Ctrl+Shift+Left/Right, all measures of a track with Ctrl+A. A selection belongs to the current track (and, for beats, the current
  voice); Escape clears it. Right-click the score for Loop selection, cut, copy, paste and delete.
* **Move notes** on the staff by dragging a notehead up or down, or with Up and Down. Each step is one line or
  space, spelled in the key. A chord moves together unless one of its noteheads was clicked; a selection moves
  together. Those notes are drawn in cyan (the noteheads and the tab numbers), so the group is visible before
  and while it moves. Clicking an empty staff position enters a note there. Dragging there, or dragging the tablature, still
  selects. Alt+Up and Alt+Down change string. One drag is one undo step.
* **Copy / cut / paste / delete** with Ctrl+C / Ctrl+X / Ctrl+V / Delete (also in the Edit menu), plus **Paste special…** (`Ctrl+Shift+V`). Each is one undo step.
  * Clips serialize to the system clipboard (`RUSTGUITAR-CLIP-1`), so you can copy and paste beats or measures across separate RustGuitar windows and songs.
  * **Paste special** lets you insert new measures before the caret across all tracks (instead of overwriting), copy shared measure headers (tempo, time signature, repeats, markers), and repeat the pasted content up to 64×.
  * Beats paste by *insertion* before the caret (or replace a selected beat range); later beats move on and measures are appended as needed.
  * Measures paste by *replacing* measures of the current track from the caret, in any track, appending measures past the end of the song.
    Content is fitted to the target: notes on strings the track lacks are dropped, and a longer measure is cut at the barline (a pasted
    3/4 bar appended at the end keeps its 3/4). Shared header data (tempo, repeats, markers) is never overwritten.
  * Deleting beats closes up each measure (the end fills with rests); deleting measures clears them to rests.
  * Pasted content never starts tied to the note before it.
* **Panels & focus mode:** the top-bar **Panels** button consolidates every docked panel (Edit, Instrument, **Tracks**), floating tool (Amp & tone, Tuner, Lyrics), and score toggle in one place, with one-tap **Focus score** (hides all panels for full-screen reading) and **Show default** presets.
* **Master volume & mute:** the top-bar speaker button gives quick access to the global volume slider and one-click app mute (right-click toggles mute directly), scaling and muting the synth, amp/reverb tails, metronome, preview notes, and imported audio tracks together.
* **Retuning a track:** in **Track properties**, a **Notes** choice next to the tuning decides what happens to the music already written: **Keep pitch, move frets** (the default: the song sounds the same and the tab moves, e.g. for Drop D) or **Keep fret numbers** (the tab stays and the pitch changes, e.g. to fix an import with the wrong tuning). The score previews the choice as you edit, and returning to the old tuning brings every note back.
* **Quick tempo & speed:** clicking the top-bar tempo readout (`♩ 120`) opens a popover with a BPM slider, `-10 / -5 / -1 / +1 / +5 / +10` nudge buttons, Tap Tempo, a "To end of song" option, and playback speed presets.
* **View → All tracks** stacks every track's staff in each system. Measures share their widths and beats at the same tick line up across
  tracks (each measure is spaced on the union of its tracks' beat starts). Clicking a staff makes that track current.
* **Hide a track from the all-tracks view:** right-click it in the track list and untick "Show in all-tracks view". It keeps
  playing and is marked "hidden" in the list.
* **View → Horizontal scrolling** puts the whole score on one line at natural spacing, like Guitar Pro's horizontal view. The
  wheel scrolls sideways (Shift+wheel too), playback either turns pages or keeps the cursor fixed in the centre or on the left while the score scrolls under it
  (View → While playing), track names stay pinned at
  the left edge, and only the measures in view are drawn, so a 2000-bar song scrolls as smoothly as a short one.
* **Measure preview:** rest the pointer on a cell of any track in the track list's measure grid, and that measure appears in a small
  card, drawn by the score renderer. It waits 350 ms, so sweeping across the grid draws nothing. It lays out only that one measure
  (`tg_layout::layout_measures`), once per track, measure and edit.
* **Fretboard:** shows every note of the current measure (the caret's, or the playing one) dimmed, with a count for repeated
  positions. The caret's beat is lit when stopped. While playing, the notes sounding right now are lit, taken from the player's note
  spans, so ties, let-ring and long notes stay lit for as long as they really sound. The measure's notes are collected once per edit
  (`fret_notes.rs`). On a drum track that panel is the kit instead: click a pad, click the drum staff, or use the kit keys
  (K kick, S snare, H closed hi-hat, O open, F pedal, C crash, R ride, B ride bell, T/Y/U toms, J/M floor toms, D side stick,
  E splash, Q china). A second click removes the piece. Shift+Y is still lyrics, digits still enter a GM number, and A, G and L
  stay accent, ghost and tie.
* **MIDI input:** Player → Input picks a keyboard or a kit. Mapping is As played (a key is its own pitch, a pad is its GM
  drum), or a Keyboard, Guitar or Drum kit layout. Choosing a layout shows it and highlights the next unmapped key, fret or
  pad: tap the controller to store it, or click any item to map that one instead. A key that is already mapped plays,
  including while the picture is still open. Clear forgets that layout. Note-on adds a note
  and does not toggle it off. The device and the layouts are remembered.

The range operations live in `tg-model` (`Song::copy_range`, `delete_range`, `paste_clip`) and the multi-staff layout in `tg-layout`
(`layout_tracks`); the app only maps keys and the selection onto them.

## Printing, PDF and MusicXML

* **File → Print** (Ctrl+P) shows the printed pages next to their options: which tracks (stacked in each system), notation, tab or
  both, lyrics, chord diagrams above the staff, a title block (title, artist, album, authors, tuning, tempo), the diagrams of every
  chord used on page 1, page numbers with a footer, A4 or Letter and the print size. The preview updates as you change them.
* **Print…** opens the Windows print dialog (printer, copies, page range) and prints in the background through GDI (on Linux it
  opens the pages in your PDF viewer, which prints them). Text goes out as
  real glyph runs, so printouts are sharp at any resolution. A page larger than the paper is scaled to fit.
* **Export PDF…** writes the same pages as a PDF with embedded font subsets: text can be selected and searched, and the footer credit
  is a link. A 2-page song takes about 20 ms.
* **File → Export → SVG (.svg)** renders the same pages through the shared `Canvas` painter into standalone vector SVG.
* **File → Export → ASCII tablature (.txt)** and **LilyPond (.ly)** export plain-text 80-column tabs and LilyPond 2.24 scores (paired `\Staff` + `\TabStaff` with custom tunings).
* **File → Save as / Export → Guitar Pro 7/8 (.gp)** writes modern `.gp` GPIF archives alongside `.tg` and `.gp5`.
* **Track → Amp & tone…** adds per-track guitar and bass amp modeling (`Clean`, `Crunch`, `HighGain`, `Lead`, `Acoustic`, `Bass`) with 2× oversampled tube saturation, 3-band EQ + presence, built-in speaker cabinet voicing or user `.wav` Cabinet IR loading, and stereo reverb — running lock-free in both real-time playback and offline stem/mix export.
* The screen, the PDF and the printer draw through one painter (`tg-render`), so all three show exactly the same notation.
* **File → Export → MusicXML** writes every track with a notation and a tab staff (string/fret, tuning, capo), drums as unpitched
  notes, chord symbols with frames, lyrics, repeats and endings, tuplets, two voices and the guitar techniques. Opening a
  `.musicxml` or `.mxl` file reads that back, and also notation-only parts (the fret is chosen from the pitch).

## Audio export: stems and mix

* **File → Export → Audio** renders the song with the built-in SoundFont synth: one file per track (stems), the full mix and
  an optional click track, as WAV (16-bit, 24-bit or 32-bit float) or FLAC (16/24-bit, lossless, about half the size), at
  44.1 or 48 kHz. Pick the tracks, the whole song or just the loop, and normal or the current practice speed.
* Every file starts at the same moment and has the same length, so the stems line up in any DAW, and they sum to the mix
  (the null test leaves only dither, below -120 dBFS). One gain for all files keeps the loudest below clipping, or brings it
  to -1 dBFS when normalising.
* The same engine as playback renders offline, one synth per stem in parallel: the 43-second demo exports 6 WAV files in
  1.3 s. The FLAC encoder is part of the app (`tg-audio`), so no codec is downloaded or installed.

## Audio tracks: play along with a recording

* **File → Import audio track** (or "+ Audio track" in the track list, or drop a file on the window) adds a backing track
  or your own recording that plays in sync with the tab. It gets a row in the track list with its waveform laid under the
  measure grid, volume, mute and solo.
* **Practise slower with the pitch kept:** at any playback speed the audio is time-stretched in real time (`tg-stretch`, a
  phase vocoder with phase locking and transient handling), so a backing track at 70% stays in tune with your guitar. It
  follows seeks, loops and the speed trainer.
* **Line it up:** double-click the row for the offset (with ±10 ms / ±100 ms nudges) and "Bar 1 is here", pressed while it
  plays on the first beat of bar 1.
* **Kept with the song:** a song's audio tracks come back when it is opened again; **File → Save project** writes a small
  `.rgproj` with the tab and its audio files (relative paths), to move everything to another computer.
* **No codecs in the app:** WAV opens directly. MP3, FLAC, AAC/M4A, OGG and Opus open through FFmpeg, which RustGuitar
  offers to download the first time it is needed (the LGPL build from FFmpeg-Builds on GitHub, about 80 MB, checked against
  its published SHA-256 and kept in `%LOCALAPPDATA%\RustGuitar\ffmpeg`). An `ffmpeg.exe` you already have works too.
  On Linux it uses the system's `ffmpeg` and shows the install command for your distribution when it's missing.
  The same FFmpeg adds MP3, AAC, OGG and Opus to File → Export → Audio.

## Chords, lyrics and the tuner

* **Chord editor** (C, or Beat → Chord…): click the large diagram to place fingers and the chord is named as you go (Am7, D/F#,
  C6/9…, spelled for the key), or choose root, type and bass and pick one of the playable shapes for the track's tuning. "From the
  beat" names what you played on the neck; "Also write the notes" puts the shape on the beat. View → Chord diagrams draws the
  diagrams above the staff.
* **Lyrics:** type or paste a track's lyrics in the Lyrics panel (Shift+Y), or type them straight under the notes (Y): Space or
  `-` moves to the next note (`-` keeps a word together), Tab / Shift+Tab move forward and back. A hyphen inside a word splits it
  (`gon-na`) and `_` skips a note. Notes widen to fit their syllables; View → Lyrics hides them.
* **Tuner** (Tools → Tuner, Ctrl+T): listens to a microphone or an audio interface, shows the note and how many cents sharp or flat
  it is against the current track's strings, and plays each string's reference pitch.

## Practice: loops and the speed trainer

* **Loop selection** (Ctrl+L, the loop button, or right-click) loops exactly what is selected: whole measures, or a beat range that may
  start and end mid-measure. With nothing selected it loops the caret's measure; asking again for the same region stops looping.
* **Speed trainer** (the button next to the loop): start the loop slow and speed it up as you practise. Set the start and target speed
  in % of the written tempo or in BPM, the step (+1 BPM, +5 %, …) and after how many loops to step. The transport shows the loop count
  and current tempo while it runs ("Loop 6 · 90 BPM"). Speed changes are instant (the engine scales time; nothing is rebuilt), and each
  run starts at the beginning of the loop so every pass is a whole one.
* The engine counts a pass each time the loop wraps; `tg_player::Trainer` turns that counter into the next speed and
  `tg_player::SpeedRamp` is the pure schedule (both unit-tested). The app only stores the settings and shows the progress.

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
| Parse GP5 | 8–10 ms |
| Parse `.tg` (8 MB XML) | 84–95 ms |
| Build full MIDI sequence (130k events) | 11 ms |
| Layout one track | 0.35 ms |
| Layout all 3 tracks (multi-track view) | 0.7 ms |
| Undo snapshot (one track) | 1.2 ms |
| UI frame (status bar readout) | 0.3–0.5 ms |

* **Allocator:** mimalloc replaces the Windows system allocator, giving 2–4× faster parsing, cloning and sequence builds.
* **Layout:** computed once per change and cached. Only visible systems and visible measure-grid cells are painted.
* **Startup:** the window shows first. The audio device opens and the 71 MB SoundFont parses on a background thread. Play pressed before then starts
  as soon as it is ready.
* **Download size:** the whole app is one exe of about 8 MB with printing, PDF, MusicXML, the chord engine and the tuner (it was 12.6 MB before the size pass). How:
  * fat LTO and `panic = "abort"` (nothing catches panics);
  * dependencies built for size (`opt-level = "s"`), except the hot ones (the synthesizer, zip/XML parsing, the allocator) and our own crates.
    `"z"` came out 2.5 MB *larger* after LTO;
  * no regex, colour or timestamps in logging; no zopfli in zip;
  * no `webbrowser`/url/ICU: hyperlinks go to the OS (`links.rs`);
  * on Windows, the system's Segoe UI and Consolas instead of embedded fonts.

  None of this slowed the benchmarks above. Debug symbols (PDB) are archived next to each build in `dist\symbols\`, never shipped.
  SoundFonts are downloaded on demand, never bundled. Check before adding a dependency: an HTTP/TLS stack alone would add 2–3 MB.
  The app already does HTTPS through the operating system: WinHTTP on Windows, `curl` on Linux (`rg-services`).

## Not ported yet

TuxGuitar has about 268k lines of Java. These parts are not in RustGuitar yet:

* Plugins and UI translations.

License: LGPL-2.1-or-later, same as TuxGuitar.
