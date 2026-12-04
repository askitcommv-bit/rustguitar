//! `Stretcher::process` must never allocate (it runs in the audio callback).
//! A counting global allocator watches a whole practice session: start,
//! speed changes, seeks, loop wraps, return to 1.0, pause/resume, source
//! swap, odd block sizes.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tg_stretch::{Cue, Source, Stretcher};

struct Counting;
static WATCH: AtomicBool = AtomicBool::new(false);
static COUNT: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if WATCH.load(Ordering::Relaxed) {
            COUNT.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if WATCH.load(Ordering::Relaxed) {
            COUNT.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if WATCH.load(Ordering::Relaxed) {
            COUNT.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static A: Counting = Counting;

#[test]
fn process_never_allocates() {
    let sr = 48_000;
    let mk = |f: f64| -> Vec<i16> {
        (0..2 * sr as usize)
            .flat_map(|i| {
                let t = i as f64 / sr as f64;
                let click = if i % 12_000 < 40 { 0.6 } else { 0.0 };
                let v = (((2.0 * std::f64::consts::PI * f * t).sin() * 0.3 + click) * 32767.0) as i16;
                [v, v / 2]
            })
            .collect()
    };
    let a = Source::new(mk(220.0), sr);
    let b = Source::new(mk(330.0), sr);
    let mut s = Stretcher::new(sr);
    let mut l = vec![0.0f32; 5000];
    let mut r = vec![0.0f32; 5000];

    WATCH.store(true, Ordering::SeqCst);
    let mut pos = 0.0;
    let sizes = [256usize, 1, 480, 4096, 17, 1024, 64];
    for i in 0..1500 {
        let n = sizes[i % sizes.len()];
        let speed = match i {
            0..=299 => 0.7,
            300..=599 => 1.0,
            600..=899 => 0.5,
            _ => 1.3,
        };
        if i % 97 == 96 {
            pos = (pos * 3.7 + 9_999.0) % 80_000.0; // seek / loop wrap
        }
        let cue = if (700..720).contains(&i) { None } else { Some(Cue { position: pos, speed }) };
        let src = if i > 1200 { &b } else { &a };
        s.process(src, cue, &mut l[..n], &mut r[..n]);
        if cue.is_some() {
            pos += n as f64 * speed;
        }
    }
    s.reset();
    s.process(&a, None, &mut l[..256], &mut r[..256]);
    WATCH.store(false, Ordering::SeqCst);
    assert_eq!(COUNT.load(Ordering::SeqCst), 0, "process allocated");
}
