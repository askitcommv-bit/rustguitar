//! File > Print: the preview window's actions. "Export PDF…" writes the
//! previewed pages to a file. "Print…" opens the system print dialog and
//! prints them in the background (the window stays usable) on Windows;
//! elsewhere it opens the pages as a PDF in the desktop's viewer, whose
//! print dialog (printer, copies, page range) does the printing.

use super::App;
#[cfg(windows)]
use std::sync::Arc;

impl App {
    pub(crate) fn open_print(&mut self) {
        self.print.open(&self.doc.song, self.editor.caret.track, self.score.multi_track, &self.score.hidden);
    }

    pub(super) fn doc_stem(&self) -> String {
        self.doc.path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| {
            if self.doc.song.info.name.trim().is_empty() { "song".into() } else { self.doc.song.info.name.trim().to_string() }
        })
    }

    /// The previewed pages as PDF bytes.
    fn print_pdf(&mut self) -> (usize, Result<Vec<u8>, String>) {
        let song = self.doc.song.clone();
        let pages = self.print.pages(&song, self.doc.revision, &self.settings.print).clone();
        let info = tg_render::pdf::PdfInfo {
            title: song.info.name.clone(),
            author: song.info.artist.clone(),
            creator: format!("{} {}", crate::build_info::NAME, env!("CARGO_PKG_VERSION")),
        };
        (pages.len(), tg_render::pdf::write_pdf(&pages, &song, self.score.music_font, &info))
    }

    pub(super) fn export_pdf(&mut self) {
        let dir = self.doc.path.as_ref().and_then(|p| p.parent()).map(std::path::Path::to_path_buf);
        self.files.save_file(
            crate::file_dialog::Purpose::ExportPdf,
            &format!("{}.pdf", self.doc_stem()),
            &[crate::file_dialog::Filter { name: "PDF", extensions: &["pdf"] }],
            dir.as_deref(),
        );
    }

    pub(super) fn finish_export_pdf(&mut self, path: std::path::PathBuf, target: crate::file_dialog::SaveTarget) {
        let (n, pdf) = self.print_pdf();
        let result = pdf.and_then(|bytes| std::fs::write(&path, bytes).map_err(|e| e.to_string()));
        match result {
            Ok(()) => {
                let msg = format!("Saved {n} page{} to {}", if n == 1 { "" } else { "s" }, path.display());
                if !self.files.commit_save(&path, target, msg.clone()) {
                    self.notify(msg, false);
                }
            }
            Err(e) => self.fail("Could not save the PDF", format!("{}\n\n{e}", path.display())),
        }
    }

    pub(super) fn export_svg(&mut self) {
        let dir = self.doc.path.as_ref().and_then(|p| p.parent()).map(std::path::Path::to_path_buf);
        self.files.save_file(
            crate::file_dialog::Purpose::ExportSvg,
            &format!("{}.svg", self.doc_stem()),
            &[crate::file_dialog::Filter { name: "SVG", extensions: &["svg"] }],
            dir.as_deref(),
        );
    }

    pub(super) fn finish_export_svg(&mut self, path: std::path::PathBuf, target: crate::file_dialog::SaveTarget) {
        let song = self.doc.song.clone();
        let tracks: Vec<usize> = (0..song.tracks.len())
            .filter(|t| (self.score.multi_track && !self.score.hidden.contains(t)) || *t == self.editor.caret.track)
            .collect();
        let options = self.settings.print.options(tracks);
        let pages = tg_render::page::Pages::new(&song, &options);
        let svg = tg_render::svg::write_svg(&pages, &song, self.score.music_font);
        match std::fs::write(&path, svg) {
            Ok(()) => {
                let n = pages.len();
                let msg = format!("Saved {n} page{} as SVG to {}", if n == 1 { "" } else { "s" }, path.display());
                if !self.files.commit_save(&path, target, msg.clone()) {
                    self.notify(msg, false);
                }
            }
            Err(e) => self.fail("Could not save the SVG", format!("{}\n\n{e}", path.display())),
        }
    }

    #[cfg(windows)]
    pub(super) fn print_pages(&mut self) {
        if self.printing.is_some() {
            self.notify("Still printing the last job", false);
            return;
        }
        let song: Arc<tg_model::Song> = self.doc.song.clone();
        let pages = self.print.pages(&song, self.doc.revision, &self.settings.print).clone();
        let job = match crate::printer::choose(pages.len() as u32) {
            Ok(Some(job)) => job,
            Ok(None) => return,
            Err(e) => {
                self.fail("Could not print", e);
                return;
            }
        };
        let title = if song.info.name.trim().is_empty() { self.doc_stem() } else { song.info.name.trim().to_string() };
        let music_font = self.score.music_font;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(crate::printer::print(job, &title, &pages, &song, music_font));
        });
        self.printing = Some(rx);
        self.notify("Printing…", false);
    }

    /// Writes the pages to a PDF (named after the song, so the viewer's title and print queue
    /// say what it is) and opens it in the desktop's PDF viewer. It goes in the user's own data
    /// folder, not a fixed path in the shared /tmp, and is overwritten by the next print.
    #[cfg(not(windows))]
    pub(super) fn print_pages(&mut self) {
        let dir = crate::product::data_dir().join("print");
        let name: String = self.doc_stem().chars().map(|c| if c == '/' || c == '\0' || c.is_control() { '_' } else { c }).collect();
        let path = dir.join(format!("{name}.pdf"));
        let (n, pdf) = self.print_pdf();
        let written =
            pdf.and_then(|bytes| std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, bytes)).map_err(|e| e.to_string()));
        let opened = written.and_then(|()| crate::links::open_file(&path));
        match opened {
            Ok(()) => self.notify(format!("Opened {n} page{} in your PDF viewer: print from there", if n == 1 { "" } else { "s" }), false),
            Err(e) => self.fail("Could not open the pages for printing", format!("{e}\n\nUse Export PDF… and print the file.")),
        }
    }

    /// Report a finished background print job.
    pub(super) fn poll_printing(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.printing else { return };
        match rx.try_recv() {
            Ok(Ok(n)) => {
                self.printing = None;
                self.notify(format!("Sent {n} page{} to the printer", if n == 1 { "" } else { "s" }), false);
            }
            Ok(Err(e)) => {
                self.printing = None;
                self.fail("Printing failed", e);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(200)),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.printing = None,
        }
    }
}
