//! Reading a GitHub release: its version and notes, which asset is the app's downloadable build
//! (Windows `.exe` or macOS `.zip`), and which (optional) asset holds its SHA-256.

use crate::version::Version;
use serde::{Deserialize, Serialize};

/// Which downloadable release asset this build knows how to install.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetKind {
    /// Check version and release notes only (no downloadable asset required).
    None,
    /// Portable Windows executable (`RustGuitar-v<ver>.exe`).
    WindowsExe,
    /// Zipped macOS app bundle (`RustGuitar-v<ver>-macOS.zip`).
    MacOsZip,
}

impl AssetKind {
    /// The asset kind for the target OS being compiled.
    pub const fn current() -> Self {
        if cfg!(windows) {
            AssetKind::WindowsExe
        } else if cfg!(target_os = "macos") {
            AssetKind::MacOsZip
        } else {
            AssetKind::None
        }
    }
}

/// The parts of the latest release the updater needs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseInfo {
    pub tag: String,
    pub version: Version,
    /// Release notes (Markdown as written on GitHub).
    pub notes: String,
    /// The release's page on github.com.
    pub html_url: String,
    /// The asset to install. Empty when the release was read without one (builds that
    /// can't update themselves only need the version and notes).
    pub asset_name: String,
    pub asset_url: String,
    /// Size GitHub reports for the asset (0 when unknown).
    pub asset_size: u64,
    pub sha256_url: Option<String>,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

/// Parses a `/releases/latest` answer. `exe_prefix` is how release files are named
/// (`"RustGuitar-v"` for `RustGuitar-v0.1.2.exe` or `RustGuitar-v0.1.2-macOS.zip`).
pub fn parse_release(body: &[u8], repo: &str, asset_kind: AssetKind, exe_prefix: &str) -> Result<ReleaseInfo, String> {
    let rel: GhRelease = serde_json::from_slice(body).map_err(|e| format!("GitHub sent an unexpected answer ({e})"))?;
    let version = Version::parse(&rel.tag_name).ok_or_else(|| format!("the latest release tag “{}” isn't a version", rel.tag_name))?;
    let names: Vec<&str> = rel.assets.iter().map(|a| a.name.as_str()).collect();
    let asset = match asset_kind {
        AssetKind::None => None,
        AssetKind::WindowsExe => Some(
            select_exe_asset(&names, exe_prefix, version)
                .map(|i| &rel.assets[i])
                .ok_or_else(|| format!("release {} has no Windows download named {exe_prefix}….exe", rel.tag_name))?,
        ),
        AssetKind::MacOsZip => Some(
            select_macos_zip_asset(&names, exe_prefix, version)
                .map(|i| &rel.assets[i])
                .ok_or_else(|| format!("release {} has no macOS download named {exe_prefix}…-macOS.zip", rel.tag_name))?,
        ),
    };
    let sha256_url = asset.and_then(|a| select_sha256_asset(&names, &a.name)).map(|i| rel.assets[i].browser_download_url.clone());
    let html_url = if rel.html_url.is_empty() { format!("https://github.com/{repo}/releases/tag/{}", rel.tag_name) } else { rel.html_url };
    Ok(ReleaseInfo {
        tag: rel.tag_name,
        version,
        notes: rel.body.unwrap_or_default().trim().to_string(),
        html_url,
        asset_name: asset.map(|e| e.name.clone()).unwrap_or_default(),
        asset_url: asset.map(|e| e.browser_download_url.clone()).unwrap_or_default(),
        asset_size: asset.map_or(0, |e| e.size),
        sha256_url,
    })
}

