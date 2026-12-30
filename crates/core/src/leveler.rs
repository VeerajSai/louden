//! Loudness leveler (BS.1770 K-weighted). Slow gain follows a gated long-term loudness; two caps (fast and
//! medium one-pole loudness, both read ahead of the delayed audio) cut quickly on loud onsets.
//!
//! Fix for "loud event -> pause -> quiet dialogue starts turned down": loud 100 ms blocks are held back for
//! `short_event_s` before they may enter the long-term loudness, so a short event never moves it; a cut caused
//! by a short event is undone quickly afterwards (back to the gain from before the event, never higher), even
//! during the pause. Otherwise the gain is frozen while the input is gated (silence or pauses).

use crate::biquad::{Coef, prewarp};
#[cfg(not(test))] // std has these as methods
use crate::math::Math;
use crate::params::finite;
use crate::ring::Delay;
use crate::simd::{A8, Simd};

const SUB: usize = 48; // 1 ms at 48 kHz: control rate for the caps and the gain
const BLOCK_SUBS: usize = 100; // 100 ms loudness blocks
const PENDING: usize = 64; // >= short_event_s / 0.1 s
const QUIET_BLOCKS: usize = 30; // 3 s far below the program level is a quiet scene, not a pause
const FRESH_BLOCKS: usize = 30;
const FRESH_QUIET_BLOCKS: usize = 10;
const FRESH_DROP: f32 = -8.0;
const CATCH_UP: f32 = 4.0; // times the normal rise, until the gain is right for the first time after a (re)start

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub target: f32,
    pub max_boost: f32,
    pub max_cut: f32,
    pub rise_db_s: f32,
    pub fall_ms: f32,
    pub window_s: f32,
    pub abs_gate: f32,
    pub rel_gate: f32,
    pub fast_headroom: f32,
    pub fast_ms: f32,
    pub mid_headroom: f32,
    pub mid_ms: f32,
    pub event_db: f32,
    pub jump_db: f32,
    pub short_event_s: f32,
    pub recover_s: f32,
    pub hold_ms: f32,
}

/// K-weighting, both channels.
struct K {
    c: [Coef; 2],
    s: [[A8; 2]; 2],
}

impl K {
    fn new(fs: f32) -> Self {
        // BS.1770 pre-filter (high shelf +4 dB at 1682 Hz) and RLB high-pass (38 Hz), designed for any rate
        let shelf = {
            let (f0, g, q) = (1_681.974_5, 3.999_843_9, 0.707_175_25);
            let k = 1.0 / prewarp(f0, fs);
            let (vh, vb) = (10f32.powf(g / 20.0), 10f32.powf(g / 20.0).powf(0.499_666_8));
            let a0 = 1.0 + k / q + k * k;
            Coef { b0: (vh + vb * k / q + k * k) / a0, b1: 2.0 * (k * k - vh) / a0, b2: (vh - vb * k / q + k * k) / a0, a1: 2.0 * (k * k - 1.0) / a0, a2: (1.0 - k / q + k * k) / a0 }
        };
        let hp = {
            let (f0, q) = (38.135_47, 0.500_327_04);
            let k = 1.0 / prewarp(f0, fs);
            let a0 = 1.0 + k / q + k * k;
            Coef { b0: 1.0, b1: -2.0, b2: 1.0, a1: 2.0 * (k * k - 1.0) / a0, a2: (1.0 - k / q + k * k) / a0 }
        };
        K { c: [shelf, hp], s: [[A8::default(); 2]; 2] }
    }

