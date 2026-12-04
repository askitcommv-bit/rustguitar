//! Opening web links in the system browser.
//!
//! egui widgets (hyperlinks, `ctx.open_url`) only *request* a URL. eframe's
//! `links` feature would open it through the `webbrowser` crate, which pulls
//! in `url`, `idna` and ICU's Unicode tables (about half a megabyte of the
//! download). Instead the app takes the requests at the end of each frame and
//! hands them to the operating system.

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
    let result = {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).creation_flags(CREATE_NO_WINDOW).spawn()
        }
        #[cfg(target_os = "macos")]
        {
            Command::new("open").arg(url).spawn()
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            Command::new("xdg-open").arg(url).spawn()
        }
    };
    if let Err(e) = result {
        log::warn!("could not open {url}: {e}");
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
