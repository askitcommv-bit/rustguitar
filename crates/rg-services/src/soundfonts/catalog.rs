//! The curated list of free General MIDI SoundFonts the app offers to download.
//!
//! Every entry is pinned: a fixed URL, its exact size and its SHA-256, checked on
//! 2026-12-02 (see the research notes in the repository's history). An entry may also name a
//! *live* source (the author's GitHub repository), which is asked for the newest version when the
//! window opens; the pinned copy is the fallback when that lookup fails.
//!
//! Only `.sf2` files are listed: the synthesizer (rustysynth) can't read compressed `.sf3`.

use super::checksum::Checksum;

/// A licence as the author states it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Licence {
    /// Short name shown in the list ("MIT").
    pub name: &'static str,
    /// Where the full text is.
    pub url: &'static str,
    /// The licence allows passing the file on (bundling it, mirroring it).
    pub redistributable: bool,
}

/// A fixed copy of a file: where it is and exactly what it must be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pinned {
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
    /// Version label of this copy ("2.0.3").
    pub version: &'static str,
}

/// Where newer versions of an entry are published.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Live {
    /// A file in a GitHub repository; GitHub reports its git blob hash, which we verify.
    GitHub { owner: &'static str, repo: &'static str, path: &'static str, branch: &'static str },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Stable key (used for settings and tests).
    pub id: &'static str,
    pub name: &'static str,
    pub author: &'static str,
    pub description: &'static str,
    pub licence: Licence,
    /// The author's page, for "More info".
    pub homepage: &'static str,
    /// Name of the installed file in the SoundFont folder.
    pub file_name: &'static str,
    pub pinned: Pinned,
    pub live: Option<Live>,
}

/// One downloadable version of an entry, after asking its live source (or the pinned copy).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    pub url: String,
    /// Expected size in bytes (0 when the source doesn't say).
    pub size: u64,
    pub checksum: Checksum,
    pub version: String,
}

impl Entry {
    /// The pinned copy as a download.
    pub fn pinned(&self) -> Resolved {
        Resolved {
            url: self.pinned.url.to_string(),
            size: self.pinned.size,
            checksum: Checksum::parse_sha256(self.pinned.sha256).expect("catalogue hashes are valid hex (tested)"),
            version: self.pinned.version.to_string(),
        }
    }
}

pub const GENERALUSER_GS: Entry = Entry {
    id: "generaluser-gs",
    name: "GeneralUser GS",
    author: "S. Christian Collins",
    description: "Small, carefully balanced General MIDI and Roland GS bank (261 instruments, 13 drum kits). A good first choice.",
    licence: Licence {
        name: "GeneralUser GS License v2.0",
        url: "https://github.com/mrbumpy409/GeneralUser-GS/blob/main/documentation/LICENSE.txt",
        redistributable: true,
    },
    homepage: "https://www.schristiancollins.com/generaluser",
    file_name: "GeneralUser-GS.sf2",
    // The author's own repository, which exists "to offer an easier source for automated
    // packaging" (its README); the URL names a commit so this hash can never drift.
    pinned: Pinned {
        url: "https://raw.githubusercontent.com/mrbumpy409/GeneralUser-GS/97049183643d5fc5a9322a69c5b09efb667c6c3a/GeneralUser-GS.sf2",
        size: 32_319_396,
        sha256: "9575028c7a1f589f5770fccc8cff2734566af40cd26ed836944e9a5152688cfe",
        version: "2.0.3",
    },
    live: Some(Live::GitHub { owner: "mrbumpy409", repo: "GeneralUser-GS", path: "GeneralUser-GS.sf2", branch: "main" }),
};

pub const MUSESCORE_GENERAL: Entry = Entry {
    id: "musescore-general",
    name: "MuseScore General",
    author: "S. Christian Collins, after Frank Wen's FluidR3",
    description: "Larger, fuller General MIDI bank; MuseScore's default for years and the maintained successor of FluidR3.",
    licence: Licence {
        name: "MIT",
        url: "https://ftp.osuosl.org/pub/musescore/soundfont/MuseScore_General/MuseScore_General_License.md",
        redistributable: true,
    },
    homepage: "https://musescore.org/en/handbook/3/soundfonts-and-sfz-files",
    file_name: "MuseScore_General.sf2",
    // MuseScore's official download mirror. It publishes no checksum file, so this copy is
    // pinned only; a new upload at the same address fails the check instead of installing.
    pinned: Pinned {
        url: "https://ftp.osuosl.org/pub/musescore/soundfont/MuseScore_General/MuseScore_General.sf2",
        size: 215_614_036,
        sha256: "ee51d2c4b1525e70f19a45909c4fd7a2e26d91d115fa89dbf5a6bc413d8b9bf3",
        version: "0.2",
    },
    live: None,
};

/// Everything the window lists, smallest first.
pub const CATALOGUE: &[Entry] = &[GENERALUSER_GS, MUSESCORE_GENERAL];

/// Looks an entry up by its id.
pub fn find(id: &str) -> Option<&'static Entry> {
    CATALOGUE.iter().find(|e| e.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_are_well_formed() {
        let mut ids = std::collections::HashSet::new();
        let mut files = std::collections::HashSet::new();
        for e in CATALOGUE {
            assert!(ids.insert(e.id), "duplicate id {}", e.id);
            assert!(files.insert(e.file_name.to_ascii_lowercase()), "duplicate file {}", e.file_name);
            assert!(e.file_name.to_ascii_lowercase().ends_with(".sf2"), "{} must be .sf2 (rustysynth can't read .sf3)", e.id);
            assert!(!e.file_name.contains(['/', '\\', ':']), "{} file name must be a plain name", e.id);
            assert!(e.pinned.url.starts_with("https://"), "{} must download over HTTPS", e.id);
            assert!(e.licence.url.starts_with("https://") && e.homepage.starts_with("https://"));
            assert!(e.pinned.size > 0);
            assert!(!e.name.is_empty() && !e.description.is_empty() && !e.licence.name.is_empty() && !e.pinned.version.is_empty());
            let r = e.pinned();
            assert_eq!(r.size, e.pinned.size);
            assert!(matches!(r.checksum, Checksum::Sha256(_)));
            assert_eq!(r.checksum.to_string(), format!("sha256:{}", e.pinned.sha256));
            assert_eq!(find(e.id), Some(e));
        }
        assert_eq!(find("nope"), None);
    }

    #[test]
    fn listed_smallest_first_and_all_redistributable() {
        assert!(CATALOGUE.windows(2).all(|w| w[0].pinned.size <= w[1].pinned.size));
        // Everything here may be mirrored or bundled (only GeneralUser GS is small enough to bundle).
        assert!(CATALOGUE.iter().all(|e| e.licence.redistributable));
    }
}