    /// Sum of the weighted squares of a block, added to `acc`.
    #[inline(always)]
    fn power<V: Simd>(&mut self, l: &[f32], r: &[f32], mut acc: f32) -> f32 {
        let c = self.c.map(|c| [c.b0, c.b1, c.b2, c.a1, c.a2].map(V::splat));
        let mut s = self.s.map(|s| s.map(|s| V::load(&s.0)));
        for (&l, &r) in l.iter().zip(r) {
            let mut x = V::pair(l, r);
            for ([b0, b1, b2, a1, a2], [s1, s2]) in c.iter().zip(&mut s) {
                let y = b0.fma(x, *s1);
                *s1 = a1.fnma(y, b1.fma(x, *s2));
                *s2 = a2.fnma(y, b2.mul(x));
                x = y;
            }
            let mut p = [0f32; 8];
            x.mul(x).store(&mut p);
            acc += p[0] + p[4];
        }
        for (a, s) in self.s.as_flattened_mut().iter_mut().zip(s.as_flattened()) {
            s.store(&mut a.0);
        }
        acc
    }
}

fn lufs(p: f32) -> f32 {
    -0.691 + 10.0 * (p + 1e-12).log10()
}

pub struct Leveler {
    fs: f32,
    set: Settings,
    k: K,
    acc: f32,
    n_acc: usize,
    fast_p: f32,
    a_fast: f32,
    mid_p: f32,
    a_mid: f32,
    mom: [f32; 4], // last four 100 ms block powers -> 400 ms momentary
    mom_i: usize,
    blk_p: f32,
    n_sub: usize,
    long_p: f32,
    long_init: bool,
    pend: [f32; PENDING],
    pend_n: usize,
    event_blocks: usize,
    quiet_blocks: usize,
    fresh: usize, // blocks left of the first seconds after a (re)start
    catch_up: bool,
    event: bool,
    g_before: f32,
    recover: bool,
    hold: f32,
    gated: bool,
    g: f32,
    g_lin: f32,
    step: f32,
    delay: Delay<SUB, 2>,
    la: usize,
}

impl Leveler {
    pub fn new(fs: f32, lookahead_ms: f32, set: &Settings) -> Self {
        let la = (lookahead_ms * fs / 1000.0).round() as usize;
        let mut l = Leveler {
            fs,
            set: *set,
            k: K::new(fs),
            acc: 0.0,
            n_acc: 0,
            fast_p: 0.0,
            a_fast: 0.0,
            mid_p: 0.0,
            a_mid: 0.0,
            mom: [0.0; 4],
            mom_i: 0,
            blk_p: 0.0,
            n_sub: 0,
            long_p: 0.0,
            long_init: false,
            pend: [0.0; PENDING],
            pend_n: 0,
            event_blocks: 0,
            quiet_blocks: 0,
            fresh: FRESH_BLOCKS,
            catch_up: true,
            event: false,
            g_before: 0.0,
            recover: false,
            hold: 0.0,
            gated: true,
            g: 0.0,
            g_lin: 1.0,
            step: 1.0,
            delay: Delay::new(la, 0.0),
            la,
        };
        l.configure(set);
        l
    }

    pub fn latency(&self) -> usize {
        self.la
    }

    /// Learned loudness and gain, to carry on after a restart. A dip after a short loud event is not part of it.
    pub fn memory(&self) -> Option<[f32; 2]> {
        let short = self.event_blocks as f32 * 0.1 <= self.set.short_event_s;
        let g = if self.recover || (self.event && short) { self.g.max(self.g_before) } else { self.g };
        self.long_init.then_some([self.long_p, g])
    }

    pub fn recall(&mut self, [long_p, g]: [f32; 2]) {
        (self.long_p, self.long_init) = (long_p, true);
        (self.g, self.g_lin, self.step) = (g, 10f32.powf(g / 20.0), 0.0);
    }

    /// Current gain in dB.
    pub fn gain_db(&self) -> f32 {
        self.g
    }

    pub fn gated(&self) -> bool {
        self.gated
    }

    pub fn configure(&mut self, s: &Settings) {
        self.set = *s;
        let dt = SUB as f32 / self.fs;
        self.a_fast = 1.0 - (-dt / (s.fast_ms.max(1.0) / 1000.0)).exp();
        self.a_mid = 1.0 - (-dt / (s.mid_ms.max(1.0) / 1000.0)).exp();
    }

