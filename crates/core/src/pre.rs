//! The stages before the volume slider: the auto volume.

use crate::leveler::{Leveler, Settings};
use crate::mxcsr::FtzGuard;
use crate::params::{Spec, defaults, port, toggle};
#[cfg(target_arch = "x86_64")]
use crate::simd::Avx;
use crate::simd::Plain;

pub const LOOKAHEAD_MS: f32 = 5.0;

pub const PORTS: [Spec; 19] = [
    toggle("lev_bypass", 0.0),
    port("lev_amount", 0.0, 1.0, 1.0),
    port("lev_target_db", -40.0, 0.0, -14.0),
    port("lev_max_boost_db", 0.0, 18.0, 12.0),
    port("lev_max_cut_db", 0.0, 40.0, 20.0),
    port("lev_rise_db_s", 0.1, 20.0, 2.0),
    port("lev_fall_ms", 1.0, 1000.0, 5.0),
    port("lev_window_s", 0.4, 10.0, 3.0),
    port("lev_abs_gate_db", -80.0, -20.0, -50.0),
    port("lev_rel_gate_db", -40.0, 0.0, -20.0),
    port("lev_fast_headroom_db", 0.0, 30.0, 10.0),
    port("lev_mid_headroom_db", 0.0, 20.0, 4.0),
    port("lev_event_db", 0.0, 30.0, 6.0),
    port("lev_short_event_s", 0.2, 6.0, 2.0),
    port("lev_recover_s", 0.05, 5.0, 0.75),
    port("lev_hold_ms", 0.0, 2000.0, 200.0),
    port("lev_fast_ms", 1.0, 1000.0, 10.0),
    port("lev_mid_ms", 10.0, 2000.0, 100.0),
    port("lev_jump_db", 0.0, 40.0, 14.0),
];

fn settings(p: &[f32; PORTS.len()]) -> Settings {
    Settings {
        target: p[2],
        max_boost: p[3],
        max_cut: p[4],
        rise_db_s: p[5],
        fall_ms: p[6],
        window_s: p[7],
        abs_gate: p[8],
        rel_gate: p[9],
        fast_headroom: p[10],
        mid_headroom: p[11],
        event_db: p[12],
        short_event_s: p[13],
        recover_s: p[14],
        hold_ms: p[15],
        fast_ms: p[16],
        mid_ms: p[17],
        jump_db: p[18],
    }
}

pub struct Pre {
    pub params: [f32; PORTS.len()],
    seen: [f32; PORTS.len()],
    lev: Leveler,
    avx: bool,
}

impl Pre {
    pub fn new(fs: f32) -> Self {
        let params = defaults(&PORTS);
        Pre { params, seen: params, lev: Leveler::new(fs, LOOKAHEAD_MS, &settings(&params)), avx: crate::use_avx() }
    }

    pub fn memory(&self) -> Option<[f32; 2]> {
        self.lev.memory()
    }

    pub fn recall(&mut self, m: [f32; 2]) {
        self.lev.recall(m)
    }

    pub fn latency(&self) -> usize {
        self.lev.latency()
    }

    pub fn gain_db(&self) -> f32 {
        self.lev.gain_db()
    }

    pub fn gated(&self) -> bool {
        self.lev.gated()
    }

    pub fn process(&mut self, inl: &[f32], inr: &[f32], outl: &mut [f32], outr: &mut [f32]) {
        let _ftz = FtzGuard::new();
        if self.params != self.seen {
            self.seen = self.params;
            self.lev.configure(&settings(&self.params));
        }
        #[cfg(target_arch = "x86_64")]
        if self.avx {
            // SAFETY: use_avx() checked the CPU.
            return unsafe { self.run_avx(inl, inr, outl, outr) };
        }
        let (bypass, amount) = self.mode();
        self.lev.run::<Plain>(inl, inr, outl, outr, amount, bypass)
    }

    fn mode(&self) -> (bool, f32) {
        (self.params[0] >= 0.5, self.params[1].clamp(0.0, 1.0))
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    fn run_avx(&mut self, inl: &[f32], inr: &[f32], outl: &mut [f32], outr: &mut [f32]) {
        let (bypass, amount) = self.mode();
        self.lev.run::<Avx>(inl, inr, outl, outr, amount, bypass)
    }
}
