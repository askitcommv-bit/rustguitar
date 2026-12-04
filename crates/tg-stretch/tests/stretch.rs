//! Behavioural tests of the public API: transparency, position lock, jumps,
//! edges, stereo, robustness.

use tg_stretch::{Cue, Onset, Source, Stretcher};

const SR: u32 = 48_000;

fn noise(frames: usize, seed: u32) -> Vec<i16> {
    let mut s = seed.max(1);
    (0..frames * 2)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            (s >> 17) as i16 - 16384
        })
        .collect()
}

fn sine(frames: usize, f: f64, amp: f64) -> Vec<i16> {
    (0..frames)
        .flat_map(|i| {
            let v = ((2.0 * std::f64::consts::PI * f * i as f64 / SR as f64).sin() * amp * 32767.0) as i16;
            [v, v]
        })
        .collect()
}

/// Drive like the engine: per block, `pos(t)` and `speed(t)` at its start.
fn run(s: &mut Stretcher, src: &Source, blocks: &[usize], mut cue: impl FnMut(usize) -> Option<Cue>) -> (Vec<f32>, Vec<f32>) {
    let (mut l, mut r) = (Vec::new(), Vec::new());
    let (mut bl, mut br) = (vec![0.0f32; 4096], vec![0.0f32; 4096]);
    let mut t = 0;
    for &n in blocks {
        s.process(src, cue(t), &mut bl[..n], &mut br[..n]);
        l.extend_from_slice(&bl[..n]);
        r.extend_from_slice(&br[..n]);
        t += n;
    }
    (l, r)
}

/// Pseudo-random block sizes 1..=max.
fn blocks(total: usize, max: usize, seed: u32) -> Vec<usize> {
    let mut s = seed.max(1);
    let mut v = Vec::new();
    let mut t = 0;
    while t < total {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        let n = (1 + (s as usize % max)).min(total - t);
        v.push(n);
        t += n;
    }
    v
}

#[test]
fn speed_one_is_bit_exact_even_with_position_jitter() {
    let pcm = noise(SR as usize, 1);
    let src = Source::new(pcm.clone(), SR);
    let mut s = Stretcher::new(SR);
    let start = 1000.25;
    let mut k = 0u32;
    let (l, r) = run(&mut s, &src, &blocks(30_000, 700, 9), |t| {
        k = k.wrapping_mul(1103515245).wrapping_add(12345);
        let jitter = (k >> 16) as f64 / 65536.0 * 0.6 - 0.3;
        Some(Cue { position: start + t as f64 + jitter, speed: 1.0 })
    });
    // after the 3 ms start fade, every sample is exactly the source sample
    for t in 200..l.len() {
        let i = 1000 + t;
        assert_eq!(l[t], pcm[2 * i] as f32 / 32768.0, "left {t}");
        assert_eq!(r[t], pcm[2 * i + 1] as f32 / 32768.0, "right {t}");
    }
}

/// Clicks every 5 s in silence, played for 10 minutes of output with random
/// block sizes and a speed change in the middle: every click must land on
/// its exact score time, the last one as precisely as the first.
#[test]
fn position_stays_locked_over_ten_minutes() {
    let src_secs = 600;
    let frames = src_secs * SR as usize;
    let mut pcm = vec![0i16; frames * 2];
    let mut onsets = Vec::new();
    let period = 5 * SR as usize;
    let mut c = SR as usize;
    while c + 100 < frames {
        for i in 0..48 {
            let v = (20000.0 * (-(i as f64) / 8.0).exp()) as i16 * if i % 2 == 0 { 1 } else { -1 };
            pcm[2 * (c + i)] = v;
            pcm[2 * (c + i) + 1] = v;
        }
        onsets.push(Onset { position: c as f64, strength: 10.0 });
        c += period;
    }
    let src = Source::with_onsets(pcm, onsets.clone());
    let mut s = Stretcher::new(SR);
    // the engine: 0.8x for the first 200 s of output, then 0.65x
    let switch = 200 * SR as usize;
    let pos_at = |t: usize| if t < switch { t as f64 * 0.8 } else { switch as f64 * 0.8 + (t - switch) as f64 * 0.65 };
    let speed_at = |t: usize| if t < switch { 0.8 } else { 0.65 };
    let total = 600 * SR as usize;
    let (l, _) = run(&mut s, &src, &blocks(total, 1024, 5), |t| Some(Cue { position: pos_at(t), speed: speed_at(t) }));
    let mut checked = 0;
    for o in &onsets {
        // exact output time of the click (invert the engine's map)
        let t = if o.position < switch as f64 * 0.8 { o.position / 0.8 } else { switch as f64 + (o.position - switch as f64 * 0.8) / 0.65 };
        let t = t.round() as usize;
        if t + 2000 >= l.len() {
            break;
        }
        let peak = (t - 2000..t + 2000).max_by(|&a, &b| l[a].abs().total_cmp(&l[b].abs())).unwrap();
        assert!((peak as i64 - t as i64).abs() <= 1, "click at source {} expected at {t}, found at {peak}", o.position);
        checked += 1;
    }
    assert!(checked > 80, "{checked}");
}