    fn admit(&mut self, p: f32) {
        // exponential average in the power domain with time constant window_s, per 100 ms block
        if !self.long_init {
            (self.long_p, self.long_init) = (p, true);
            return;
        }
        let a = 1.0 - (-0.1 / self.set.window_s.max(0.1)).exp();
        self.long_p += a * (p - self.long_p);
    }

    fn end_block(&mut self) {
        let s = self.set;
        let p = self.blk_p / BLOCK_SUBS as f32;
        self.blk_p = 0.0;
        self.mom[self.mom_i] = p;
        self.mom_i = (self.mom_i + 1) & 3;
        let m = lufs(self.mom.iter().sum::<f32>() * 0.25);
        let long = if self.long_init { lufs(self.long_p) } else { m };
        let silent = m < s.abs_gate;
        self.gated = silent || (self.long_init && m < long + s.rel_gate);
        // without this, a scene more than rel_gate below the last loud one would stay gated, and unboosted, forever;
        // after a restart (a skip, another video) a quieter scene is taken over sooner
        let (drop, blocks) = if self.fresh > 0 { (FRESH_DROP, FRESH_QUIET_BLOCKS) } else { (s.rel_gate, QUIET_BLOCKS) };
        self.quiet_blocks = if !silent && self.long_init && m < long + drop { self.quiet_blocks + 1 } else { 0 };
        if !silent {
            self.fresh = self.fresh.saturating_sub(1);
        }
        if self.quiet_blocks >= blocks {
            self.long_p = self.mom.iter().sum::<f32>() * 0.25;
            self.quiet_blocks = 0;
            self.gated = false;
            self.catch_up = true; // the scene did change, so get to the right level quickly
        }
        if self.gated {
            if self.event {
                self.end_event();
            }
            return;
        }
        let loud = self.long_init && lufs(p) > long + s.event_db;
        if loud {
            self.event_blocks += 1;
            if !self.event {
                (self.event, self.g_before) = (true, self.g);
            }
            if self.event_blocks as f32 * 0.1 > s.short_event_s {
                // sustained: the program level has changed, so the long-term loudness jumps to the event's level
                if self.pend_n > 0 {
                    let mean = (self.pend[..self.pend_n].iter().sum::<f32>() + p) / (self.pend_n + 1) as f32;
                    self.long_p = mean;
                    self.pend_n = 0;
                } else {
                    self.admit(p);
                }
            } else if self.pend_n < PENDING {
                self.pend[self.pend_n] = p;
                self.pend_n += 1;
            }
        } else {
            if self.event {
                self.end_event();
            }
            self.admit(p);
        }
    }

    fn end_event(&mut self) {
        let short = self.event_blocks as f32 * 0.1 <= self.set.short_event_s;
        if short {
            self.recover = self.g < self.g_before;
        }
        self.pend_n = 0;
        self.event = false;
        self.event_blocks = 0;
    }

