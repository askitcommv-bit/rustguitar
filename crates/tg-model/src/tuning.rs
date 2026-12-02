//! Common tunings (string 1 = highest string first).

pub const GUITAR_STANDARD: [u8; 6] = [64, 59, 55, 50, 45, 40];
pub const GUITAR_DROP_D: [u8; 6] = [64, 59, 55, 50, 45, 38];
pub const GUITAR_HALF_STEP_DOWN: [u8; 6] = [63, 58, 54, 49, 44, 39];
pub const GUITAR_OPEN_G: [u8; 6] = [62, 59, 55, 50, 43, 38];
pub const GUITAR_DADGAD: [u8; 6] = [62, 57, 55, 50, 45, 38];
pub const GUITAR_7_STRING: [u8; 7] = [64, 59, 55, 50, 45, 40, 35];
pub const BASS_4_STANDARD: [u8; 4] = [43, 38, 33, 28];
pub const BASS_5_STANDARD: [u8; 5] = [43, 38, 33, 28, 23];
pub const UKULELE: [u8; 4] = [69, 64, 60, 67];
pub const BANJO_5: [u8; 5] = [62, 59, 55, 50, 67];
/// Drum tracks use 6 "strings" whose values only matter for the editor.
pub const DRUMS: [u8; 6] = [0, 0, 0, 0, 0, 0];

pub struct Preset {
    pub name: &'static str,
    pub strings: &'static [u8],
}

pub const PRESETS: &[Preset] = &[
    Preset { name: "Guitar - Standard (EADGBE)", strings: &GUITAR_STANDARD },
    Preset { name: "Guitar - Drop D", strings: &GUITAR_DROP_D },
    Preset { name: "Guitar - Half step down", strings: &GUITAR_HALF_STEP_DOWN },
    Preset { name: "Guitar - Open G", strings: &GUITAR_OPEN_G },
    Preset { name: "Guitar - DADGAD", strings: &GUITAR_DADGAD },
    Preset { name: "Guitar - 7 string", strings: &GUITAR_7_STRING },
    Preset { name: "Bass - 4 string", strings: &BASS_4_STANDARD },
    Preset { name: "Bass - 5 string", strings: &BASS_5_STANDARD },
    Preset { name: "Ukulele (GCEA)", strings: &UKULELE },
    Preset { name: "Banjo - Open G", strings: &BANJO_5 },
];
