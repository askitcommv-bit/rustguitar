//! Version header detection.

use crate::cp1252;
use crate::cursor::Cursor;
use crate::error::{GtpError, Result};

/// The Guitar Pro file versions this crate can read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GtpVersion {
    /// "FICHIER GUITAR PRO v3.00"
    Gp300,
    /// "FICHIER GUITAR PRO v4.00"
    Gp400,
    /// "FICHIER GUITAR PRO v4.06"
    Gp406,
    /// "FICHIER GUITAR PRO L4.06"
    Gp406L,
    /// "FICHIER GUITAR PRO v5.00"
    Gp500,
    /// "FICHIER GUITAR PRO v5.10"
    Gp510,
}

impl GtpVersion {
    pub const ALL: [GtpVersion; 6] =
        [GtpVersion::Gp300, GtpVersion::Gp400, GtpVersion::Gp406, GtpVersion::Gp406L, GtpVersion::Gp500, GtpVersion::Gp510];

    /// The exact version text stored in the file header.
    pub fn version_string(self) -> &'static str {
        match self {
            GtpVersion::Gp300 => "FICHIER GUITAR PRO v3.00",
            GtpVersion::Gp400 => "FICHIER GUITAR PRO v4.00",
            GtpVersion::Gp406 => "FICHIER GUITAR PRO v4.06",
            GtpVersion::Gp406L => "FICHIER GUITAR PRO L4.06",
            GtpVersion::Gp500 => "FICHIER GUITAR PRO v5.00",
            GtpVersion::Gp510 => "FICHIER GUITAR PRO v5.10",
        }
    }

    /// Major format generation: 3, 4 or 5.
    pub fn major(self) -> u8 {
        match self {
            GtpVersion::Gp300 => 3,
            GtpVersion::Gp400 | GtpVersion::Gp406 | GtpVersion::Gp406L => 4,
            GtpVersion::Gp500 | GtpVersion::Gp510 => 5,
        }
    }

    /// GP 5.10 added a few fields over 5.00 (TuxGuitar "version code > 0").
    pub(crate) fn is_510(self) -> bool {
        self == GtpVersion::Gp510
    }

    pub(crate) fn from_version_string(s: &str) -> Option<GtpVersion> {
        Self::ALL.into_iter().find(|v| v.version_string() == s)
    }
}

/// Length of the version block: one length byte plus a 30-byte field.
pub(crate) const VERSION_FIELD: usize = 30;

/// Read the version block and return its decoded text (which may not be a
/// known version).
pub(crate) fn read_version_text(c: &mut Cursor) -> Result<String> {
    let len = c.u8()? as usize;
    let field = c.take(VERSION_FIELD)?;
    Ok(cp1252::decode(&field[..len.min(VERSION_FIELD)]))
}

/// Read the version block and resolve it to a supported version.
pub(crate) fn read_version(c: &mut Cursor) -> Result<GtpVersion> {
    let text = read_version_text(c)?;
    GtpVersion::from_version_string(&text).ok_or(GtpError::UnsupportedVersion(text))
}