    fn control(&mut self) {
        let s = self.set;
        let dt = SUB as f32 / self.fs;
        let p = self.acc / self.n_acc.max(1) as f32;
        (self.acc, self.n_acc) = (0.0, 0);
        self.fast_p += self.a_fast * (p - self.fast_p);
        self.mid_p += self.a_mid * (p - self.mid_p);
        self.blk_p += p;
        self.n_sub += 1;
        if self.n_sub == BLOCK_SUBS {
            self.n_sub = 0;
            self.end_block();
        }
        let slow = if self.long_init { s.target - lufs(self.long_p) } else { 0.0 };
        let mut want = slow.clamp(-s.max_cut, s.max_boost);
        let cap_fast = s.target + s.fast_headroom - lufs(self.fast_p);
        // content far above the program level (a loud event) gets less headroom, shrinking smoothly to none
        let l_mid = lufs(self.mid_p);
        let over = if self.long_init { (l_mid - (lufs(self.long_p) + s.jump_db)).clamp(0.0, s.mid_headroom) } else { 0.0 };
        let cap_mid = s.target + s.mid_headroom - over - l_mid;
        want = want.min(cap_fast).min(cap_mid);

        let old = self.g;
        if want < self.g {
            let a = 1.0 - (-dt / (s.fall_ms.max(1.0) / 1000.0)).exp();
            self.g += a * (want - self.g);
            self.hold = s.hold_ms / 1000.0;
            if !self.event && want < old - 1.0 {
                (self.event, self.g_before) = (true, old.max(self.g_before.min(old)));
            }
        } else if self.hold > 0.0 {
            self.hold -= dt;
        } else if self.recover {
            let top = self.g_before.min(want);
            let rate = ((self.g_before - self.g) / s.recover_s.max(0.05)).max(s.rise_db_s);
            self.g = (self.g + rate * dt).min(top);
            if self.g >= top - 0.01 {
                self.recover = false;
            }
        } else if !self.gated {
            let rise = if self.catch_up { CATCH_UP * s.rise_db_s } else { s.rise_db_s };
            self.g = (self.g + rise * dt).min(want);
            self.catch_up &= self.fresh > 0 || self.g < want;
        }
        // linear ramp across the next control period
        let target = 10f32.powf(self.g / 20.0);
        self.step = (target - self.g_lin) / SUB as f32;
    }

