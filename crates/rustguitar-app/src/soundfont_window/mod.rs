//! Player → Get SoundFonts…: the curated free SoundFonts (download, preview, use), the other
//! SoundFonts already on disk, and Musical Artifacts' community library.
//!
//! All network and disk work runs in `rg_services::soundfonts` on background threads; this
//! window only polls. Downloads keep going when the window is closed ([`SoundFontWindow::tick`]
//! runs every frame). Switching SoundFonts goes through the app's normal output reopen, which
//! loads the file on the player's own loader thread.

mod audition;

use crate::ui_kit::Tokens;
use audition::{Audition, State};
use egui::{Align, Color32, Id, Layout, ProgressBar, RichText, ScrollArea, Ui};
use rg_services::Waker;
use rg_services::soundfonts::artifacts::{self, Artifact};
use rg_services::soundfonts::{self, CATALOGUE, Entry, Failure, Job, Lookup, Phase, Resolved, SourceRecord, download, import};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tg_model::Song;

const WIDTH: f32 = 580.0;
/// How long a browser download may take to show up in Downloads.
const BROWSER_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// What the app should do.
pub enum Action {
    /// Switch the built-in synthesizer to this SoundFont.
    Use(PathBuf),
    /// Stop using SoundFonts: play through the system's own synthesizer.
    UseSystemSynth,
    /// A preview is starting: pause the song so the two don't play over each other.
    StopPlayback,
    Info(String),
    Error {
        title: String,
        detail: String,
    },
}

/// What the window needs from the app each frame.
pub struct Context<'a> {
    /// The SoundFont the synthesizer uses now (`None` when playing through a
    /// MIDI port, e.g. the system synthesizer).
    pub current: Option<&'a Path>,
    /// Playing through the system synthesizer (no SoundFont).
    pub system_synth: bool,
    pub song: &'a Song,
    /// Where a preview of the song starts.
    pub from_measure: usize,
    pub volume: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Recommended,
    Community,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Entry(&'static str),
    Artifact(u64),
}

struct Running {
    job: Job,
    target: Target,
    name: String,
    /// Switch to it when done (nothing usable was set up before, or it replaced the one in use).
    use_when_done: bool,
}

