//! Cross-platform file dialogs: synchronous `rfd` on desktop, asynchronous
//! Storage Access Framework (SAF) via `RustGuitarActivity` on Android.
//!
//! Callers request a dialog with a typed [`Purpose`]; answers arrive through
//! [`FileDialogs::poll`], so desktop and Android share one completion path.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// Where a saved file should be committed after Rust writes its local staging path.
/// On desktop this is a no-op; on Android it holds the SAF `content://` URI so
/// the staged bytes are streamed into the document the user picked.
#[derive(Clone, Debug, Default)]
pub struct SaveTarget {
    #[cfg(target_os = "android")]
    pub uri: Option<String>,
}

/// What the app asked the user to pick or save.
#[derive(Clone, Debug)]
pub enum Purpose {
    OpenSong,
    SaveSong {
        /// Whether to trigger an action once saved (used by the unsaved-changes modal).
        after_discard: Option<AfterSaveAction>,
    },
    ExportSong,
    ExportPdf,
    ExportSvg,
    LoadSoundFont,
    ImportSoundFont,
    LoadCabIr {
        track: usize,
    },
    ImportAudio,
    SaveProject {
        song_path: PathBuf,
    },
    PickFfmpeg,
    PickExportFolder,
}

/// Mirror of `App`'s `AfterDiscard` so `file_dialog` stays decoupled from `app`.
#[derive(Clone, Debug)]
pub enum AfterSaveAction {
    New,
    Open(Option<PathBuf>),
    Quit,
}

/// Completed dialog result delivered to [`crate::app::App`].
#[derive(Debug)]
pub struct Answer {
    pub purpose: Purpose,
    pub outcome: Outcome,
}

#[derive(Debug)]
pub enum Outcome {
    Picked(Vec<PathBuf>),
    SaveTo {
        path: PathBuf,
        target: SaveTarget,
    },
    Folder(PathBuf),
    Cancelled,
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    Failed(String),
}

/// Filter specification for an open/save dialog.
#[derive(Clone, Debug)]
#[cfg_attr(target_os = "android", allow(dead_code))]
pub struct Filter<'a> {
    pub name: &'a str,
    pub extensions: &'a [&'a str],
}

/// Owns pending dialog requests and background Android SAF save-commit completions.
#[derive(Default)]
pub struct FileDialogs {
    ready: VecDeque<Answer>,
    save_commits: Vec<mpsc::Receiver<Result<String, String>>>,
    #[cfg(target_os = "android")]
    pending_android: Option<(u64, Purpose)>,
    #[cfg(target_os = "android")]
    next_id: u64,
}

