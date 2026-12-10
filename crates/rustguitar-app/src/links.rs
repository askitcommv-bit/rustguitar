//! Opening web links in the system browser, and files the app wrote in their default app.
//!
//! egui widgets (hyperlinks, `ctx.open_url`) only *request* a URL. eframe's
//! `links` feature would open it through the `webbrowser` crate, which pulls
//! in `url`, `idna` and ICU's Unicode tables (about half a megabyte of the
//! download). Instead the app takes the requests at the end of each frame and
//! hands them to the operating system.

#[cfg(not(target_os = "android"))]
use std::process::Command;

/// Open (and remove) every URL requested this frame. Call once per frame,
/// after all UI has run.
pub fn open_requested(ctx: &egui::Context) {
    let urls: Vec<String> = ctx.output_mut(|o| {
        let mut urls = Vec::new();
        o.commands.retain(|c| match c {
            egui::OutputCommand::OpenUrl(open) => {
                urls.push(open.url.clone());
                false
            }
            _ => true,
        });
        urls
    });
    for url in urls {
        open(&url);
    }
}

/// Web links, plus the two Windows settings pages the tuner points to
/// (microphone privacy, sound input). Never a file path or another scheme.
fn is_web(url: &str) -> bool {
    url.starts_with("https://")
        || url.starts_with("http://")
        || url == tg_tuner::MIC_PRIVACY_SETTINGS_URI
        || url == tg_tuner::SOUND_INPUT_SETTINGS_URI
}

fn open(url: &str) {
    if !is_web(url) {
        log::warn!("not opening non-web link {url}");
        return;
    }
    #[cfg(target_os = "android")]
    {
        if let Err(e) = crate::android::platform::open_url(url) {
            log::warn!("could not open {url}: {e}");
        }
    }
    #[cfg(not(target_os = "android"))]
    if let Err(e) = launch(url.as_ref()) {
        log::warn!("could not open {url}: {e}");
    }
}

/// Open a file the app itself wrote (the PDF to print) in the desktop's default app for it.
#[cfg_attr(windows, allow(dead_code))]
pub fn open_file(path: &std::path::Path) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        let _ = path;
        Err("Use Export PDF… to save the PDF to your device and print it.".into())
    }
    #[cfg(not(target_os = "android"))]
    launch(path.as_os_str()).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound if cfg!(all(unix, not(target_os = "macos"))) => {
            "xdg-open isn't installed (it comes with the xdg-utils package)".to_string()
        }
        _ => format!("couldn't open {}: {e}", path.display()),
    })
}

/// Hand `target` (a URL or a file) to the operating system's opener.
#[cfg(not(target_os = "android"))]
fn launch(target: &std::ffi::OsStr) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        Command::new("rundll32").arg("url.dll,FileProtocolHandler").arg(target).creation_flags(CREATE_NO_WINDOW).spawn().map(drop)
    }
    #[cfg(not(windows))]
    {
        let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        let mut child = Command::new(opener).arg(target).stdin(std::process::Stdio::null()).spawn()?;
        // reap it when it exits (xdg-open returns quickly), so no zombie process is left behind
        std::thread::Builder::new().name("opener".into()).spawn(move || child.wait()).map(drop)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_web_links_are_opened() {
        assert!(super::is_web("https://github.com/helge17/tuxguitar"));
        assert!(super::is_web("http://example.com"));
        assert!(!super::is_web("file:///C:/Windows/System32/calc.exe"));
        assert!(!super::is_web("C:\\Windows\\notepad.exe"));
        assert!(!super::is_web("javascript:alert(1)"));
    }
}