/// Max |second difference|: a click or discontinuity shows up as a spike.
fn roughness(x: &[f32]) -> f32 {
    x.windows(3).map(|w| (w[0] - 2.0 * w[1] + w[2]).abs()).fold(0.0, f32::max)
}

#[test]
fn jumps_stops_and_swaps_are_click_free() {
    let tone = sine(4 * SR as usize, 220.0, 0.5);
    let src = Source::new(tone.clone(), SR);
    let other = Source::new(sine(4 * SR as usize, 330.0, 0.5), SR);
    // steady-state roughness of the higher (330 Hz) tone
    let steady = 0.5 * (2.0 * std::f32::consts::PI * 330.0 / SR as f32).powi(2);
    for speed in [1.0, 0.75] {
        let mut s = Stretcher::new(SR);
        let mut pos = 0.0;
        let mut l = Vec::new();
        let (mut bl, mut br) = (vec![0.0f32; 256], vec![0.0f32; 256]);
        for b in 0..1200 {
            // jump to an unrelated phase every ~0.25 s; pause and resume;
            // swap the source once
            if b % 47 == 46 {
                pos = (pos * 7.31 + 12345.678) % (3.0 * SR as f64);
            }
            let cue = if (600..620).contains(&b) { None } else { Some(Cue { position: pos, speed }) };
            let which = if b >= 900 { &other } else { &src };
            s.process(which, cue, &mut bl, &mut br);
            l.extend_from_slice(&bl);
            if cue.is_some() {
                pos += 256.0 * speed;
            }
        }
        let rough = roughness(&l);
        let at = l.windows(3).position(|w| (w[0] - 2.0 * w[1] + w[2]).abs() == rough).unwrap();
        assert!(
            rough < steady * 6.0,
            "speed {speed}: roughness {rough} vs steady {steady} at {at} (block {}): {:?}",
            at / 256,
            &l[at - 4..at + 6]
        );
    }
}

#[test]
fn silence_outside_the_source() {
    let pcm = noise(SR as usize, 3);
    let src = Source::new(pcm, SR);
    for speed in [1.0, 0.6] {
        let mut s = Stretcher::new(SR);
        let start = -30_000.0;
        let (l, r) = run(&mut s, &src, &blocks(200_000, 512, 2), |t| Some(Cue { position: start + t as f64 * speed, speed }));
        // the source starts at output t0 and ends at t1
        let t0 = (-start / speed) as usize;
        let t1 = ((SR as f64 - start) / speed) as usize;
        // Exact zeros once no analysis window (half of 4096 frames, plus at
        // most 512 frames of transient-lock offset) can reach the source,
        // and no synthesis window (half of 4096 output frames) can reach
        // the output position. At 1.0 the copy is exact to the sample.
        let margin = if speed == 1.0 { 1.0 } else { (2048.0 + 512.0) / speed + 2048.0 };
        let before = t0 - margin as usize;
        let after = t1 + margin as usize;
        let first = l.iter().position(|&v| v != 0.0).unwrap();
        assert!(first >= before, "speed {speed}: sound at {first}, before the source ({t0}, allowed from {before})");
        assert!(l[after..].iter().chain(&r[after..]).all(|&v| v == 0.0), "speed {speed}: sound after the source");
        let mid: f32 = l[t0 + 5000..t1 - 5000].iter().map(|v| v * v).sum();
        assert!(mid > 1.0, "speed {speed}: no sound inside the source");
    }
}

#[test]
fn stereo_relationships_are_preserved_exactly() {
    // R = -0.5 * L: side-heavy, anti-phase content
    let base = noise(SR as usize, 4);
    let pcm: Vec<i16> = base.as_chunks::<2>().0.iter().flat_map(|c| [c[0] & !1, -((c[0] & !1) / 2)]).collect();
    let src = Source::new(pcm, SR);
    let mut s = Stretcher::new(SR);
    let (l, r) = run(&mut s, &src, &blocks(60_000, 512, 3), |t| Some(Cue { position: t as f64 * 0.7, speed: 0.7 }));
    let energy: f32 = l.iter().map(|v| v * v).sum();
    let err: f32 = l.iter().zip(&r).map(|(a, b)| (b + 0.5 * a).powi(2)).sum();
    assert!(energy > 10.0);
    assert!(err / energy < 1e-9, "relative error {}", err / energy);
}