pub struct SoundFontWindow {
    open: bool,
    /// Where downloads go.
    dir: PathBuf,
    /// The other folders the app looks for SoundFonts in (next to the exe, the working dir).
    other_dirs: Vec<PathBuf>,
    downloads: Option<PathBuf>,
    user_agent: String,
    waker: Waker,
    tab: Tab,
    /// Newest versions found by the live check (else the pinned copies are offered).
    latest: HashMap<&'static str, Resolved>,
    check: Option<Lookup<Vec<(&'static str, Resolved)>>>,
    checked: bool,
    /// `.sf2` files in `dir` with their source records (rescanned on open and after installs).
    installed: Vec<(PathBuf, Option<SourceRecord>)>,
    /// Non-catalogue `.sf2` files in `dir` and `other_dirs`, without duplicates.
    others: Vec<PathBuf>,
    /// Canonical form of every scanned file, so "is this the one in use?" needs no disk access.
    keys: HashMap<PathBuf, PathBuf>,
    /// Canonical path of the SoundFont in use (resolved once per frame), `None` if it's missing.
    current_key: Option<PathBuf>,
    job: Option<Running>,
    audition: Option<Audition>,
    query: String,
    results: Vec<Artifact>,
    page: u32,
    search: Option<Lookup<Result<artifacts::Page, String>>>,
    search_error: Option<String>,
    searched: bool,
    more_available: bool,
}

impl SoundFontWindow {
    pub fn new(dir: PathBuf, other_dirs: Vec<PathBuf>, downloads: Option<PathBuf>, user_agent: String, ctx: &egui::Context) -> Self {
        let ctx = ctx.clone();
        SoundFontWindow {
            open: false,
            other_dirs: other_dirs.into_iter().filter(|d| !same_file(d, &dir)).collect(),
            dir,
            downloads,
            user_agent,
            waker: std::sync::Arc::new(move || ctx.request_repaint()),
            tab: Tab::Recommended,
            latest: HashMap::new(),
            check: None,
            checked: false,
            installed: Vec::new(),
            others: Vec::new(),
            keys: HashMap::new(),
            current_key: None,
            job: None,
            audition: None,
            // the site can't sort by popularity, so start where the useful full sets are
            query: "General MIDI".into(),
            results: Vec::new(),
            page: 0,
            search: None,
            search_error: None,
            searched: false,
            more_available: false,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Download GeneralUser GS, the small free General MIDI set, and switch to
    /// it when the file checks out. A download already running is left alone.
    pub fn download_general_user(&mut self) {
        if self.job.is_some() {
            return;
        }
        let Some(e) = CATALOGUE.iter().find(|e| e.id == "generaluser-gs") else { return };
        let resolved = self.latest.get(e.id).cloned().unwrap_or_else(|| e.pinned());
        self.start_download(e, resolved, true);
    }

    /// Progress of the download in flight, if there is one.
    pub fn download_progress(&self) -> Option<(String, soundfonts::Progress)> {
        self.job.as_ref().map(|r| (r.name.clone(), r.job.progress()))
    }

    pub fn cancel_download(&mut self) {
        if let Some(run) = &self.job {
            run.job.cancel();
        }
    }

    /// Shows the window at once with what's on disk; the version check runs behind it.
    pub fn open(&mut self) {
        self.open = true;
        self.rescan();
        if !self.checked && self.check.is_none() {
            self.check = Some(soundfonts::check_latest(self.user_agent.clone(), self.waker.clone()));
        }
    }

    fn close(&mut self) {
        self.open = false;
        self.audition = None;
    }

    fn rescan(&mut self) {
        self.installed = soundfonts::installed_files(&self.dir)
            .into_iter()
            .map(|p| {
                let rec = SourceRecord::read(&p);
                (p, rec)
            })
            .collect();
        let catalogue: Vec<PathBuf> = CATALOGUE.iter().map(|e| self.dir.join(e.file_name)).collect();
        let scanned: Vec<PathBuf> = self
            .installed
            .iter()
            .map(|(p, _)| p.clone())
            .chain(self.other_dirs.iter().flat_map(|d| soundfonts::installed_files(d)))
            .collect();
        self.keys = scanned.iter().map(|p| (p.clone(), p.canonicalize().unwrap_or_else(|_| p.clone()))).collect();
        self.others.clear();
        let mut seen: Vec<&PathBuf> = Vec::new();
        for p in &scanned {
            let key = &self.keys[p];
            if !catalogue.contains(p) && !seen.contains(&key) {
                seen.push(key);
                self.others.push(p.clone());
            }
        }
    }

    fn is_current(&self, path: &Path) -> bool {
        match (&self.current_key, self.keys.get(path)) {
            (Some(cur), Some(key)) => cur == key,
            (Some(cur), None) => cur == path,
            (None, _) => false,
        }
    }

    /// Background results; call every frame, open or not.
    pub fn tick(&mut self, ctx: &egui::Context) -> Vec<Action> {
        let mut out = Vec::new();
        if let Some(found) = self.check.as_ref().and_then(Lookup::poll) {
            self.latest = found.into_iter().collect();
            self.check = None;
            self.checked = true;
        }
        if let Some(r) = self.search.as_ref().and_then(Lookup::poll) {
            self.search = None;
            match r {
                Ok(mut page) => {
                    self.more_available = page.more;
                    self.results.append(&mut page.artifacts);
                    // most downloaded first (the API only lists newest first)
                    self.results.sort_by_key(|a| std::cmp::Reverse(a.downloads));
                    self.search_error = None;
                }
                Err(e) => self.search_error = Some(e),
            }
        }
        if let Some(result) = self.job.as_ref().and_then(|r| r.job.poll()) {
            let run = self.job.take().expect("polled above");
            match result {
                Ok(installed) => {
                    self.rescan();
                    out.push(Action::Info(format!("{} is installed and verified.", run.name)));
                    if run.use_when_done {
                        out.push(Action::Use(installed.path));
                    }
                    if matches!(run.target, Target::Artifact(_)) {
                        self.tab = Tab::Recommended; // where it now shows, with Preview and Use
                    }
                }
                Err(Failure::Cancelled) => out.push(Action::Info(format!("Stopped getting {}.", run.name))),
                Err(f) => out.push(Action::Error { title: format!("Couldn't get {}", run.name), detail: f.to_string() }),
            }
        }
        if let Some(a) = &mut self.audition {
            match a.poll() {
                State::Loading | State::Playing => ctx.request_repaint_after(Duration::from_millis(50)),
                State::Finished => self.audition = None,
                State::Failed(e) => {
                    self.audition = None;
                    out.push(Action::Error { title: "Couldn't preview the SoundFont".into(), detail: e });
                }
            }
        }
        out
    }

    pub fn show(&mut self, ctx: &egui::Context, c: &Context) -> Vec<Action> {
        let mut out = Vec::new();
        if !self.open {
            return out;
        }
        self.current_key = c.current.and_then(|p| p.canonicalize().ok());
        let t = Tokens::for_dark(ctx.theme() == egui::Theme::Dark);
        let frame = egui::Frame::window(&ctx.global_style()).inner_margin(18);
        let modal = egui::Modal::new(Id::unique("rg_soundfonts")).frame(frame).show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.label(RichText::new("Get SoundFonts").size(16.0).strong().color(t.text));
            ui.label(
                RichText::new("A SoundFont holds the instrument sounds the built-in synthesizer plays. These are free and checked against a published checksum before they're installed.")
                    .color(t.text_muted),
            );
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Recommended, "Recommended");
                if ui.selectable_value(&mut self.tab, Tab::Community, "Musical Artifacts").clicked() && !self.searched {
                    self.start_search(false);
                }
            });
            ui.separator();
            match self.tab {
                Tab::Recommended => self.recommended(ui, t, c, &mut out),
                Tab::Community => self.community(ui, t, &mut out),
            }
            ui.separator();
            self.footer(ui, t);
        });
        if modal.should_close() {
            self.close();
        }
        out
    }

    // ------------------------------------------------------------------ recommended

    fn recommended(&mut self, ui: &mut Ui, t: Tokens, c: &Context, out: &mut Vec<Action>) {
        ScrollArea::vertical().max_height(420.0).auto_shrink([false, true]).show(ui, |ui| {
            self.system_synth_card(ui, t, c, out);
            for entry in CATALOGUE {
                self.entry_card(ui, t, c, entry, out);
            }
            let others: Vec<PathBuf> = self.other_soundfonts(c.current);
            if !others.is_empty() {
                ui.add_space(4.0);
                ui.label(RichText::new("Your other SoundFonts").strong().color(t.text));
                for p in others {
                    card(ui, t, |ui| {
                        ui.horizontal(|ui| {
                            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                            ui.label(RichText::new(name).strong().color(t.text)).on_hover_text(p.display().to_string());
                            if let Some(rec) = self.installed.iter().find(|(q, _)| *q == p).and_then(|(_, r)| r.as_ref())
                                && rec.origin.starts_with(artifacts::SITE)
                            {
                                ui.label(RichText::new("from Musical Artifacts").small().color(t.text_muted));
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.use_buttons(ui, t, c, &p, out));
                        });
                    });
                }
            }
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Saved in").small().color(t.text_muted));
                ui.add(
                    egui::Label::new(RichText::new(self.dir.display().to_string()).small().monospace().color(t.text_muted))
                        .selectable(true),
                );
            });
        });
    }

    fn entry_card(&mut self, ui: &mut Ui, t: Tokens, c: &Context, e: &'static Entry, out: &mut Vec<Action>) {
        let path = self.dir.join(e.file_name);
        let record = self.installed.iter().find(|(p, _)| *p == path).map(|(_, r)| r.clone());
        let offered = self.latest.get(e.id).cloned().unwrap_or_else(|| e.pinned());
        let installed = record.is_some();
        // an installed copy with a record of a different checksum than what's on offer is outdated
        let update = matches!(&record, Some(Some(rec)) if rec.checksum != offered.checksum);
        let in_use = self.is_current(&path);
        card(ui, t, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(e.name).strong().size(14.0).color(t.text));
                ui.label(RichText::new(format!("{} · {}", offered.version, soundfonts::format_size(offered.size))).color(t.text_muted));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if in_use {
                        badge(ui, "IN USE", t.success);
                    } else if update {
                        badge(ui, "UPDATE", t.accent);
                    } else if installed {
                        badge(ui, "INSTALLED", t.text_muted);
                    }
                });
            });
            ui.label(RichText::new(e.description).color(t.text_muted));
            ui.horizontal(|ui| {
                ui.label(RichText::new("Licence:").small().color(t.text_muted));
                ui.hyperlink_to(RichText::new(e.licence.name).small(), e.licence.url);
                ui.label(RichText::new("·").small().color(t.text_muted));
                ui.hyperlink_to(RichText::new(format!("by {}", e.author)).small(), e.homepage);
            });
            let target = Target::Entry(e.id);
            if self.job.as_ref().is_some_and(|r| r.target == target) {
                self.progress_row(ui, t);
                return;
            }
            ui.horizontal(|ui| {
                let busy = self.job.is_some();
                if !installed || update {
                    let label = if update { "Update" } else { "Download" };
                    let tip = format!(
                        "Download {} ({}) and check its {} checksum",
                        e.name,
                        soundfonts::format_size(offered.size),
                        offered.checksum.kind()
                    );
                    if ui
                        .add_enabled(!busy, primary(t, label))
                        .on_hover_text(tip)
                        .on_disabled_hover_text("Another download is running")
                        .clicked()
                    {
                        let use_when_done = self.current_key.is_none() || in_use;
                        self.start_download(e, offered.clone(), use_when_done);
                    }
                }
                if installed {
                    self.use_buttons(ui, t, c, &path, out);
                }
            });
        });
    }

    /// The non-catalogue SoundFonts on disk, plus the one in use if it lives somewhere else.
    /// "No SoundFont": the way back to the system synthesizer.
    fn system_synth_card(&mut self, ui: &mut Ui, t: Tokens, c: &Context, out: &mut Vec<Action>) {
        if !cfg!(windows) {
            return;
        }
        card(ui, t, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("No SoundFont").strong().color(t.text));
                    ui.label(
                        RichText::new("Play through Windows' built-in synthesizer. Nothing to download, but it sounds plainer.")
                            .small()
                            .color(t.text_muted),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if c.system_synth {
                        ui.label(RichText::new("In use").color(t.success));
                    } else if ui.add(primary(t, "Use")).on_hover_text("Stop using a SoundFont").clicked() {
                        out.push(Action::UseSystemSynth);
                    }
                });
            });
        });
    }

    fn other_soundfonts(&self, current: Option<&Path>) -> Vec<PathBuf> {
        let mut v = self.others.clone();
        let known = |key: &PathBuf| self.keys.values().any(|k| k == key);
        if let (Some(cur), Some(key)) = (current, &self.current_key)
            && !known(key)
        {
            v.insert(0, cur.to_path_buf());
        }
        v
    }

    /// Preview / Stop and Use / In use, right-aligned or inline.
    fn use_buttons(&mut self, ui: &mut Ui, t: Tokens, c: &Context, path: &Path, out: &mut Vec<Action>) {
        if self.is_current(path) {
            ui.label(RichText::new("In use").color(t.success));
        } else if ui.add(primary(t, "Use")).on_hover_text("Play your songs with this SoundFont").clicked() {
            self.audition = None;
            out.push(Action::Use(path.to_path_buf()));
        }
        let previewing = self.audition.as_ref().is_some_and(|a| a.font() == path);
        if previewing {
            if ui.button("■ Stop").clicked() {
                self.audition = None;
            }
        } else if ui.button("▶ Preview").on_hover_text("Listen to a few bars of your song (or a demo) with this SoundFont").clicked() {
            out.push(Action::StopPlayback);
            self.audition = Some(Audition::start(path, c.song, c.from_measure, c.volume));
        }
    }

    fn start_download(&mut self, e: &'static Entry, resolved: Resolved, use_when_done: bool) {
        let req = download::DownloadRequest {
            resolved,
            dest_dir: self.dir.clone(),
            file_name: e.file_name.to_string(),
            user_agent: self.user_agent.clone(),
        };
        let job = download::start(req, self.waker.clone());
        self.job = Some(Running { job, target: Target::Entry(e.id), name: e.name.to_string(), use_when_done });
    }

    fn progress_row(&self, ui: &mut Ui, t: Tokens) {
        let Some(run) = &self.job else { return };
        let p = run.job.progress();
        ui.horizontal(|ui| {
            let text = match (p.phase, p.total) {
                (Phase::Downloading, total) if total > 0 => {
                    format!("{} of {}", soundfonts::format_size(p.done), soundfonts::format_size(total))
                }
                (Phase::Verifying, total) if total > 0 => format!("Checking… {}", soundfonts::format_size(p.done.min(total))),
                (phase, _) => phase.label().to_string(),
            };
            let text = RichText::new(text).color(t.text);
            let bar = match p.fraction() {
                Some(f) if p.phase != Phase::WaitingForBrowser => ProgressBar::new(f).text(text),
                _ => ProgressBar::new(0.0).animate(true).text(text),
            };
            ui.add(bar.fill(t.accent.gamma_multiply(0.55)).desired_width(WIDTH - 130.0).desired_height(20.0));
            if ui.button("Cancel").clicked() {
                run.job.cancel();
            }
        });
    }

    // ------------------------------------------------------------------ Musical Artifacts

    fn community(&mut self, ui: &mut Ui, t: Tokens, out: &mut Vec<Action>) {
        ui.label(
            RichText::new(
                "Musical Artifacts is a community library. It asks browsers to prove they're a person, so the download opens in your \
                 browser; RustGuitar then picks the file up from your Downloads folder and installs it only if it matches the site's \
                 SHA-256. Only SoundFonts free for any use are listed, as their uploaders state.",
            )
            .small()
            .color(t.text_muted),
        );
        ui.horizontal(|ui| {
            let edit =
                ui.add(egui::TextEdit::singleline(&mut self.query).hint_text("piano, strings, general midi…").desired_width(WIDTH - 170.0));
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.add_enabled(self.search.is_none(), egui::Button::new("Search")).clicked() || enter {
                self.start_search(false);
            }
            ui.hyperlink_to("Open site", artifacts::BROWSE_URL);
        });
        let artifact_job = self.job.as_ref().filter(|r| matches!(r.target, Target::Artifact(_))).map(|r| r.name.clone());
        if let Some(name) = artifact_job {
            card(ui, t, |ui| {
                ui.label(RichText::new(format!("Getting {name}")).strong().color(t.text));
                self.progress_row(ui, t);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Saved it somewhere else?").small().color(t.text_muted));
                    if ui.small_button("Choose the file…").clicked()
                        && let Some(file) = rfd::FileDialog::new().add_filter("SoundFont", &["sf2"]).pick_file()
                    {
                        self.import_from(file);
                    }
                });
            });
        }
        ScrollArea::vertical().max_height(330.0).auto_shrink([false, true]).show(ui, |ui| {
            if let Some(e) = &self.search_error {
                ui.colored_label(t.danger, format!("Couldn't reach Musical Artifacts: {e}"));
            }
            if self.results.is_empty() && self.search.is_none() && self.searched && self.search_error.is_none() {
                ui.label(RichText::new("Nothing free to list for this search. Try other words.").color(t.text_muted));
            }
            let mut get = None;
            for a in &self.results {
                card(ui, t, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&a.name).strong().color(t.text));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let busy = self.job.is_some();
                            if ui
                                .add_enabled(!busy, primary(t, "Get in browser"))
                                .on_hover_text(format!("Opens {} in your browser, then installs it from Downloads", a.file_name))
                                .on_disabled_hover_text("Another download is running")
                                .clicked()
                            {
                                get = Some(a.clone());
                            }
                            ui.hyperlink_to("Details", a.page_url());
                        });
                    });
                    let mut meta = vec![a.licence.to_string()];
                    if !a.author.is_empty() {
                        meta.insert(0, format!("by {}", a.author));
                    }
                    meta.push(format!("{} downloads", a.downloads));
                    ui.label(RichText::new(meta.join(" · ")).small().color(t.text_muted));
                });
            }
            if let Some(a) = get {
                self.get_in_browser(ui.ctx(), a, out);
            }
            if self.search.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Asking Musical Artifacts…").color(t.text_muted));
                });
            } else if self.more_available && self.searched && ui.button("More results").clicked() {
                self.start_search(true);
            }
        });
    }

    fn start_search(&mut self, more: bool) {
        if self.search.is_some() {
            return;
        }
        if !more {
            self.results.clear();
            self.page = 0;
        }
        self.page += 1;
        self.searched = true;
        let (query, page, ua) = (self.query.clone(), self.page, self.user_agent.clone());
        self.search = Some(Lookup::spawn("soundfont-search", self.waker.clone(), move || artifacts::search(&query, page, &ua)));
    }

    fn get_in_browser(&mut self, ctx: &egui::Context, a: Artifact, out: &mut Vec<Action>) {
        let Some(downloads) = self.downloads.clone() else {
            out.push(Action::Error {
                title: "Couldn't find your Downloads folder".into(),
                detail: "Download the file in your browser, then use “Choose the file…” to install it.".into(),
            });
            return;
        };
        ctx.open_url(egui::OpenUrl::new_tab(&a.file_url));
        let use_when_done = self.current_key.is_none();
        let req = import::ImportRequest {
            watch_dir: downloads,
            expected_name: a.file_name.clone(),
            expected: a.sha256,
            dest_dir: self.dir.clone(),
            version: String::new(),
            origin: a.page_url(),
            timeout: BROWSER_TIMEOUT,
        };
        let job = import::start(req, self.waker.clone());
        self.job = Some(Running { job, target: Target::Artifact(a.id), name: a.name, use_when_done });
    }

    /// The user saved the browser download somewhere else: watch that file instead.
    fn import_from(&mut self, file: PathBuf) {
        let Some(run) = self.job.take() else { return };
        let Target::Artifact(id) = run.target else {
            self.job = Some(run);
            return;
        };
        let Some(a) = self.results.iter().find(|a| a.id == id).cloned() else { return };
        let req = import::ImportRequest {
            watch_dir: file.parent().map(Path::to_path_buf).unwrap_or_default(),
            expected_name: file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(a.file_name.clone()),
            expected: a.sha256,
            dest_dir: self.dir.clone(),
            version: String::new(),
            origin: a.page_url(),
            timeout: BROWSER_TIMEOUT,
        };
        // dropping the old job cancels it
        self.job = Some(Running { job: import::start(req, self.waker.clone()), ..run });
    }

    // ------------------------------------------------------------------ footer

    fn footer(&mut self, ui: &mut Ui, t: Tokens) {
        ui.horizontal(|ui| {
            if let Some(a) = &self.audition {
                let name = a.font().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                ui.label(RichText::new(format!("▶ Previewing {name} with {}", a.label)).color(t.play));
                if ui.small_button("Stop").clicked() {
                    self.audition = None;
                }
            } else if self.check.is_some() {
                ui.spinner();
                ui.label(RichText::new("Checking for newer versions…").small().color(t.text_muted));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Close").clicked() {
                    self.close();
                }
            });
        });
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

fn card(ui: &mut Ui, t: Tokens, add: impl FnOnce(&mut Ui)) {
    egui::Frame::NONE.fill(t.control.gamma_multiply(0.6)).stroke(egui::Stroke::new(1.0, t.border)).corner_radius(8).inner_margin(10).show(
        ui,
        |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        },
    );
}

fn badge(ui: &mut Ui, label: &str, color: Color32) {
    egui::Frame::NONE
        .fill(color.gamma_multiply(0.14))
        .stroke(egui::Stroke::new(1.0, color.gamma_multiply(0.45)))
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(label).strong().size(10.5).color(color));
        });
}

fn primary(t: Tokens, text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).strong().color(Color32::WHITE)).fill(t.accent)
}