/// Index of the app's `.exe` among `names`, preferring, in order:
/// `{prefix}{version}.exe`, any `{prefix}*.exe`, and the only `.exe` when there is exactly one.
/// Matching ignores case. Other executables (helpers, installers of other tools) are never
/// picked while a better match exists, and an ambiguous release yields `None`.
pub fn select_exe_asset(names: &[&str], exe_prefix: &str, version: Version) -> Option<usize> {
    let prefix = exe_prefix.to_ascii_lowercase();
    let lower: Vec<String> = names.iter().map(|n| n.to_ascii_lowercase()).collect();
    let is_exe = |n: &String| n.ends_with(".exe");
    let exact = format!("{prefix}{version}.exe");
    if let Some(i) = lower.iter().position(|n| *n == exact) {
        return Some(i);
    }
    if !prefix.is_empty()
        && let Some(i) = lower.iter().position(|n| is_exe(n) && n.starts_with(&prefix))
    {
        return Some(i);
    }
    let mut exes = lower.iter().enumerate().filter(|(_, n)| is_exe(n));
    match (exes.next(), exes.next()) {
        (Some((i, _)), None) => Some(i),
        _ => None,
    }
}

/// Index of the app's macOS `.zip` bundle among `names`, preferring, in order:
/// `{prefix}{version}-macos.zip`, any `.zip` starting with `{prefix}` and containing `"macos"`,
/// and the only `.zip` containing `"macos"` or `"darwin"`. Matching ignores case.
pub fn select_macos_zip_asset(names: &[&str], exe_prefix: &str, version: Version) -> Option<usize> {
    let prefix = exe_prefix.to_ascii_lowercase();
    let lower: Vec<String> = names.iter().map(|n| n.to_ascii_lowercase()).collect();
    let is_zip = |n: &String| n.ends_with(".zip");
    let exact = format!("{prefix}{version}-macos.zip");
    if let Some(i) = lower.iter().position(|n| *n == exact) {
        return Some(i);
    }
    if !prefix.is_empty()
        && let Some(i) = lower.iter().position(|n| is_zip(n) && n.starts_with(&prefix) && n.contains("macos"))
    {
        return Some(i);
    }
    let mut zips = lower.iter().enumerate().filter(|(_, n)| is_zip(n) && (n.contains("macos") || n.contains("darwin")));
    match (zips.next(), zips.next()) {
        (Some((i, _)), None) => Some(i),
        _ => None,
    }
}

/// Index of the checksum file for `asset_name`: `{asset}.sha256`, else a `.sha256` mentioning the
/// asset's stem (without `.exe`/`.zip`), else `SHA256SUMS(.txt)`.
pub fn select_sha256_asset(names: &[&str], asset_name: &str) -> Option<usize> {
    let lower: Vec<String> = names.iter().map(|n| n.to_ascii_lowercase()).collect();
    let asset = asset_name.to_ascii_lowercase();
    let stem = asset.strip_suffix(".exe").or_else(|| asset.strip_suffix(".zip")).unwrap_or(&asset);
    let exact = format!("{asset}.sha256");
    lower
        .iter()
        .position(|n| *n == exact)
        .or_else(|| lower.iter().position(|n| n.ends_with(".sha256") && n.contains(stem)))
        .or_else(|| lower.iter().position(|n| n == "sha256sums.txt" || n == "sha256sums"))
}