impl FileDialogs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Pick a single existing file.
    pub fn pick_file(&mut self, purpose: Purpose, title: Option<&str>, filters: &[Filter<'_>], dir: Option<&Path>) {
        #[cfg(not(target_os = "android"))]
        {
            let mut d = rfd::FileDialog::new();
            if let Some(t) = title {
                d = d.set_title(t);
            }
            for f in filters {
                d = d.add_filter(f.name, f.extensions);
            }
            if let Some(dir) = dir {
                d = d.set_directory(dir);
            }
            let outcome = match d.pick_file() {
                Some(p) => Outcome::Picked(vec![p]),
                None => Outcome::Cancelled,
            };
            self.ready.push_back(Answer { purpose, outcome });
        }
        #[cfg(target_os = "android")]
        {
            let _ = (title, dir);
            self.launch_android_open(purpose, false, filters);
        }
    }

    /// Pick one or more existing files.
    pub fn pick_files(&mut self, purpose: Purpose, title: Option<&str>, filters: &[Filter<'_>], dir: Option<&Path>) {
        #[cfg(not(target_os = "android"))]
        {
            let mut d = rfd::FileDialog::new();
            if let Some(t) = title {
                d = d.set_title(t);
            }
            for f in filters {
                d = d.add_filter(f.name, f.extensions);
            }
            if let Some(dir) = dir {
                d = d.set_directory(dir);
            }
            let outcome = match d.pick_files() {
                Some(ps) if !ps.is_empty() => Outcome::Picked(ps),
                _ => Outcome::Cancelled,
            };
            self.ready.push_back(Answer { purpose, outcome });
        }
        #[cfg(target_os = "android")]
        {
            let _ = (title, dir);
            self.launch_android_open(purpose, true, filters);
        }
    }

    /// Choose a destination file to write to.
    pub fn save_file(&mut self, purpose: Purpose, default_name: &str, filters: &[Filter<'_>], dir: Option<&Path>) {
        #[cfg(not(target_os = "android"))]
        {
            let mut d = rfd::FileDialog::new().set_file_name(default_name);
            for f in filters {
                d = d.add_filter(f.name, f.extensions);
            }
            if let Some(dir) = dir {
                d = d.set_directory(dir);
            }
            let outcome = match d.save_file() {
                Some(path) => Outcome::SaveTo { path, target: SaveTarget::default() },
                None => Outcome::Cancelled,
            };
            self.ready.push_back(Answer { purpose, outcome });
        }
        #[cfg(target_os = "android")]
        {
            let _ = (filters, dir);
            self.launch_android_save(purpose, default_name);
        }
    }

    /// Choose a destination folder (used for multi-stem audio export).
    pub fn pick_folder(&mut self, purpose: Purpose, title: &str) {
        #[cfg(not(target_os = "android"))]
        {
            let outcome = match rfd::FileDialog::new().set_title(title).pick_folder() {
                Some(p) => Outcome::Folder(p),
                None => Outcome::Cancelled,
            };
            self.ready.push_back(Answer { purpose, outcome });
        }
        #[cfg(target_os = "android")]
        {
            let _ = title;
            let dir = crate::product::data_dir().join("Exports");
            let _ = std::fs::create_dir_all(&dir);
            self.ready.push_back(Answer { purpose, outcome: Outcome::Folder(dir) });
        }
    }

    /// On Android, copies the freshly written local staging file into its SAF `content://` URI
    /// on a background thread and reports success/failure through [`Self::poll_save_commits`].
    /// On desktop, this is a no-op and returns `false` (the caller already notified success).
    pub fn commit_save(&mut self, path: &Path, target: SaveTarget, success_message: String) -> bool {
        #[cfg(not(target_os = "android"))]
        {
            let _ = (path, target, success_message);
            false
        }
        #[cfg(target_os = "android")]
        {
            let Some(uri) = target.uri else { return false };
            let path = path.to_path_buf();
            let (tx, rx) = mpsc::channel();
            std::thread::Builder::new()
                .name("rg-saf-commit".into())
                .spawn(move || {
                    let res = crate::android::files::copy_to_uri(&path, &uri).map(|()| success_message);
                    let _ = tx.send(res);
                })
                .ok();
            self.save_commits.push(rx);
            true
        }
    }

    /// Drain completed file dialog answers.
    pub fn poll(&mut self) -> Vec<Answer> {
        #[cfg(target_os = "android")]
        self.drain_android();
        self.ready.drain(..).collect()
    }

    /// Drain completed background SAF save commits (`Ok(notice)` or `Err(error)`).
    pub fn poll_save_commits(&mut self) -> Vec<Result<String, String>> {
        let mut out = Vec::new();
        self.save_commits.retain(|rx| match rx.try_recv() {
            Ok(r) => {
                out.push(r);
                false
            }
            Err(mpsc::TryRecvError::Empty) => true,
            Err(mpsc::TryRecvError::Disconnected) => false,
        });
        out
    }

    /// Whether a file path lives inside Android's temporary SAF open-cache and should
    /// trigger Save As instead of silently overwriting a cached copy.
    pub fn is_ephemeral_cache_path(path: &Path) -> bool {
        #[cfg(target_os = "android")]
        {
            crate::android::files::is_cache_path(path)
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = path;
            false
        }
    }

    #[cfg(target_os = "android")]
    fn launch_android_open(&mut self, purpose: Purpose, multiple: bool, _filters: &[Filter<'_>]) {
        self.next_id += 1;
        let id = self.next_id;
        // Android's SAF does not know custom tab MIME types (.gp/.gp5/.gpx/.tg/.tef/.ptb/.sf2),
        // so "*/*" ensures every file the user downloaded or stored is selectable.
        match crate::android::files::open(id, multiple, &["*/*"]) {
            Ok(()) => self.pending_android = Some((id, purpose)),
            Err(e) => self.ready.push_back(Answer { purpose, outcome: Outcome::Failed(e) }),
        }
    }

    #[cfg(target_os = "android")]
    fn launch_android_save(&mut self, purpose: Purpose, default_name: &str) {
        self.next_id += 1;
        let id = self.next_id;
        let mime = mime_for_name(default_name);
        match crate::android::files::save(id, default_name, mime) {
            Ok(()) => self.pending_android = Some((id, purpose)),
            Err(e) => self.ready.push_back(Answer { purpose, outcome: Outcome::Failed(e) }),
        }
    }

    #[cfg(target_os = "android")]
    fn drain_android(&mut self) {
        for res in crate::android::files::poll_results() {
            if let Some((expected_id, _)) = &self.pending_android
                && *expected_id == res.id
            {
                let (_, purpose) = self.pending_android.take().expect("checked");
                let outcome = match res.kind {
                    crate::android::files::ResultKind::Picked(paths) => Outcome::Picked(paths),
                    crate::android::files::ResultKind::SaveTo { path, uri } => {
                        Outcome::SaveTo { path, target: SaveTarget { uri: Some(uri) } }
                    }
                    crate::android::files::ResultKind::Cancelled => Outcome::Cancelled,
                    crate::android::files::ResultKind::Failed(e) => Outcome::Failed(e),
                };
                self.ready.push_back(Answer { purpose, outcome });
            }
        }
    }
}

#[cfg(target_os = "android")]
fn mime_for_name(name: &str) -> &'static str {
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => "application/pdf",
        "svg" => "image/svg+xml",
        "txt" => "text/plain",
        "mid" | "midi" => "audio/midi",
        "xml" | "musicxml" => "application/xml",
        "json" | "rgproj" => "application/json",
        _ => "application/octet-stream",
    }
}
