//! The askit.fun support wall: RustGuitar is free, with no ads and no tracking.
//!
//! - The one-time welcome card: shown until it is closed once in any way (`support_state.json`).
//! - The supporters' shout-outs, read from askit.fun's public JSON API.
//!
//! Rules (from the askit.fun support design):
//! - The only request is the shout-outs fetch, and only when the support window opens; never at
//!   startup. It runs on a background thread (8 s timeout, 2 MB cap).
//! - The last good answer is cached atomically (`supporters.json`, with `fetchedAt`) and shown at
//!   once the next time (stale-while-revalidate). Any failure (offline, 404 before the page is
//!   live, 5xx, bad JSON) leaves the cache untouched and shows no error.
//! - The app never takes payment; it only opens the support page in the browser.

use crate::{Waker, http, store};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const TIMEOUT_MS: u32 = 8_000;
const MAX_BYTES: usize = 2 * 1024 * 1024;

/// Where the support wall lives and is cached.
#[derive(Clone, Debug)]
pub struct SupportConfig {
    /// The support page, opened in the browser.
    pub page_url: String,
    /// The shout-outs API (GET, JSON).
    pub api_url: String,
    /// Sent as `X-API-Key` when set (normally `None`: the API is public).
    pub api_key: Option<String>,
    pub user_agent: String,
    /// `support_state.json`: whether the welcome card was closed.
    pub state_path: PathBuf,
    /// `supporters.json`: the last good shout-outs answer.
    pub cache_path: PathBuf,
}

impl SupportConfig {
    /// The page address without the scheme, for the link next to the button.
    pub fn page_host(&self) -> &str {
        let s = self.page_url.trim_start_matches("https://").trim_start_matches("http://");
        s.trim_end_matches('/')
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct StateFile {
    prompt_seen: bool,
}

/// The supporters' wall as last fetched.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Wall {
    pub total: u32,
    pub shoutouts: Vec<Shoutout>,
    /// When this list came from askit.fun (ms since the epoch).
    pub fetched_at: u64,
}

impl Wall {
    /// The count shown next to the heading.
    pub fn count(&self) -> usize {
        if self.total > 0 { self.total as usize } else { self.shoutouts.len() }
    }
}

/// One supporter's shout-out. Reads the API's snake_case and the cache's camelCase.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Shoutout {
    pub name: String,
    pub message: String,
    /// `"single"` or `"recurring"`.
    pub frequency: String,
    #[serde(alias = "frequency_label")]
    pub frequency_label: String,
    pub amount: Option<f64>,
    pub currency: String,
    pub date: String,
}

impl Shoutout {
    pub fn is_recurring(&self) -> bool {
        self.frequency.trim().eq_ignore_ascii_case("recurring")
    }

    /// The badge: the API's label, else "Monthly Backer" / "Supporter".
    pub fn badge(&self) -> &str {
        match self.frequency_label.trim() {
            "" if self.is_recurring() => "Monthly Backer",
            "" => "Supporter",
            label => label,
        }
    }

