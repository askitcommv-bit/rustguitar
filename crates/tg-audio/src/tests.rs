use super::*;
use std::io::Cursor;
use std::path::PathBuf;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[test]
fn md5_matches_rfc_1321() {
    let cases = [
        ("", "d41d8cd98f00b204e9800998ecf8427e"),
        ("abc", "900150983cd24fb0d6963f7d28e17f72"),
        ("message digest", "f96b697d7cb7938d525a2f31aaf161d0"),
        ("12345678901234567890123456789012345678901234567890123456789012345678901234567890", "57edf4a22be3c955ac49da2e2107b67a"),
    ];
    for (input, want) in cases {
        let mut m = md5::Md5::new();
        // feed in uneven pieces to exercise buffering
        for chunk in input.as_bytes().chunks(7) {
            m.update(chunk);
        }
        assert_eq!(hex(&m.finish()), want, "{input:?}");
    }
}

/// A test signal: two tones, silence in the middle, a loud transient.
fn signal(frames: usize, channels: usize) -> Vec<f32> {
    let mut v = Vec::with_capacity(frames * channels);
    for i in 0..frames {
        let t = i as f32 / 48_000.0;
        for c in 0..channels {
            let s = if (frames / 3..frames / 2).contains(&i) {
                0.0
            } else if i + 10 == frames {
                0.999
            } else {
                0.4 * (t * 440.0 * std::f32::consts::TAU).sin() + 0.2 * (t * (660.0 + 110.0 * c as f32) * std::f32::consts::TAU).sin()
            };
            v.push(s);
        }
    }
    v
}

fn write_all(container: Container, format: SampleFormat, channels: u16, samples: &[f32]) -> Vec<u8> {
    let mut cur = Cursor::new(Vec::new());
    {
        // a writer over a borrowed cursor: write into an owned one and take it back
        let mut w: Box<dyn AudioWriter + '_> = match container {
            Container::Wav => Box::new(WavWriter::new(&mut cur, format, 48_000, channels).unwrap()),
            Container::Flac => Box::new(FlacWriter::new(&mut cur, format, 48_000, channels).unwrap()),
        };
        // odd block sizes on purpose
        for chunk in samples.chunks(1000 * channels as usize + channels as usize) {
            w.write(chunk).unwrap();
        }
        w.finish().unwrap();
    }
    cur.into_inner()
}

#[test]
fn wav_headers_are_consistent() {
    for (format, bytes) in [(SampleFormat::Int16, 2), (SampleFormat::Int24, 3), (SampleFormat::Float32, 4)] {
        let frames = 4801;
        let data = write_all(Container::Wav, format, 2, &signal(frames, 2));
        let header = if format == SampleFormat::Float32 { 58 } else { 44 };
        let payload = frames * 2 * bytes;
        assert_eq!(data.len(), header + payload + payload % 2, "{format:?}");
        assert_eq!(&data[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize, data.len() - 8);
        assert_eq!(u32::from_le_bytes(data[header - 4..header].try_into().unwrap()) as usize, payload);
    }
}

#[test]
fn flac_silence_is_tiny() {
    // digital silence is not dithered, so it codes as constant subframes
    let silent = vec![0.0f32; 48_000 * 2 * 10];
    let data = write_all(Container::Flac, SampleFormat::Int16, 2, &silent);
    let wav = 48_000 * 2 * 2 * 10;
    assert!(data.len() < wav / 500, "10 s of silence: {} bytes", data.len());
}

fn ffmpeg() -> Option<PathBuf> {
    ["C:/ffmpeg/ffmpeg.exe", "ffmpeg"].iter().map(PathBuf::from).find(|p| std::process::Command::new(p).arg("-version").output().is_ok())
}

/// Decode with ffmpeg to raw PCM (s16le / s32le) and compare to the WAV
/// written from the same samples (same dither seed, so identical integers).
#[test]
fn flac_decodes_bit_exact_with_ffmpeg() {
    let Some(ff) = ffmpeg() else {
        eprintln!("ffmpeg not found: skipping");
        return;
    };
    let dir = std::env::temp_dir().join("tg-audio-test");
    std::fs::create_dir_all(&dir).unwrap();
    for (format, channels, frames) in [
        (SampleFormat::Int16, 2u16, 48_000 * 3 + 123),
        (SampleFormat::Int24, 2, 20_000),
        (SampleFormat::Int16, 1, 9_999),
        (SampleFormat::Int24, 1, 5),
    ] {
        let samples = signal(frames, channels as usize);
        let flac = write_all(Container::Flac, format, channels, &samples);
        let wav = write_all(Container::Wav, format, channels, &samples);
        let path = dir.join(format!("t{}_{}.flac", format.bits(), channels));
        std::fs::write(&path, &flac).unwrap();
        let fmt = if format == SampleFormat::Int16 { "s16le" } else { "s32le" };
        let out = std::process::Command::new(&ff).args(["-v", "error", "-i"]).arg(&path).args(["-f", fmt, "-"]).output().unwrap();
        assert!(out.status.success() && out.stderr.is_empty(), "ffmpeg: {}", String::from_utf8_lossy(&out.stderr));
        // the WAV's samples as i32
        let pcm = &wav[44..44 + frames * channels as usize * (format.bits() as usize / 8)];
        let want: Vec<i32> = match format {
            SampleFormat::Int16 => pcm.chunks(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as i32).collect(),
            _ => pcm.chunks(3).map(|b| i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8).collect(),
        };
        let got: Vec<i32> = match format {
            SampleFormat::Int16 => out.stdout.chunks(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as i32).collect(),
            _ => out.stdout.chunks(4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]) >> 8).collect(),
        };
        assert_eq!(got.len(), want.len(), "{format:?} {channels}ch length");
        assert!(got == want, "{format:?} {channels}ch: samples differ");
        // lossless and smaller than the WAV
        assert!(frames < 1000 || flac.len() < wav.len(), "{format:?} {channels}ch: flac {} vs wav {}", flac.len(), wav.len());
    }
}

