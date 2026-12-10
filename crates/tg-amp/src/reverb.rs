//! Compact stereo Schroeder/Freeverb-style reverb with pre-allocated delay lines.

struct Comb {
    buf: Vec<f32>,
    idx: usize,
    filter: f32,
    feedback: f32,
    damp: f32,
}

impl Comb {
    fn new(len: usize, feedback: f32, damp: f32) -> Self {
        Comb { buf: vec![0.0; len.max(1)], idx: 0, filter: 0.0, feedback, damp }
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let out = self.buf[self.idx];
        self.filter = out * (1.0 - self.damp) + self.filter * self.damp;
        self.buf[self.idx] = input + self.filter * self.feedback;
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        out
    }

    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.idx = 0;
        self.filter = 0.0;
    }
}

struct Allpass {
    buf: Vec<f32>,
    idx: usize,
}

impl Allpass {
    fn new(len: usize) -> Self {
        Allpass { buf: vec![0.0; len.max(1)], idx: 0 }
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let delayed = self.buf[self.idx];
        let out = -input + delayed;
        self.buf[self.idx] = input + delayed * 0.5;
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        out
    }

    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.idx = 0;
    }
}

pub struct StereoReverb {
    combs_l: [Comb; 4],
    combs_r: [Comb; 4],
    ap_l: [Allpass; 2],
    ap_r: [Allpass; 2],
}

impl StereoReverb {
    pub fn new(sample_rate: u32) -> Self {
        let scale = (sample_rate as f32 / 44_100.0).clamp(0.5, 4.0);
        let s = |n: usize| ((n as f32 * scale).round() as usize).max(16);
        let fb = 0.78;
        let damp = 0.35;
        StereoReverb {
            combs_l: [
                Comb::new(s(1116), fb, damp),
                Comb::new(s(1188), fb, damp),
                Comb::new(s(1277), fb, damp),
                Comb::new(s(1356), fb, damp),
            ],
            combs_r: [
                Comb::new(s(1139), fb, damp),
                Comb::new(s(1211), fb, damp),
                Comb::new(s(1300), fb, damp),
                Comb::new(s(1379), fb, damp),
            ],
            ap_l: [Allpass::new(s(556)), Allpass::new(s(441))],
            ap_r: [Allpass::new(s(579)), Allpass::new(s(464))],
        }
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32, mix: f32) -> (f32, f32) {
        let mono = (l + r) * 0.15;
        let mut wl = 0.0;
        let mut wr = 0.0;
        for c in &mut self.combs_l {
            wl += c.process(mono);
        }
        for c in &mut self.combs_r {
            wr += c.process(mono);
        }
        for ap in &mut self.ap_l {
            wl = ap.process(wl);
        }
        for ap in &mut self.ap_r {
            wr = ap.process(wr);
        }
        let dry = 1.0 - mix * 0.35;
        (l * dry + wl * mix, r * dry + wr * mix)
    }

    pub fn reset(&mut self) {
        for c in self.combs_l.iter_mut().chain(self.combs_r.iter_mut()) {
            c.reset();
        }
        for ap in self.ap_l.iter_mut().chain(self.ap_r.iter_mut()) {
            ap.reset();
        }
    }
}
