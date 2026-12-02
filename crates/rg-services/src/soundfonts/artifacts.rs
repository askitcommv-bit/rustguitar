//! Browsing Musical Artifacts (musical-artifacts.com), a community library of free music files.
//!
//! Its JSON API lists SoundFonts with a licence and the file's SHA-256, but the files themselves
//! sit behind a Cloudflare browser check that a program can't (and shouldn't) pass. So the app
//! lists entries here, the user downloads in their own browser, and [`super::import`] picks the
//! file up from the Downloads folder and verifies it against this SHA-256.
//!
//! Only `.sf2` files with a hash and a licence that allows any use are shown. The licence is
//! what the uploader entered, which the window says.

use super::checksum::Checksum;
use crate::http;
use serde::Deserialize;

pub const SITE: &str = "https://musical-artifacts.com";
/// The site's own SoundFont listing, for "open in browser".
pub const BROWSE_URL: &str = "https://musical-artifacts.com/artifacts?formats=sf2";

/// One listed SoundFont.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Artifact {
    pub id: u64,
    pub name: String,
    pub author: String,
    pub description: String,
    pub licence: &'static str,
    /// Direct file link (opens in the browser, which passes the site's bot check).
    pub file_url: String,
    /// File name the browser will most likely save it as.
    pub file_name: String,
    pub sha256: Checksum,
    pub downloads: u64,
}

impl Artifact {
    pub fn page_url(&self) -> String {
        format!("{SITE}/artifacts/{}", self.id)
    }
}

#[derive(Deserialize)]
struct Raw {
    id: u64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    license: Option<String>,
    #[serde(default)]
    file: Option<String>,
    #[serde(default)]
    file_hash: Option<String>,
    #[serde(default)]
    download_count: Option<u64>,
}

/// Licence keys the site uses that allow any use, including commercial music, with their
/// display names. Anything else ("copyright", "gray", "various", non-commercial ones) is hidden.
const FREE_LICENCES: &[(&str, &str)] = &[
    ("public", "Public domain"),
    ("cc0", "CC0"),
    ("wtfpl", "WTFPL"),
    ("mit", "MIT"),
    ("by", "CC BY 4.0"),
    ("by-4", "CC BY 4.0"),
    ("by-3", "CC BY 3.0"),
    ("by-sa", "CC BY-SA 4.0"),
    ("by-sa-4", "CC BY-SA 4.0"),
    ("by-sa-3", "CC BY-SA 3.0"),
    ("gpl", "GPL"),
    ("gpl-v2", "GPL v2"),
    ("gpl-v3", "GPL v3"),
    ("lgpl", "LGPL"),
];

/// The display name of a licence key we accept, or `None` to hide the entry.
pub fn free_licence(key: &str) -> Option<&'static str> {
    FREE_LICENCES.iter().find(|(k, _)| k.eq_ignore_ascii_case(key.trim())).map(|(_, name)| *name)
}

/// One page (20 entries before filtering) of SoundFonts matching `query` (empty = newest).
pub fn search(query: &str, page: u32, user_agent: &str) -> Result<Page, String> {
    let mut url = format!("{SITE}/artifacts.json?formats=sf2&page={}", page.max(1));
    let q = encode_query(query.trim());
    if !q.is_empty() {
        url.push_str("&q=");
        url.push_str(&q);
    }
    let req = http::Request { url: &url, user_agent, headers: &[("Accept", "application/json")], timeout_ms: 15_000 };
    let resp = http::get(&req, 4 << 20)?;
    if !resp.is_success() {
        return Err(format!("Musical Artifacts answered HTTP {}", resp.status));
    }
    parse(&resp.body)
}

/// The site answers 20 entries per page.
const PAGE_SIZE: usize = 20;

/// One page of usable entries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub artifacts: Vec<Artifact>,
    /// The site had a full page, so there may be more (even if none of these were usable).
    pub more: bool,
}

/// Parses an `artifacts.json` answer and keeps only usable entries.
pub fn parse(body: &[u8]) -> Result<Page, String> {
    let raw: Vec<Raw> = serde_json::from_slice(body).map_err(|e| format!("unexpected answer from Musical Artifacts: {e}"))?;
    let more = raw.len() >= PAGE_SIZE;
    Ok(Page { artifacts: raw.into_iter().filter_map(usable).collect(), more })
}