#[test]
fn wav_reads_back_in_every_format() {
    let src = signal(4800, 2);
    for format in [SampleFormat::Int16, SampleFormat::Int24, SampleFormat::Float32] {
        let bytes = write_all(Container::Wav, format, 2, &src);
        let d = read::parse_wav(&bytes, 48_000).unwrap();
        assert_eq!(d.frames(), 4800, "{format:?}");
        // within 16-bit resolution of the source
        let worst = d.samples.iter().zip(&src).map(|(&a, &b)| (a as f32 / 32767.0 - b).abs()).fold(0.0f32, f32::max);
        assert!(worst < 2.0 / 32767.0 + 1e-6, "{format:?}: {worst}");
        assert_eq!(d.peaks.len(), 4800usize.div_ceil(read::PEAK_FRAMES));
    }
    // mono doubles to stereo; another rate is resampled
    let mut cur = Cursor::new(Vec::new());
    {
        let mut w: Box<dyn AudioWriter + '_> = Box::new(WavWriter::new(&mut cur, SampleFormat::Int16, 44_100, 1).unwrap());
        w.write(&signal(4410, 1)).unwrap();
        w.finish().unwrap();
    }
    let d = read::parse_wav(&cur.into_inner(), 48_000).unwrap();
    assert!((d.frames() as i64 - 4800).abs() <= 1, "{}", d.frames());
    assert!(d.samples.chunks(2).all(|c| c[0] == c[1]));
    assert!(read::parse_wav(b"RIFF....WAVEjunk", 48_000).is_err());
}

#[test]
fn ffmpeg_decodes_other_formats() {
    let Some(ff) = ffmpeg() else {
        eprintln!("ffmpeg not found: skipping");
        return;
    };
    let dir = std::env::temp_dir().join("tg-audio-test");
    std::fs::create_dir_all(&dir).unwrap();
    let wav = dir.join("src.wav");
    std::fs::write(&wav, write_all(Container::Wav, SampleFormat::Int16, 2, &signal(48_000, 2))).unwrap();
    let mp3 = dir.join("src.mp3");
    read::encode_ffmpeg(&ff, &wav, &mp3, &["-c:a", "libmp3lame", "-b:a", "192k"]).unwrap();
    let d = read::read(&mp3, 44_100, Some(&ff)).unwrap();
    // one second, give or take the encoder's padding
    assert!((d.seconds() - 1.0).abs() < 0.08, "{}", d.seconds());
    assert!(d.peaks.iter().any(|p| p.1 > 8000), "audible");
    assert!(read::read(&mp3, 44_100, None).is_err(), "MP3 needs FFmpeg");
}