/// The expected digest for `asset_name` in a checksum file: the line naming the asset
/// (`<hex>  RustGuitar-v0.1.2.exe`, `<hex> *name`, `SHA256 (name) = <hex>`), else the first
/// 64-hex token in the file (a `.sha256` holding only the digest).
pub fn parse_sha256_text(text: &str, asset_name: &str) -> Option<String> {
    let asset = asset_name.to_ascii_lowercase();
    let hex_token = |line: &str| {
        line.split(|c: char| c.is_whitespace() || matches!(c, '*' | ':' | '=' | '(' | ')'))
            .find(|t| t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(str::to_ascii_lowercase)
    };
    text.lines().filter(|l| l.to_ascii_lowercase().contains(&asset)).find_map(hex_token).or_else(|| text.lines().find_map(hex_token))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RELEASE: &[u8] = br#"{
        "tag_name": "v0.1.2",
        "body": "  ### What's new\n- Updates from GitHub  ",
        "html_url": "https://github.com/owner/rustguitar/releases/tag/v0.1.2",
        "assets": [
            { "name": "helper.exe", "browser_download_url": "https://example.com/helper.exe", "size": 1000 },
            { "name": "build-manifest-v0.1.2.json", "browser_download_url": "https://example.com/m.json", "size": 300 },
            { "name": "RustGuitar-v0.1.2.exe", "browser_download_url": "https://example.com/RustGuitar-v0.1.2.exe", "size": 9500000 },
            { "name": "RustGuitar-v0.1.2.exe.sha256", "browser_download_url": "https://example.com/RustGuitar-v0.1.2.exe.sha256", "size": 90 }
        ]
    }"#;

    #[test]
    fn reads_the_packaged_release() {
        let r = parse_release(RELEASE, "owner/rustguitar", AssetKind::WindowsExe, "RustGuitar-v").unwrap();
        assert_eq!(r.version, Version::new(0, 1, 2));
        assert_eq!(r.asset_name, "RustGuitar-v0.1.2.exe");
        assert_eq!(r.asset_url, "https://example.com/RustGuitar-v0.1.2.exe");
        assert_eq!(r.asset_size, 9_500_000);
        assert_eq!(r.sha256_url.as_deref(), Some("https://example.com/RustGuitar-v0.1.2.exe.sha256"));
        assert_eq!(r.notes, "### What's new\n- Updates from GitHub");
    }

    #[test]
    fn reads_the_macos_release() {
        let body = br#"{
            "tag_name": "v0.1.29",
            "body": "macOS release",
            "html_url": "https://github.com/owner/rustguitar/releases/tag/v0.1.29",
            "assets": [
                { "name": "RustGuitar-v0.1.29.exe", "browser_download_url": "https://example.com/win.exe", "size": 7500000 },
                { "name": "RustGuitar-v0.1.29-macOS.dmg", "browser_download_url": "https://example.com/mac.dmg", "size": 8000000 },
                { "name": "RustGuitar-v0.1.29-macOS.zip", "browser_download_url": "https://example.com/mac.zip", "size": 7800000 },
                { "name": "RustGuitar-v0.1.29-macOS.zip.sha256", "browser_download_url": "https://example.com/mac.zip.sha256", "size": 95 }
            ]
        }"#;
        let r = parse_release(body, "owner/rustguitar", AssetKind::MacOsZip, "RustGuitar-v").unwrap();
        assert_eq!(r.version, Version::new(0, 1, 29));
        assert_eq!(r.asset_name, "RustGuitar-v0.1.29-macOS.zip");
        assert_eq!(r.asset_url, "https://example.com/mac.zip");
        assert_eq!(r.asset_size, 7_800_000);
        assert_eq!(r.sha256_url.as_deref(), Some("https://example.com/mac.zip.sha256"));
        assert!(parse_release(RELEASE, "owner/rustguitar", AssetKind::MacOsZip, "RustGuitar-v").is_err());
    }

    #[test]
    fn missing_page_url_and_bad_tags() {
        let r = parse_release(
            br#"{"tag_name":"v1.0.0","assets":[{"name":"RustGuitar-v1.0.0.exe","browser_download_url":"u"}]}"#,
            "o/r",
            AssetKind::WindowsExe,
            "RustGuitar-v",
        )
        .unwrap();
        assert_eq!(r.html_url, "https://github.com/o/r/releases/tag/v1.0.0");
        assert_eq!(r.sha256_url, None);
        assert!(parse_release(br#"{"tag_name":"nightly","assets":[]}"#, "o/r", AssetKind::WindowsExe, "RustGuitar-v").is_err());
        assert!(
            parse_release(
                br#"{"tag_name":"v1.0.0","assets":[{"name":"notes.txt","browser_download_url":"u"}]}"#,
                "o/r",
                AssetKind::WindowsExe,
                "RustGuitar-v"
            )
            .is_err()
        );
        assert!(parse_release(b"<html>rate limited</html>", "o/r", AssetKind::WindowsExe, "RustGuitar-v").is_err());
    }

    #[test]
    fn check_only_builds_need_no_executable() {
        let notes_only = br#"{"tag_name":"v1.0.0","body":" Notes ","assets":[{"name":"notes.txt","browser_download_url":"u"}]}"#;
        let r = parse_release(notes_only, "o/r", AssetKind::None, "RustGuitar-v").unwrap();
        assert_eq!((r.version, r.notes.as_str()), (Version::new(1, 0, 0), "Notes"));
        assert_eq!((r.asset_name.as_str(), r.asset_url.as_str(), r.asset_size, r.sha256_url), ("", "", 0, None));
        let full = parse_release(RELEASE, "owner/rustguitar", AssetKind::None, "RustGuitar-v").unwrap();
        assert_eq!(full.asset_name, "", "nothing to download, so no asset is picked");
    }

    #[test]
    fn picks_the_app_executable() {
        let v = Version::new(0, 2, 0);
        let p = "RustGuitar-v";
        // exact name wins over an older-named build of the app
        assert_eq!(select_exe_asset(&["RustGuitar-v0.1.9.exe", "rustguitar-V0.2.0.EXE"], p, v), Some(1));
        // prefix match beats an unrelated exe
        assert_eq!(select_exe_asset(&["tool.exe", "RustGuitar-v0.2.0-windows.exe"], p, v), Some(1));
        // a single exe is accepted whatever its name
        assert_eq!(select_exe_asset(&["readme.md", "rustguitar.exe"], p, v), Some(1));
        // several unrelated exes are ambiguous
        assert_eq!(select_exe_asset(&["a.exe", "b.exe"], p, v), None);
        // no exe at all
        assert_eq!(select_exe_asset(&["RustGuitar-v0.2.0.zip"], p, v), None);
    }

    #[test]
    fn picks_the_macos_zip() {
        let v = Version::new(0, 2, 0);
        let p = "RustGuitar-v";
        assert_eq!(select_macos_zip_asset(&["RustGuitar-v0.1.9-macOS.zip", "rustguitar-v0.2.0-macos.ZIP"], p, v), Some(1));
        assert_eq!(select_macos_zip_asset(&["other-macOS.zip", "RustGuitar-v0.2.0-macOS-universal.zip"], p, v), Some(1));
        assert_eq!(select_macos_zip_asset(&["app-darwin.zip", "notes.txt"], p, v), Some(0));
        assert_eq!(select_macos_zip_asset(&["a-macos.zip", "b-darwin.zip"], p, v), None);
        assert_eq!(select_macos_zip_asset(&["RustGuitar-v0.2.0-macOS.dmg", "source.zip"], p, v), None);
    }

    #[test]
    fn picks_the_checksum_file() {
        let exe = "RustGuitar-v0.2.0.exe";
        assert_eq!(select_sha256_asset(&["x.sha256", "RustGuitar-v0.2.0.exe.sha256"], exe), Some(1));
        assert_eq!(select_sha256_asset(&["RustGuitar-v0.2.0.sha256"], exe), Some(0));
        assert_eq!(select_sha256_asset(&["SHA256SUMS.txt"], exe), Some(0));
        assert_eq!(select_sha256_asset(&["other.sha256"], exe), None);
        let zip = "RustGuitar-v0.2.0-macOS.zip";
        assert_eq!(select_sha256_asset(&["x.sha256", "RustGuitar-v0.2.0-macOS.zip.sha256"], zip), Some(1));
        assert_eq!(select_sha256_asset(&["RustGuitar-v0.2.0-macOS.sha256"], zip), Some(0));
    }

    #[test]
    fn reads_checksum_files() {
        let h = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let other = "f".repeat(64);
        let exe = "RustGuitar-v0.2.0.exe";
        assert_eq!(parse_sha256_text(&format!("{h}  {exe}\n"), exe).as_deref(), Some(h));
        assert_eq!(parse_sha256_text(&format!("{other} *a.exe\n{h} *{exe}\n"), exe).as_deref(), Some(h));
        assert_eq!(parse_sha256_text(&format!("SHA256 ({exe}) = {}\n", h.to_uppercase()), exe).as_deref(), Some(h));
        assert_eq!(parse_sha256_text(&format!("{h}\n"), exe).as_deref(), Some(h));
        assert_eq!(parse_sha256_text("no digest here", exe), None);
    }
}
