//! Low notes keep their pitch too (bass and low guitar strings), not only
//! the 440 Hz material of the main tests.

use tg_stretch::{Cue, Source, Stretcher};

fn pitch_after(freq: f64, speed: f64) -> f64 {
    let sr = 48_000u32;
    let frames = sr as usize * 12;
    let samples: Vec<i16> = (0..frames)
        .flat_map(|i| {
            let v = ((i as f64 / sr as f64) * freq * std::f64::consts::TAU).sin() * 12_000.0;
            [v as i16, v as i16]
        })
        .collect();
    let source = Source::with_onsets(samples, Vec::new());
    let mut st = Stretcher::new(sr);
    let out_frames = sr as usize * 8;
    let (mut l, mut r) = (vec![0.0f32; out_frames], vec![0.0f32; out_frames]);
    let block = 256;
    for b in 0..out_frames / block {
        let pos = (b * block) as f64 * speed;
        st.process(&source, Some(Cue { position: pos, speed }), &mut l[b * block..(b + 1) * block], &mut r[b * block..(b + 1) * block]);
    }
    // zero crossings over the settled middle 6 s
    let x = &l[sr as usize..sr as usize * 7];
    let ups: Vec<f64> =
        (1..x.len()).filter(|&i| x[i - 1] < 0.0 && x[i] >= 0.0).map(|i| i as f64 - x[i] as f64 / (x[i] - x[i - 1]) as f64).collect();
    let periods = (ups.len() - 1) as f64;
    sr as f64 * periods / (ups[ups.len() - 1] - ups[0])
}

#[test]
fn low_sines_keep_their_pitch() {
    for freq in [41.2, 55.0, 82.41, 110.0] {
        for speed in [0.5, 0.7, 0.85] {
            let got = pitch_after(freq, speed);
            let cents = 1200.0 * (got / freq).log2();
            println!("{freq:6.2} Hz at {speed}: {cents:+.2} cents");
            assert!(cents.abs() < 1.0, "{freq} Hz at {speed}x: {cents:+.2} cents");
        }
    }
}