    #[inline(always)]
    pub fn run<V: Simd>(&mut self, inl: &[f32], inr: &[f32], outl: &mut [f32], outr: &mut [f32], amount: f32, bypass: bool) {
        let len = inl.len().min(inr.len()).min(outl.len()).min(outr.len());
        let mut at = 0;
        while at < len {
            let n = (SUB - self.n_acc).min(len - at);
            let mut x = [[0f32; SUB]; 2];
            for (x, inp) in x.iter_mut().zip([inl, inr]) {
                for (x, &v) in x.iter_mut().zip(&inp[at..at + n]) {
                    *x = finite(v);
                }
            }
            let (l, r) = (&x[0][..n], &x[1][..n]);
            self.acc = self.k.power::<V>(l, r, self.acc);
            self.n_acc += n;
            let mut g = [0f32; SUB];
            let full = self.n_acc == SUB;
            // the control period ends with its last frame already on the new ramp
            for g in &mut g[..n - full as usize] {
                self.g_lin += self.step;
                *g = self.g_lin;
            }
            if full {
                self.control();
                self.g_lin += self.step;
                g[n - 1] = self.g_lin;
            }
            if bypass {
                g = [1.0; SUB];
            } else if amount < 1.0 {
                g = g.map(|g| g.powf(amount));
            }
            let p = self.delay.advance(n);
            self.delay.put(0, p, &x[0]);
            self.delay.put(1, p, &x[1]);
            for (c, out) in [&mut *outl, &mut *outr].into_iter().enumerate() {
                for ((y, x), g) in out[at..at + n].iter_mut().zip(self.delay.at::<SUB>(c, p - self.la)).zip(&g) {
                    *y = x * g;
                }
            }
            at += n;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simd::Plain;

    impl Leveler {
        fn tick(&mut self, [l, r]: [f32; 2], amount: f32, bypass: bool) -> [f32; 2] {
            let (mut a, mut b) = ([0.0], [0.0]);
            self.run::<Plain>(&[l], &[r], &mut a, &mut b, amount, bypass);
            [a[0], b[0]]
        }
    }

    pub fn defaults() -> Settings {
        Settings {
            target: -20.0,
            max_boost: 9.0,
            max_cut: 20.0,
            rise_db_s: 2.0,
            fall_ms: 5.0,
            window_s: 3.0,
            abs_gate: -50.0,
            rel_gate: -20.0,
            fast_headroom: 10.0,
            fast_ms: 10.0,
            mid_headroom: 4.0,
            mid_ms: 100.0,
            event_db: 6.0,
            jump_db: 14.0,
            short_event_s: 2.0,
            recover_s: 0.75,
            hold_ms: 200.0,
        }
    }

    #[test]
    fn k_weighting_matches_bs1770_at_48k() {
        let k = K::new(48000.0);
        let r = [1.535_124_9, -2.691_696_2, 1.198_392_8, -1.690_659_3, 0.732_480_8];
        let c = k.c[0];
        for (a, b) in [c.b0, c.b1, c.b2, c.a1, c.a2].iter().zip(r) {
            assert!((a - b).abs() < 1e-4, "{a} vs {b}");
        }
        assert!((k.c[1].a1 + 1.990_047_5).abs() < 1e-5 && (k.c[1].a2 - 0.990_072_25).abs() < 1e-5);
    }

    #[test]
    fn quiet_scene_after_a_loud_one_is_lifted() {
        let mut l = Leveler::new(48000.0, 5.0, &defaults());
        let w = 2.0 * core::f32::consts::PI * 1000.0 / 48000.0;
        for (amp, secs) in [(0.5, 10), (0.01, 15)] {
            for i in 0..48000 * secs {
                let v = amp * (w * i as f32).sin();
                l.tick([v, v], 1.0, false);
            }
        }
        assert!((l.gain_db() - 9.0).abs() < 0.1, "gain {}", l.gain_db());
    }

    #[test]
    fn a_quieter_scene_is_right_within_seconds() {
        let mut l = Leveler::new(48000.0, 5.0, &defaults());
        let mut seed = 1u32;
        let mut play = |amp: f32, secs: usize| {
            for _ in 0..48000 * secs {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let v = amp * (seed as i32 as f32 / 2147483648.0);
                l.tick([v, v], 1.0, false);
            }
            l.gain_db()
        };
        play(0.3, 12);
        let after_7s = play(0.3 * 0.056_234, 7); // 25 dB quieter
        let last = play(0.3 * 0.056_234, 20);
        assert!((after_7s - last).abs() < 3.0, "{after_7s} vs {last}");
    }

    #[test]
    fn a_restart_keeps_the_gain() {
        let new = || Leveler::new(48000.0, 5.0, &defaults());
        let play = |l: &mut Leveler, amp: f32, n: usize| {
            for i in 0..n {
                let v = amp * (2.0 * core::f32::consts::PI * 1000.0 / 48000.0 * i as f32).sin();
                l.tick([v, v], 1.0, false);
            }
        };
        assert!(new().memory().is_none());
        for burst in [0, 2400] {
            let (mut a, mut b) = (new(), new());
            play(&mut a, 0.03, 48000 * 10);
            let g = a.gain_db();
            assert!(g > 5.0);
            play(&mut a, 0.9, burst); // also right after a short bang
            b.recall(a.memory().unwrap());
            for _ in 0..10 {
                play(&mut b, 0.03, 4800);
                assert!((b.gain_db() - g).abs() < 0.3, "{} {}", b.gain_db(), g);
            }
        }
    }

    #[test]
    fn silence_gets_no_gain_and_steady_tone_converges_to_target() {
        let mut l = Leveler::new(48000.0, 5.0, &defaults());
        for _ in 0..48000 * 5 {
            assert_eq!(l.tick([0.0, 0.0], 1.0, false), [0.0, 0.0]);
        }
        assert_eq!(l.gain_db(), 0.0);
        // 1 kHz sine, peak 0.05 on both channels: -0.691 + 10 log10(2 * 0.05^2 / 2) + 0.69 (K at 1 kHz) = -26 LUFS
        let w = 2.0 * core::f32::consts::PI * 1000.0 / 48000.0;
        for i in 0..48000 * 20 {
            let v = 0.05 * (w * i as f32).sin();
            l.tick([v, v], 1.0, false);
        }
        assert!((l.gain_db() - 6.0).abs() < 0.3, "gain {}", l.gain_db());
    }
}
