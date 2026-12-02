//! Asking an author's GitHub repository for the newest version of a SoundFont.
//!
//! GitHub's contents API reports a file's size and git blob hash; we download that exact blob
//! from the commit it belongs to and verify the hash, so a new upload by the author is picked up
//! without trusting anything but GitHub's own answer over HTTPS.

use super::catalog::{Entry, Live, Resolved};
use super::checksum::Checksum;
use crate::http;
use serde::Deserialize;

#[derive(Deserialize)]
struct Commit {
    sha: String,
    commit: CommitInfo,
}

#[derive(Deserialize)]
struct CommitInfo {
    committer: Option<Who>,
}

#[derive(Deserialize)]
struct Who {
    date: Option<String>,
}

#[derive(Deserialize)]
struct Contents {
    sha: String,
    size: u64,
}

/// The newest version of `entry`, or `Ok(None)` if it has no live source. When the newest
/// commit is the pinned one, the pinned copy (with its SHA-256) is returned.
pub fn resolve(entry: &Entry, user_agent: &str) -> Result<Option<Resolved>, String> {
    let Some(Live::GitHub { owner, repo, path, branch }) = entry.live else { return Ok(None) };
    let api = "https://api.github.com";
    let headers = [("Accept", "application/vnd.github+json")];
    let get = |url: &str| -> Result<Vec<u8>, String> {
        let req = http::Request { url, user_agent, headers: &headers, timeout_ms: 15_000 };
        let resp = http::get(&req, 256 * 1024)?;
        if !resp.is_success() {
            return Err(format!("GitHub answered HTTP {}", resp.status));
        }
        Ok(resp.body)
    };

    let commits: Vec<Commit> =
        serde_json::from_slice(&get(&format!("{api}/repos/{owner}/{repo}/commits?path={path}&sha={branch}&per_page=1"))?)
            .map_err(|e| format!("unexpected answer from GitHub: {e}"))?;
    let latest = commits.into_iter().next().ok_or("GitHub lists no commits for the file")?;
    if !is_hex(&latest.sha, 40) {
        return Err("unexpected commit id from GitHub".into());
    }
    if entry.pinned.url.contains(&latest.sha) {
        return Ok(Some(entry.pinned()));
    }
    let contents: Contents = serde_json::from_slice(&get(&format!("{api}/repos/{owner}/{repo}/contents/{path}?ref={}", latest.sha))?)
        .map_err(|e| format!("unexpected answer from GitHub: {e}"))?;
    let checksum = Checksum::parse_git_blob(&contents.sha).ok_or("unexpected file hash from GitHub")?;
    let date = latest.commit.committer.and_then(|c| c.date).map(|d| d.chars().take(10).collect::<String>());
    Ok(Some(Resolved {
        url: format!("https://raw.githubusercontent.com/{owner}/{repo}/{}/{path}", latest.sha),
        size: contents.size,
        checksum,
        version: match date {
            Some(d) => format!("newer than {} ({d})", entry.pinned.version),
            None => format!("newer than {}", entry.pinned.version),
        },
    }))
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_answers() {
        let commits: Vec<Commit> = serde_json::from_str(
            r#"[{"sha":"97049183643d5fc5a9322a69c5b09efb667c6c3a","commit":{"committer":{"date":"2026-02-23T05:16:02Z"},"message":"x"}}]"#,
        )
        .unwrap();
        assert!(is_hex(&commits[0].sha, 40));
        assert_eq!(commits[0].commit.committer.as_ref().unwrap().date.as_deref(), Some("2026-02-23T05:16:02Z"));
        let c: Contents = serde_json::from_str(
            r#"{"name":"GeneralUser-GS.sf2","sha":"ce013625030ba8dba906f756967f9e9ca394464a","size":32319396,"type":"file"}"#,
        )
        .unwrap();
        assert_eq!(c.size, 32_319_396);
        assert!(Checksum::parse_git_blob(&c.sha).is_some());
        assert!(!is_hex("../../etc", 40));
    }

    #[test]
    fn entries_without_a_live_source_resolve_to_nothing() {
        assert_eq!(resolve(&super::super::catalog::MUSESCORE_GENERAL, "test"), Ok(None));
    }
}
