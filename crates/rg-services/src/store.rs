//! Small JSON files in the app's data folder, written atomically, plus time helpers.

use serde::Serialize;
use serde::de::DeserializeOwned;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Reads and parses a JSON file; `None` when it is missing or unreadable.
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// Writes `value` as JSON through a sibling temporary file and a rename, so a crash or a full
/// disk never leaves a half-written file behind (the old one stays).
pub fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let json = serde_json::to_vec_pretty(value).map_err(io::Error::other)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Milliseconds since the UNIX epoch.
pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// "just now", "5 minutes ago", "1 hour ago", "3 days ago".
pub fn format_age(then_ms: u64, now_ms: u64) -> String {
    if then_ms == 0 || now_ms <= then_ms {
        return "just now".into();
    }
    let secs = (now_ms - then_ms) / 1000;
    let plural = |n: u64, unit: &str| if n == 1 { format!("1 {unit} ago") } else { format!("{n} {unit}s ago") };
    match secs {
        0..60 => "just now".into(),
        60..3_600 => plural(secs / 60, "minute"),
        3_600..86_400 => plural(secs / 3_600, "hour"),
        _ => plural(secs / 86_400, "day"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_ages() {
        let now = 1_800_000_000_000u64;
        assert_eq!(format_age(0, now), "just now");
        assert_eq!(format_age(now + 5, now), "just now");
        assert_eq!(format_age(now - 15_000, now), "just now");
        assert_eq!(format_age(now - 60_000, now), "1 minute ago");
        assert_eq!(format_age(now - 5 * 60_000, now), "5 minutes ago");
        assert_eq!(format_age(now - 3_600_000, now), "1 hour ago");
        assert_eq!(format_age(now - 4 * 3_600_000, now), "4 hours ago");
        assert_eq!(format_age(now - 86_400_000, now), "1 day ago");
        assert_eq!(format_age(now - 3 * 86_400_000, now), "3 days ago");
    }

    #[test]
    fn atomic_json_round_trip() {
        let dir = std::env::temp_dir().join(format!("rg-services-store-{}-{}", std::process::id(), now_ms()));
        let path = dir.join("nested").join("value.json");
        write_json_atomic(&path, &vec![1, 2, 3]).unwrap();
        write_json_atomic(&path, &vec![4, 5]).unwrap();
        assert_eq!(read_json::<Vec<i32>>(&path), Some(vec![4, 5]));
        assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().count(), 1, "no temporary file left");
        assert_eq!(read_json::<Vec<i32>>(&dir.join("missing.json")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
