//! Print the ranked voicings of chords: `cargo run -p tg-chords --example rank -- G D/F# Fmaj7`.
//! Optional `--tuning=drop-d|open-g|dadgad|7|bass4|bass5|uke` and `--n=20`.

use tg_chords::*;
use tg_model::tuning;

fn show(frets: &[Option<u8>]) -> String {
    let wide = frets.iter().flatten().any(|&f| f > 9);
    let parts: Vec<String> = frets.iter().rev().map(|f| f.map_or("x".to_string(), |f| f.to_string())).collect();
    parts.join(if wide { " " } else { "" })
}

fn main() {
    let mut tuning: &[u8] = &tuning::GUITAR_STANDARD;
    let mut n = 12;
    let mut chords = Vec::new();
    for arg in std::env::args().skip(1) {
        if let Some(t) = arg.strip_prefix("--tuning=") {
            tuning = match t {
                "drop-d" => &tuning::GUITAR_DROP_D,
                "open-g" => &tuning::GUITAR_OPEN_G,
                "dadgad" => &tuning::GUITAR_DADGAD,
                "7" => &tuning::GUITAR_7_STRING,
                "bass4" => &tuning::BASS_4_STANDARD,
                "bass5" => &tuning::BASS_5_STANDARD,
                "uke" => &tuning::UKULELE,
                _ => panic!("unknown tuning {t}"),
            };
        } else if let Some(v) = arg.strip_prefix("--n=") {
            n = v.parse().unwrap();
        } else {
            chords.push(arg);
        }
    }
    for chord in chords {
        let spec: ChordSpec = chord.parse().expect("chord name");
        let all = voicings(&spec, tuning, &VoicingOptions::default());
        println!("{spec} ({} voicings)", all.len());
        for v in all.iter().take(n) {
            let fingers: String = v.fingering.fingers.iter().rev().map(|f| f.map_or(".", |f| f.label())).collect();
            let named = name_frets(&v.frets, tuning, &NamingOptions::default()).first().map(|c| c.spec.to_string()).unwrap_or_default();
            println!("  {:>20}  {fingers:8} score {:>4}  base {:>2}  {named}", show(&v.frets), v.score, v.base_fret());
        }
    }
}