#[test]
fn pitch_is_preserved() {
    let src = Source::new(sine(3 * SR as usize, 440.0, 0.5), SR);
    for speed in [0.5, 0.7, 1.3] {
        let mut s = Stretcher::new(SR);
        let n = (2.0 * SR as f64 / speed) as usize;
        let (l, _) = run(&mut s, &src, &blocks(n, 512, 8), |t| Some(Cue { position: t as f64 * speed, speed }));
        // frequency from interpolated zero crossings over the steady middle
        let x = &l[n / 4..n * 3 / 4];
        let mut crossings = Vec::new();
        for i in 1..x.len() {
            if x[i - 1] < 0.0 && x[i] >= 0.0 {
                crossings.push(i as f64 - 1.0 + (-x[i - 1] / (x[i] - x[i - 1])) as f64);
            }
        }
        let f = (crossings.len() - 1) as f64 * SR as f64 / (crossings.last().unwrap() - crossings[0]);
        let cents = 1200.0 * (f / 440.0).log2();
        assert!(cents.abs() < 0.5, "speed {speed}: {f} Hz ({cents} cents)");
    }
}

#[test]
fn returning_to_speed_one_becomes_bit_exact_again() {
    let pcm = noise(8 * SR as usize, 6);
    let src = Source::new(pcm.clone(), SR);
    let mut s = Stretcher::new(SR);
    let switch = SR as usize;
    let pos = |t: usize| if t < switch { t as f64 * 0.7 } else { switch as f64 * 0.7 + (t - switch) as f64 };
    let total = 5 * SR as usize;
    let (l, _) = run(&mut s, &src, &blocks(total, 512, 4), |t| Some(Cue { position: pos(t), speed: if t < switch { 0.7 } else { 1.0 } }));
    // within the convergence timeout plus the crossfade, it is the copy again
    let from = switch + (2.6 * SR as f64) as usize + 4000;
    for (t, &x) in l.iter().enumerate().take(total).skip(from) {
        let i = pos(t).round() as usize;
        assert_eq!(x, pcm[2 * i] as f32 / 32768.0, "sample {t}");
    }
}

#[test]
fn never_panics_and_stays_finite() {
    let empty = Source::new(Vec::<i16>::new(), SR);
    let odd = Source::new(vec![1000i16; 7], SR);
    let small = Source::new(noise(5000, 7), SR);
    let mut s = Stretcher::new(SR);
    let (mut l, mut r) = (vec![0.0f32; 300], vec![0.0f32; 200]);
    let cues = [
        Some(Cue { position: f64::NAN, speed: 1.0 }),
        Some(Cue { position: 0.0, speed: f64::NAN }),
        Some(Cue { position: f64::INFINITY, speed: 0.5 }),
        Some(Cue { position: 1e300, speed: 0.5 }),
        Some(Cue { position: -1e300, speed: 2.0 }),
        Some(Cue { position: 100.0, speed: 0.0 }),
        Some(Cue { position: 100.0, speed: -3.0 }),
        Some(Cue { position: 100.0, speed: 1e9 }),
        Some(Cue { position: 4990.0, speed: 0.3 }),
        Some(Cue { position: -10.0, speed: 1.0 }),
        None,
    ];
    for src in [&empty, &odd, &small] {
        for c in cues {
            for _ in 0..30 {
                s.process(src, c, &mut l, &mut r);
                assert!(l.iter().chain(&r).all(|v| v.is_finite() && v.abs() <= 2.0));
            }
            s.process(src, c, &mut [], &mut []);
        }
    }
    // stopping fades out and goes idle
    for _ in 0..10 {
        s.process(&small, None, &mut l, &mut r);
    }
    assert!(s.is_idle());
    s.reset();
    assert!(s.is_idle());
}

#[test]
fn other_sample_rates_work() {
    for sr in [44_100u32, 96_000] {
        let src = Source::new(
            (0..sr as usize)
                .flat_map(|i| {
                    let v = ((2.0 * std::f64::consts::PI * 1000.0 * i as f64 / sr as f64).sin() * 16000.0) as i16;
                    [v, v]
                })
                .collect::<Vec<_>>(),
            sr,
        );
        let mut s = Stretcher::new(sr);
        let (l, _) = run(&mut s, &src, &blocks(sr as usize, 512, 1), |t| Some(Cue { position: t as f64 * 0.6, speed: 0.6 }));
        let mid = &l[sr as usize / 4..sr as usize * 3 / 4];
        let rms = (mid.iter().map(|v| v * v).sum::<f32>() / mid.len() as f32).sqrt();
        let want = 16000.0 / 32768.0 / 2f32.sqrt();
        assert!((rms / want - 1.0).abs() < 0.05, "{sr} Hz: rms {rms} want {want}");
    }
}
