//! The live `Tuner` handle: status reporting and start/stop behaviour.

use std::time::{Duration, Instant};
use tg_tuner::{Input, Settings, Status, Tuner, TunerError};

fn wait_for(tuner: &mut Tuner, timeout: Duration, done: impl Fn(&Status) -> bool) -> Status {
    let until = Instant::now() + timeout;
    loop {
        tuner.poll();
        if done(tuner.status()) || Instant::now() > until {
            return tuner.status().clone();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn missing_device_is_reported_as_a_value_and_start_never_blocks() {
    let t0 = Instant::now();
    let mut tuner = Tuner::start(Input::Device("no such input device 1234".into()), Settings::default());
    let start_cost = t0.elapsed();
    assert_eq!(tuner.status(), &Status::Opening);
    assert!(start_cost < Duration::from_millis(20), "start blocked for {start_cost:?}");
    let status = wait_for(&mut tuner, Duration::from_secs(5), |s| matches!(s, Status::Error(_)));
    match status {
        Status::Error(TunerError::DeviceNotFound(name)) => assert_eq!(name, "no such input device 1234"),
        // A machine without any audio input (CI) reports that instead.
        Status::Error(TunerError::NoInputDevice | TunerError::AccessDenied) => {}
        other => panic!("unexpected status {other:?}"),
    }
    let e = TunerError::DeviceNotFound("X".into());
    assert!(e.to_string().contains("\"X\""));
    // the Windows Settings pages exist only on Windows
    let expected = if cfg!(windows) { Some("ms-settings:privacy-microphone") } else { None };
    assert_eq!(TunerError::AccessDenied.settings_uri(), expected);
    let t0 = Instant::now();
    drop(tuner);
    assert!(t0.elapsed() < Duration::from_millis(5), "drop blocked");
}

/// Opens the real default input 20 times in quick succession, as a user
/// toggling the tuner window would. Ignored by default because it uses the
/// microphone: `cargo test -p tg-tuner --test tuner -- --ignored --nocapture`.
#[test]
#[ignore]
fn start_stop_many_times_on_the_default_input() {
    let mut worst_open = Duration::ZERO;
    for i in 0..20 {
        let t0 = Instant::now();
        let mut tuner = Tuner::start(Input::Default, Settings::default());
        let status = wait_for(&mut tuner, Duration::from_secs(5), |s| !matches!(s, Status::Opening));
        let open = t0.elapsed();
        worst_open = worst_open.max(open);
        assert!(matches!(status, Status::Listening | Status::Error(_)), "round {i}: {status:?}");
        if status == Status::Listening {
            // Let a few readings arrive.
            let first = tuner.reading().seq;
            std::thread::sleep(Duration::from_millis(100));
            let r = *tuner.poll();
            assert!(r.seq > first, "round {i}: no readings");
        }
        drop(tuner);
    }
    println!("20 open/close cycles, slowest open-to-listening {worst_open:?}");
}
