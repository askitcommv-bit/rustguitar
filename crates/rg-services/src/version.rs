//! Release versions (`v1.2.3`) and how they compare.

use serde::{Deserialize, Serialize};
use std::fmt;

/// `major.minor.patch`; ordering is numeric, so 0.10.0 is newer than 0.9.9.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl Version {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Version { major, minor, patch }
    }

    /// Parses `"v1.2.3"`, `"V1.2.3-rc1"`, `"1.2.0+build42"` or `"1.3"` (patch 0). Pre-release
    /// and build suffixes are ignored; anything else (four parts, letters) is `None`.
    pub fn parse(s: &str) -> Option<Version> {
        let s = s.trim();
        let s = s.strip_prefix(['v', 'V']).unwrap_or(s);
        let core = s.split(['-', '+']).next()?.trim();
        let mut parts = core.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = match parts.next() {
            Some(p) => p.parse().ok()?,
            None => 0,
        };
        if parts.next().is_some() {
            return None;
        }
        Some(Version { major, minor, patch })
    }

    /// `"v1.2.3"`.
    pub fn tag(&self) -> String {
        format!("v{self}")
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tags() {
        assert_eq!(Version::parse("v1.2.0"), Some(Version::new(1, 2, 0)));
        assert_eq!(Version::parse("V2.10.3-beta.1"), Some(Version::new(2, 10, 3)));
        assert_eq!(Version::parse("1.4.5+build9"), Some(Version::new(1, 4, 5)));
        assert_eq!(Version::parse(" 1.3 "), Some(Version::new(1, 3, 0)));
        assert_eq!(Version::parse("bad"), None);
        assert_eq!(Version::parse("v"), None);
        assert_eq!(Version::parse("1.2.3.4"), None);
        assert_eq!(Version::parse("1.x.3"), None);
    }

    #[test]
    fn compares_numerically() {
        let v = |s| Version::parse(s).unwrap();
        assert!(v("v0.1.2") > v("0.1.1"));
        assert!(v("0.10.0") > v("0.9.9"));
        assert!(v("1.0.0") > v("0.99.99"));
        assert_eq!(v("v1.2.0-rc1"), v("1.2.0"));
        assert_eq!(v("0.1.1").tag(), "v0.1.1");
    }
}