    /// "€25 · 2026-09-08", either part alone, or "".
    pub fn meta(&self) -> String {
        let paid = format_money(self.amount, &self.currency);
        let date = self.date.trim();
        match (paid.is_empty(), date.is_empty()) {
            (true, true) => String::new(),
            (false, true) => paid,
            (true, false) => date.to_string(),
            (false, false) => format!("{paid} · {date}"),
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ApiResponse {
    success: bool,
    total: Option<u32>,
    shoutouts: Vec<Shoutout>,
}

/// What the support window shows this frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WallSnapshot {
    pub wall: Option<Wall>,
    /// A refresh is running.
    pub loading: bool,
    /// The wall came from askit.fun in this session (not only from the cache).
    pub live: bool,
}

pub struct Support {
    config: SupportConfig,
    prompt_seen: bool,
    cache_loaded: bool,
    shared: Arc<Mutex<WallSnapshot>>,
    busy: Arc<AtomicBool>,
    waker: Waker,
}

impl Support {
    /// Reads only the tiny state file; the cached wall is read when the window first opens.
    pub fn new(config: SupportConfig, waker: Waker) -> Self {
        let prompt_seen = store::read_json::<StateFile>(&config.state_path).is_some_and(|s| s.prompt_seen);
        Support {
            config,
            prompt_seen,
            cache_loaded: false,
            shared: Arc::new(Mutex::new(WallSnapshot::default())),
            busy: Arc::new(AtomicBool::new(false)),
            waker,
        }
    }

    pub fn config(&self) -> &SupportConfig {
        &self.config
    }

    /// Whether the one-time welcome card was already closed.
    pub fn prompt_seen(&self) -> bool {
        self.prompt_seen
    }

    /// Closes the welcome card for good.
    pub fn dismiss_prompt(&mut self) {
        if self.prompt_seen {
            return;
        }
        self.prompt_seen = true;
        if let Err(e) = store::write_json_atomic(&self.config.state_path, &StateFile { prompt_seen: true }) {
            log::warn!("saving the support state: {e}");
        }
    }

    pub fn snapshot(&self) -> WallSnapshot {
        self.shared.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Shows the cached wall at once and refreshes it from askit.fun in the background.
    pub fn refresh(&mut self) {
        if !self.cache_loaded {
            self.cache_loaded = true;
            let cached = store::read_json::<Wall>(&self.config.cache_path);
            if let Ok(mut s) = self.shared.lock()
                && s.wall.is_none()
            {
                s.wall = cached;
            }
        }
        if self.busy.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Ok(mut s) = self.shared.lock() {
            s.loading = true;
        }
        let config = self.config.clone();
        let shared = Arc::clone(&self.shared);
        let busy = Arc::clone(&self.busy);
        let waker = Arc::clone(&self.waker);
        let spawned = std::thread::Builder::new().name("shoutouts".into()).spawn(move || {
            let fetched = fetch_wall(&config);
            if let Ok(wall) = &fetched
                && let Err(e) = store::write_json_atomic(&config.cache_path, wall)
            {
                log::warn!("saving the shout-outs: {e}");
            }
            if let Ok(mut s) = shared.lock() {
                s.loading = false;
                match fetched {
                    Ok(wall) => {
                        s.wall = Some(wall);
                        s.live = true;
                    }
                    Err(e) => {
                        log::info!("shout-outs: {e}");
                        s.live = false;
                    }
                }
            }
            busy.store(false, Ordering::SeqCst);
            waker();
        });
        if let Err(e) = spawned {
            log::warn!("shout-outs thread: {e}");
            self.busy.store(false, Ordering::SeqCst);
            if let Ok(mut s) = self.shared.lock() {
                s.loading = false;
            }
        }
    }
}

fn fetch_wall(config: &SupportConfig) -> Result<Wall, String> {
    let mut headers = vec![("Accept", "application/json")];
    if let Some(key) = config.api_key.as_deref().filter(|k| !k.is_empty()) {
        headers.push(("X-API-Key", key));
    }
    let req = http::Request { url: &config.api_url, user_agent: &config.user_agent, headers: &headers, timeout_ms: TIMEOUT_MS };
    let resp = http::get(&req, MAX_BYTES)?;
    if resp.status != 200 {
        return Err(format!("HTTP {}", resp.status));
    }
    parse_shoutouts(&resp.body, store::now_ms())
}

/// Parses the API answer; entries without a name are skipped.
pub fn parse_shoutouts(body: &[u8], now_ms: u64) -> Result<Wall, String> {
    let r: ApiResponse = serde_json::from_slice(body).map_err(|e| format!("unexpected answer: {e}"))?;
    if !r.success {
        return Err("the shout-outs API reported an error".into());
    }
    let shoutouts: Vec<Shoutout> = r.shoutouts.into_iter().filter(|s| !s.name.trim().is_empty()).collect();
    let total = r.total.unwrap_or(shoutouts.len() as u32);
    Ok(Wall { total, shoutouts, fetched_at: now_ms })
}

/// "€25", "$10", "€12.50", "CHF 20"; "" without an amount or currency.
pub fn format_money(amount: Option<f64>, currency: &str) -> String {
    let Some(a) = amount.filter(|a| a.is_finite() && *a >= 0.0) else { return String::new() };
    let code = currency.trim().to_ascii_uppercase();
    if code.is_empty() {
        return String::new();
    }
    let num = if (a - a.round()).abs() < 1e-6 { format!("{}", a.round() as u64) } else { format!("{a:.2}") };
    match code.as_str() {
        "EUR" => format!("€{num}"),
        "USD" => format!("${num}"),
        "GBP" => format!("£{num}"),
        "JPY" => format!("¥{num}"),
        "CAD" => format!("CA${num}"),
        "AUD" => format!("A${num}"),
        other => format!("{other} {num}"),
    }
}

/// The grey line under a cached wall when askit.fun can't be reached.
pub fn stale_notice(fetched_at_ms: u64, now_ms: u64) -> String {
    format!("Saved {}; askit.fun can't be reached right now.", store::format_age(fetched_at_ms, now_ms))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "success": true, "total": 124, "count": 2, "page": 1, "limit": 50,
      "shoutouts": [
        { "id": 42, "name": "CinemaLover", "message": "Loving it!", "frequency": "recurring",
          "frequency_label": "Monthly Backer", "currency": "EUR", "amount": 25.0,
          "date": "2026-09-08", "created_at": "2026-09-08T12:30:00+02:00" },
        { "id": 41, "name": "HomeTheaterFan", "message": "", "frequency": "single",
          "frequency_label": "Supporter", "currency": "USD", "amount": 50.0,
          "date": "2026-09-07", "created_at": "2026-09-07T19:40:00+02:00" }
      ]
    }"#;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rg-services-support-{tag}-{}-{}", std::process::id(), store::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn config(dir: &std::path::Path) -> SupportConfig {
        SupportConfig {
            page_url: "https://askit.fun/rustguitar/support/".into(),
            // never reached in tests: refresh() isn't called
            api_url: "https://invalid.invalid/".into(),
            api_key: None,
            user_agent: "RustGuitar/test".into(),
            state_path: dir.join("support_state.json"),
            cache_path: dir.join("supporters.json"),
        }
    }

    #[test]
    fn reads_the_shoutouts_api() {
        let w = parse_shoutouts(SAMPLE.as_bytes(), 7).unwrap();
        assert_eq!((w.total, w.fetched_at, w.shoutouts.len(), w.count()), (124, 7, 2, 124));
        assert_eq!(w.shoutouts[0].badge(), "Monthly Backer");
        assert_eq!(w.shoutouts[1].amount, Some(50.0));
        let again: Wall = serde_json::from_str(&serde_json::to_string(&w).unwrap()).unwrap();
        assert_eq!(again, w, "the cache round-trips");
        assert!(parse_shoutouts(br#"{"success": false, "error": "Unauthorized"}"#, 0).is_err());
        assert!(parse_shoutouts(b"<html>404</html>", 0).is_err());
    }

    #[test]
    fn skips_blank_names_and_handles_missing_total() {
        let raw = br#"{"success": true, "shoutouts": [
            { "name": "   ", "message": "ignored", "frequency": "single" },
            { "name": "", "message": "also ignored", "frequency": "recurring" },
            { "name": "Picker42", "message": "Great tabs!", "frequency": "recurring" }
        ]}"#;
        let w = parse_shoutouts(raw, 100).unwrap();
        assert_eq!((w.shoutouts.len(), w.total), (1, 1));
        assert_eq!(w.shoutouts[0].badge(), "Monthly Backer");
        assert!(w.shoutouts[0].is_recurring());
    }

    #[test]
    fn badge_fallbacks() {
        let s =
            |frequency: &str, label: &str| Shoutout { frequency: frequency.into(), frequency_label: label.into(), ..Default::default() };
        assert_eq!(s("recurring", "Studio Patron").badge(), "Studio Patron");
        assert_eq!(s("recurring", "").badge(), "Monthly Backer");
        assert_eq!(s("single", "   ").badge(), "Supporter");
    }

    #[test]
    fn money_and_meta() {
        assert_eq!(format_money(Some(25.0), "EUR"), "€25");
        assert_eq!(format_money(Some(10.0), "usd"), "$10");
        assert_eq!(format_money(Some(12.5), "EUR"), "€12.50");
        assert_eq!(format_money(Some(9.99), "GBP"), "£9.99");
        assert_eq!(format_money(Some(20.0), "CHF"), "CHF 20");
        assert_eq!(format_money(None, "EUR"), "");
        assert_eq!(format_money(Some(15.0), ""), "");
        assert_eq!(format_money(Some(f64::NAN), "EUR"), "");
        let s = Shoutout { amount: Some(25.0), currency: "EUR".into(), date: "2026-09-08".into(), ..Default::default() };
        assert_eq!(s.meta(), "€25 · 2026-09-08");
        assert_eq!(Shoutout { date: "2026-09-08".into(), ..Default::default() }.meta(), "2026-09-08");
        assert_eq!(Shoutout::default().meta(), "");
    }

    #[test]
    fn stale_notice_wording() {
        let now = 1_800_000_000_000u64;
        assert_eq!(stale_notice(now - 3 * 86_400_000, now), "Saved 3 days ago; askit.fun can't be reached right now.");
    }

    #[test]
    fn page_host_for_the_link() {
        let dir = temp_dir("host");
        assert_eq!(config(&dir).page_host(), "askit.fun/rustguitar/support");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn welcome_card_is_shown_until_dismissed_once() {
        let dir = temp_dir("state");
        let mut s = Support::new(config(&dir), Arc::new(|| {}));
        assert!(!s.prompt_seen());
        assert!(s.snapshot().wall.is_none());
        s.dismiss_prompt();
        assert!(s.prompt_seen());
        assert!(Support::new(config(&dir), Arc::new(|| {})).prompt_seen());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cached_wall_is_not_read_until_asked_for() {
        let dir = temp_dir("cache");
        let wall = parse_shoutouts(SAMPLE.as_bytes(), 1_700_000_000_000).unwrap();
        store::write_json_atomic(&config(&dir).cache_path, &wall).unwrap();
        let mut s = Support::new(config(&dir), Arc::new(|| {}));
        assert_eq!(s.snapshot(), WallSnapshot::default(), "startup reads only the state file");
        // opening shows the cache in the same frame; the (failing) refresh never clears it
        s.refresh();
        assert_eq!(s.snapshot().wall, Some(wall));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