fn usable(r: Raw) -> Option<Artifact> {
    let licence = free_licence(r.license.as_deref()?)?;
    let file_url = r.file?;
    if !file_url.starts_with(&format!("{SITE}/")) {
        return None;
    }
    let file_name = file_url.rsplit('/').next()?.to_string();
    if !file_name.to_ascii_lowercase().ends_with(".sf2") {
        return None;
    }
    let sha256 = Checksum::parse_sha256(r.file_hash.as_deref()?)?;
    Some(Artifact {
        id: r.id,
        name: r.name.trim().to_string(),
        author: r.author.unwrap_or_default().trim().to_string(),
        description: r.description.unwrap_or_default().trim().to_string(),
        licence,
        file_url,
        file_name: decode_percent(&file_name),
        sha256,
        downloads: r.download_count.unwrap_or(0),
    })
}

/// Percent-encodes a search query for a URL.
fn encode_query(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// `%20` → space, for the name the browser saves the file under.
fn decode_percent(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"[
      {"id":8890,"name":"LibreArachno Calliope","author":"x","license":"public","formats":["sf2"],
       "file":"https://musical-artifacts.com/artifacts/8890/LbAra_Calliope.sf2",
       "file_hash":"54f161fbe46c2ac1aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","download_count":12},
      {"id":10291,"name":"Game rip","license":"copyright","file":"https://musical-artifacts.com/artifacts/10291/SegaSonic.sf2",
       "file_hash":"919340fbc2f372a9f1459b0a300e37dcfb2efce2e8d4a139a165fa00d3bbc11b"},
      {"id":8817,"name":"GeneralUserGS 2.01","license":"gray","file":"https://musical-artifacts.com/artifacts/8817/GeneralUser-GS.sf2",
       "file_hash":"e5d3617c427e94fe388980d83bc955359047a53842b60ffe5558df8bc19c0300"},
      {"id":7890,"name":"Zipped","license":"by-3","file":"https://musical-artifacts.com/artifacts/7890/MV30.sf2.7z",
       "file_hash":"5cc3721774f0cf590651d837bf8b1293be35e366eb9ffce047d86728ebcc6deb"},
      {"id":10067,"name":"No file","license":"by","file":null,"file_hash":null},
      {"id":1,"name":"Elsewhere","license":"mit","file":"https://evil.example/a.sf2",
       "file_hash":"5cc3721774f0cf590651d837bf8b1293be35e366eb9ffce047d86728ebcc6deb"},
      {"id":2,"name":"Bad hash","license":"mit","file":"https://musical-artifacts.com/artifacts/2/a.sf2","file_hash":"abc"},
      {"id":3,"name":" Spaced  ","license":"BY-SA-3","file":"https://musical-artifacts.com/artifacts/3/My%20Font.SF2",
       "file_hash":"5cc3721774f0cf590651d837bf8b1293be35e366eb9ffce047d86728ebcc6deb"}
    ]"#;

    #[test]
    fn keeps_only_free_sf2_files_with_a_hash() {
        let page = parse(SAMPLE.as_bytes()).unwrap();
        assert!(!page.more);
        let list = page.artifacts;
        let ids: Vec<u64> = list.iter().map(|a| a.id).collect();
        assert_eq!(ids, [8890, 3]);
        assert_eq!(list[0].licence, "Public domain");
        assert_eq!(list[0].downloads, 12);
        assert_eq!(list[0].page_url(), "https://musical-artifacts.com/artifacts/8890");
        assert_eq!(list[1].name, "Spaced");
        assert_eq!(list[1].licence, "CC BY-SA 3.0");
        assert_eq!(list[1].file_name, "My Font.SF2");
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse(b"<!DOCTYPE html>").is_err());
        assert_eq!(parse(b"[]").unwrap(), Page { artifacts: Vec::new(), more: false });
    }

    #[test]
    fn licence_filter() {
        assert_eq!(free_licence("wtfpl"), Some("WTFPL"));
        for hidden in ["copyright", "gray", "various", "by-nc", "by-nc-sa", "by-nc-3", "falv13", ""] {
            assert_eq!(free_licence(hidden), None, "{hidden}");
        }
    }

    #[test]
    fn encodes_queries() {
        assert_eq!(encode_query("grand piano&x=1"), "grand+piano%26x%3D1");
        assert_eq!(encode_query("é"), "%C3%A9");
        assert_eq!(decode_percent("a%20b%2"), "a b%2");
    }
}
