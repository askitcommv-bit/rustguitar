//! Record what the default output device plays (WASAPI loopback) into a
//! 32-bit float WAV, for checking playback end to end:
//! `cargo run --release -p tg-player --example loopback_record -- out.wav seconds`

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::{Arc, Mutex};
use tg_audio::{AudioWriter, SampleFormat, WavWriter};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let out = a.get(1).expect("out.wav").clone();
    let secs: f64 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(10.0);
    let host = cpal::default_host();
    let dev = host.default_output_device().expect("output device");
    let cfg = dev.default_output_config().expect("config");
    let (rate, ch) = (cfg.sample_rate(), cfg.channels() as usize);
    println!("recording {:?} at {rate} Hz, {ch} ch, f32: {:?}", dev.description().map(|d| d.name().to_string()), cfg.sample_format());
    let buf = Arc::new(Mutex::new(Vec::<f32>::new()));
    let b = buf.clone();
    let stream = dev
        .build_input_stream(
            cfg.config(),
            move |data: &[f32], _: &cpal::InputCallbackInfo| {
                let mut v = b.lock().unwrap();
                for f in data.chunks(ch) {
                    v.push(f[0]);
                    v.push(*f.get(1).unwrap_or(&f[0]));
                }
            },
            |e| eprintln!("stream error: {e}"),
            None,
        )
        .expect("loopback stream");
    stream.play().unwrap();
    std::thread::sleep(std::time::Duration::from_secs_f64(secs));
    drop(stream);
    let samples = buf.lock().unwrap().clone();
    let mut w = WavWriter::new(std::fs::File::create(&out).unwrap(), SampleFormat::Float32, rate, 2).unwrap();
    w.write(&samples).unwrap();
    Box::new(w).finish().unwrap();
    println!("wrote {} s to {out}", samples.len() / 2 / rate as usize);
}
