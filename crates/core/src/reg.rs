//! 8-band limiter that reproduces the LSP multiband compressor in "modern" mode:
//! per-band peak sidechains through Linkwitz-Riley 8th-order band filters on the mid signal, a downward
//! compressor curve with a soft knee, and gains applied through a cascade of dynamic Butterworth shelf and
//! ladder filters. Gains and coefficients update every BLOCK samples instead of every sample.
//!
//! The 56 shelf sections run as a wavefront: each vector holds 4 consecutive sections of both channels, lane j
//! working on a sample j steps older, so one vector biquad advances 4 sections at once. This adds WAVE samples of
//! delay (the same pipelining LSP uses), reported in `latency`.

use crate::biquad::{BW4_COS, Coef, highpass, lowpass, prewarp};
#[cfg(not(test))] // std has these as methods
use crate::math::Math;
use crate::ring::Delay;
use crate::simd::{A8, Plain, Simd};

pub const BANDS: usize = 8;
pub const BLOCK: usize = 16;
const SEC_COS: [f32; 4] = [BW4_COS[0], BW4_COS[0], BW4_COS[1], BW4_COS[1]];
const VEC: usize = 14; // per split: low shelf of the band below it, high shelf of the band above it
const WAVE: usize = 4 * VEC;
const SETTLE_S: f32 = 0.2; // a shelf back at unity gain has rung out after this (100 Hz: below -300 dB)

/// Band whose gain vector v applies.
fn band(v: usize) -> usize {
    v.div_ceil(2)
}

/// One shelf vector: transposed direct form II; y, the last output, is the next input one section further.
#[derive(Clone, Copy, Default)]
struct Shelf {
    b0: A8,
    b1: A8,
    b2: A8,
    a1: A8,
    a2: A8,
    s1: A8,
    s2: A8,
    y: A8, // rotated: lanes 0 and 4 hold the ends of the two chains
}

/// One sidechain section per band. A low-pass (zeros -1, -1) and a high-pass section (zeros 1, 1) together equal two
/// sections with zeros 1, -1, which need no numerator multiplies; the leftover gain is applied once at the end.
#[derive(Clone, Copy, Default)]
struct Side {
    b1: A8,
    a1: A8,
    a2: A8,
    s1: A8,
    s2: A8,
}

type Wave = [A8; BLOCK + 1];

/// Runs two shelf vectors over a block of `n` frames. `x[i]` is the output of the vector before them one frame earlier,
/// so `out[0]` is the last output of the block before. At unity gain only the delay is left.
#[inline(always)]
fn shelf_pair<V: Simd>(g: &mut [Shelf; 2], unity: &[bool; 2], x: &Wave, out: &mut Wave, n: usize) {
    let mut st: [(V, V, V); 2] = core::array::from_fn(|v| (V::load(&g[v].s1.0), V::load(&g[v].s2.0), V::load(&g[v].y.0)));
    out[0] = g[1].y;
    if unity.iter().all(|&u| u) {
        for i in 0..n {
            let mut prev = V::load(&x[i].0);
            for (_, _, y) in &mut st {
                (prev, *y) = (*y, y.first_from(prev).rotate());
            }
            st[1].2.store(&mut out[i + 1].0);
        }
        for (s1, s2, _) in &mut st {
            (*s1, *s2) = (V::splat(0.0), V::splat(0.0));
        }
    } else {
        for i in 0..n {
            let mut prev = V::load(&x[i].0);
            for (c, (s1, s2, y)) in g.iter().zip(&mut st) {
                let x = y.first_from(prev);
                prev = *y;
                let o = V::load(&c.b0.0).fma(x, *s1);
                *s1 = V::load(&c.a1.0).fnma(o, V::load(&c.b1.0).fma(x, *s2));
                *s2 = V::load(&c.a2.0).fnma(o, V::load(&c.b2.0).mul(x));
                *y = o.rotate();
            }
            st[1].2.store(&mut out[i + 1].0);
        }
    }
    for (g, (s1, s2, y)) in g.iter_mut().zip(st) {
        s1.store(&mut g.s1.0);
        s2.store(&mut g.s2.0);
        y.store(&mut g.y.0);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub in_gain: f32,
    pub splits: [f32; BANDS - 1],
    pub thr: [f32; BANDS],
    pub attack_ms: f32,
    pub release_ms: f32,
    pub ratio: f32,
    pub knee: f32,
    pub lookahead_ms: f32,
}

/// Natural log of a normal, positive x, within 2e-7 relative or absolute (Cephes logf).
#[inline(always)]
fn ln(x: f32) -> f32 {
    let i = x.to_bits().wrapping_sub(0x3f35_04f3) as i32;
    let e = (i >> 23) as f32;
    let m = f32::from_bits((i as u32 & 0x7f_ffff).wrapping_add(0x3f35_04f3)) - 1.0;
    let c = [
        7.037_683_6e-2, -1.151_461e-1, 1.167_699_9e-1, -1.242_014_1e-1, 1.424_932_3e-1, -1.666_805_7e-1, 2.000_071_5e-1,
        -2.499_999_4e-1, 3.333_333e-1,
    ];
    let z = m * m;
    let p = c.iter().fold(0.0, |p, c| p * m + c) * m * z;
    m + (p - 2.121_944_4e-4 * e - 0.5 * z) + 0.693_359_4 * e
}

/// e^x for |x| < 0.4, within 2e-7 (Taylor).
#[inline(always)]
fn exp_small(x: f32) -> f32 {
    [1.0 / 5040.0, 1.0 / 720.0, 1.0 / 120.0, 1.0 / 24.0, 1.0 / 6.0, 0.5, 1.0, 1.0].iter().fold(0.0, |p, c| p * x + c)
}

/// Per band: ln gain = (c0 * lx + c1) * lx + c2 with lx = ln(level), the knee between start and end, the tilt above.
#[derive(Clone, Copy, Default)]
struct Curves {
    start: [f32; BANDS],
    end: [f32; BANDS],
    knee: [[f32; BANDS]; 3],
    tilt: [[f32; BANDS]; 3],
}

impl Curves {
    fn set(&mut self, b: usize, th: f32, ratio: f32, knee: f32) {
        let rr = 1.0 / ratio;
        let (start, end) = (th * knee, th / knee);
        let (x0, x1, k0, k1) = (start.ln(), end.ln(), 0.0, rr - 1.0);
        let a = (k0 - k1) * 0.5 / (x0 - x1);
        let h = k0 - 2.0 * a * x0;
        (self.start[b], self.end[b]) = (start, end);
        for (i, k) in [a, h, -(a * x0 + h) * x0].into_iter().enumerate() {
            self.knee[i][b] = k;
        }
        for (i, t) in [0.0, rr - 1.0, (1.0 - rr) * th.ln()].into_iter().enumerate() {
            self.tilt[i][b] = t;
        }
    }

    #[inline(always)]
    fn ln_gain(&self, x: &[f32; BANDS]) -> [f32; BANDS] {
        core::array::from_fn(|b| {
            let lx = ln(x[b]);
            let c = |i: usize| if x[b] >= self.end[b] { self.tilt[i][b] } else { self.knee[i][b] };
            let g = (c(0) * lx + c(1)) * lx + c(2);
            if x[b] <= self.start[b] { 0.0 } else { g }
        })
    }
}

pub struct Reg {
    fs: f32,
    set: Option<Settings>,
    side: [Side; 8],
    side_b2: A8,
    side_gain: A8,
    env: A8,
    t_att: f32,
    t_rel: f32,
    r_th: A8,
    curve: Curves,
    k: [f32; BANDS - 1],
    lg: [f32; BANDS],
    shelf: [Shelf; VEC],
    unity: [u32; BANDS], // blocks since the band went back to unity gain
    settle: u32,
    delay: Delay<BLOCK, 2>,
    max_la: usize,
    la: usize,
    pos: usize,
}

impl Reg {
    pub fn new(fs: f32, max_lookahead_ms: f32) -> Self {
        let max_la = (max_lookahead_ms * fs / 1000.0).round() as usize;
        Reg {
            fs,
            set: None,
            side: [Side::default(); 8],
            side_b2: A8::default(),
            side_gain: A8::default(),
            env: A8::default(),
            t_att: 0.0,
            t_rel: 0.0,
            r_th: A8::default(),
            curve: Curves::default(),
            k: [1.0; BANDS - 1],
            lg: [0.0; BANDS],
            shelf: [Shelf::default(); VEC],
            unity: [u32::MAX; BANDS],
            settle: (SETTLE_S * fs) as u32 / BLOCK as u32,
            delay: Delay::new(max_la + WAVE, 0.0),
            max_la,
            la: 0,
            pos: 0,
        }
    }

    /// Lookahead plus wavefront delay, in samples.
    pub fn latency(&self) -> usize {
        self.la + WAVE
    }

    pub fn gains(&self) -> [f32; BANDS] {
        self.lg.map(|g| g.exp())
    }

    /// Frames until the next gain update: the longest block `run` takes.
    pub fn room(&self) -> usize {
        BLOCK - self.pos
    }

    pub fn configure(&mut self, s: &Settings) {
        if self.set.as_ref() == Some(s) {
            return;
        }
        let splits_changed = self.set.is_none_or(|o| o.splits != s.splits);
        self.set = Some(*s);
        self.la = ((s.lookahead_ms * self.fs / 1000.0).round() as usize).min(self.max_la);
        let tau = |ms: f32| 1.0 - ((1.0 - core::f32::consts::FRAC_1_SQRT_2).ln() / (ms * self.fs / 1000.0)).exp();
        (self.t_att, self.t_rel) = (tau(s.attack_ms), tau(s.release_ms));
        for b in 0..BANDS {
            self.curve.set(b, s.thr[b], s.ratio, s.knee);
            self.r_th.0[b] = s.thr[b] * 1e-4; // LSP release threshold (rrl) at its -80 dB default
        }
        if splits_changed {
            for (k, &f) in self.k.iter_mut().zip(&s.splits) {
                *k = prewarp(f.min(0.45 * self.fs), self.fs);
            }
            for b in 0..BANDS {
                // the outer bands have one filter, in the first four sections; the others are x -> x (a = 0, b2 = 0)
                self.side_gain.0[b] = 1.0;
                for (j, &c) in SEC_COS.iter().enumerate() {
                    let lp = (b < BANDS - 1).then(|| lowpass(c, self.k[b]));
                    let hp = (b > 0).then(|| highpass(c, self.k[b - 1]));
                    let b1 = if hp.is_none() { 2.0 } else if lp.is_none() { -2.0 } else { 0.0 };
                    let (p, q) = (lp.or(hp).unwrap_or_default(), lp.and(hp).unwrap_or(Coef { b0: 1.0, ..Coef::default() }));
                    self.side_gain.0[b] *= p.b0 * q.b0;
                    (self.side[j].b1.0[b], self.side[j].a1.0[b], self.side[j].a2.0[b]) = (b1, p.a1, p.a2);
                    (self.side[4 + j].a1.0[b], self.side[4 + j].a2.0[b]) = (q.a1, q.a2);
                }
                self.side_b2.0[b] = if (1..BANDS - 1).contains(&b) { -1.0 } else { 0.0 };
            }
            self.shelves_from_gains::<Plain>(u32::MAX);
        }
    }

    /// Shelf sections from the band gains, for the bands in the `changed` mask. A low shelf section with parameter fg
    /// is (fg + 2c s + s^2/fg) / (1/fg + 2c s + fg s^2); a high shelf uses 1/fg. fg = g^(1/16).
    #[inline(always)]
    fn shelves_from_gains<V: Simd>(&mut self, changed: u32) {
        let fg = self.lg.map(|g| exp_small(g * (1.0 / 16.0)));
        let inv_fg = fg.map(|f| 1.0 / f);
        for (v, s) in self.shelf.iter_mut().enumerate() {
            let b = band(v);
            if changed >> b & 1 == 0 {
                continue;
            }
            let (mut f, mut r) = (fg[b], inv_fg[b]);
            if self.lg[b] < -6.4 {
                f = (self.lg[b] * (1.0 / 16.0)).exp(); // beyond -55 dB, out of range for exp_small
                r = 1.0 / f;
            }
            let g2 = f * f;
            if v % 2 == 1 {
                (f, r) = (r, f);
            }
            let k = self.k[v / 2];
            let k2 = k * k;
            // small terms first: at 100 Hz k2 is 23000, and rounding here is what limits the accuracy of the low bands
            let (vf, vr, fk, rk) = (V::splat(f), V::splat(r), V::splat(f * k2), V::splat(r * k2));
            let ck = V::load(&core::array::from_fn(|i| 2.0 * SEC_COS[i % 4] * k));
            let inv = V::splat(1.0).div(vr.add(ck).add(fk));
            // the outer bands carry sqrt(g) in their first section
            let ns = if v == 0 || v == VEC - 1 { inv.first_from(inv.mul(V::splat(g2 * g2 * g2 * g2))) } else { inv };
            let two = V::splat(2.0);
            vf.add(ck).add(rk).mul(ns).store(&mut s.b0.0);
            two.mul(vf.sub(rk)).mul(ns).store(&mut s.b1.0);
            vf.sub(ck).add(rk).mul(ns).store(&mut s.b2.0);
            two.mul(vr.sub(fk)).mul(inv).store(&mut s.a1.0);
            vr.sub(ck).add(fk).mul(inv).store(&mut s.a2.0);
        }
    }

    #[inline(always)]
    fn update_gains<V: Simd>(&mut self, env: &A8) {
        let mut changed = 0;
        for (b, g) in self.curve.ln_gain(&env.0).into_iter().enumerate() {
            if g != self.lg[b] {
                self.lg[b] = g;
                changed |= 1 << b;
            }
            self.unity[b] = if g == 0.0 { self.unity[b].saturating_add(1) } else { 0 };
        }
        if changed != 0 {
            self.shelves_from_gains::<V>(changed);
        }
    }

    /// Band envelopes for one block; returns them as they were after its first frame.
    #[inline(always)]
    fn sidechain<V: Simd>(&mut self, l: &[f32; BLOCK], r: &[f32; BLOCK], n: usize) -> A8 {
        let mut w = [A8::default(); BLOCK];
        let half = V::splat(0.5);
        for i in 0..n {
            half.mul(V::splat(l[i] + r[i])).store(&mut w[i].0);
        }
        // zeros: x - x[-2] in the inner bands, x +- 2 x[-1] + x[-2] in the outer two
        let flip = V::load(&core::array::from_fn(|b| if b == 0 || b == 7 { 0.0 } else { -0.0 }));
        let (first, last) = self.side.split_at_mut(4);
        let mut st: [(V, V); 4] = core::array::from_fn(|j| (V::load(&first[j].s1.0), V::load(&first[j].s2.0)));
        for x in &mut w[..n] {
            let mut x8 = V::load(&x.0);
            for (c, (s1, s2)) in first.iter().zip(&mut st) {
                let y = x8.add(*s1);
                *s1 = V::load(&c.a1.0).fnma(y, V::load(&c.b1.0).fma(x8, *s2));
                *s2 = V::load(&c.a2.0).fnma(y, x8.xor(flip));
                x8 = y;
            }
            x8.store(&mut x.0);
        }
        for (c, (s1, s2)) in first.iter_mut().zip(st) {
            s1.store(&mut c.s1.0);
            s2.store(&mut c.s2.0);
        }
        let mut st: [(V, V); 4] = core::array::from_fn(|j| (V::load(&last[j].s1.0), V::load(&last[j].s2.0)));
        // envelope: attack when rising or below the release threshold, release when falling
        let (b2, gain, mut e, mut first_e) = (V::load(&self.side_b2.0), V::load(&self.side_gain.0), V::load(&self.env.0), A8::default());
        let (ta, tr, r_th, zero) = (V::splat(self.t_att), V::splat(self.t_rel), V::load(&self.r_th.0), V::splat(0.0));
        for (i, x) in w[..n].iter().enumerate() {
            let mut x8 = V::load(&x.0);
            for (c, (s1, s2)) in last.iter().zip(&mut st) {
                let y = x8.add(*s1);
                *s1 = V::load(&c.a1.0).fnma(y, *s2);
                *s2 = V::load(&c.a2.0).fnma(y, b2.mul(x8));
                x8 = y;
            }
            let d = x8.mul(gain).abs().sub(e);
            let (up, down) = (ta.fma(d, e), tr.fma(d, e));
            e = d.lt_select(zero, e.lt_select(r_th, up, down), up);
            if i == 0 {
                e.store(&mut first_e.0);
            }
        }
        for (c, (s1, s2)) in last.iter_mut().zip(st) {
            s1.store(&mut c.s1.0);
            s2.store(&mut c.s2.0);
        }
        e.store(&mut self.env.0);
        first_e
    }

    /// Input frame i sits at position p + i of the delay line.
    #[inline(always)]
    fn shelves<V: Simd>(&mut self, p: usize, l: &mut [f32; BLOCK], r: &mut [f32; BLOCK], n: usize) {
        let (mut w, mut o) = ([A8::default(); BLOCK + 1], [A8::default(); BLOCK + 1]);
        // the first section works on the previous frame, like the sections after it
        let (xl, xr): (&[f32; BLOCK], &[f32; BLOCK]) = (self.delay.at(0, p - 1), self.delay.at(1, p - 1));
        for (w, (&l, &r)) in w.iter_mut().zip(xl.iter().zip(xr)) {
            V::pair(l, r).store(&mut w.0);
        }
        let u: [bool; VEC] = core::array::from_fn(|v| self.unity[band(v)] >= self.settle);
        // two vectors at a time keep all their states in registers
        let (mut x, mut y) = (&mut w, &mut o);
        for (g, u) in self.shelf.as_chunks_mut::<2>().0.iter_mut().zip(u.as_chunks::<2>().0) {
            shelf_pair::<V>(g, u, x, y, n);
            core::mem::swap(&mut x, &mut y);
        }
        for i in 0..n {
            (l[i], r[i]) = (x[i + 1].0[0], x[i + 1].0[4]);
        }
    }

    /// Process up to `room()` stereo frames in place (already scaled by the input gain). Bypassed, only the delay stays.
    #[inline(always)]
    pub fn run<V: Simd>(&mut self, [l, r]: &mut [[f32; BLOCK]; 2], n: usize, bypass: bool) {
        let p = self.delay.advance(n);
        self.delay.put(0, p, l);
        self.delay.put(1, p, r);
        if bypass {
            *l = *self.delay.at(0, p - self.latency());
            *r = *self.delay.at(1, p - self.latency());
            return;
        }
        let first = self.sidechain::<V>(l, r, n);
        if self.pos == 0 {
            self.update_gains::<V>(&first);
        }
        self.pos = (self.pos + n) % BLOCK;
        self.shelves::<V>(p - self.la, l, r, n);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::vec::Vec;

    impl Reg {
        pub fn thresholds(&self) -> [f32; BANDS] {
            self.set.unwrap().thr
        }

        fn tick(&mut self, x: [f32; 2]) -> [f32; 2] {
            let mut b = x.map(|x| [x; BLOCK]);
            self.run::<Plain>(&mut b, 1, false);
            [b[0][0], b[1][0]]
        }
    }

    pub fn neutral() -> Settings {
        let db = |x: f32| 10f32.powf(x / 20.0);
        Settings {
            in_gain: 1.0,
            splits: [100.0, 200.0, 400.0, 800.0, 1600.0, 3200.0, 6400.0],
            thr: [db(-24.0); BANDS],
            attack_ms: 20.0,
            release_ms: 50.0,
            ratio: 100.0,
            knee: db(-6.0),
            lookahead_ms: 1.0,
        }
    }

    #[test]
    fn ln_and_exp_match_libm() {
        for i in 0..100_000 {
            let x = 1e-7 * 1.0003f32.powi(i);
            assert!((ln(x) - x.ln()).abs() <= 2e-7 * x.ln().abs().max(1.0), "ln {x}");
            let y = i as f32 * -4e-6;
            assert!((exp_small(y) / y.exp() - 1.0).abs() < 2e-7, "exp {y}");
        }
    }

    #[test]
    fn quiet_input_passes_unchanged_after_lookahead() {
        let mut r = Reg::new(48000.0, 20.0);
        r.configure(&neutral());
        let la = r.latency();
        let x: Vec<f32> = (0..4800).map(|i| 1e-4 * (i as f32 * 0.05).sin()).collect();
        let y: Vec<[f32; 2]> = x.iter().map(|&v| r.tick([v, -v])).collect();
        for i in la..4800 {
            assert!((y[i][0] - x[i - la]).abs() < 1e-7 && (y[i][1] + x[i - la]).abs() < 1e-7);
        }
    }

    #[test]
    fn a_loud_tone_is_cut() {
        let mut r = Reg::new(48000.0, 20.0);
        r.configure(&neutral());
        let w = 2.0 * core::f32::consts::PI * 600.0 / 48000.0;
        let mut pk = 0f32;
        for i in 0..96000 {
            let v = 0.5 * (w * i as f32).sin();
            let y = r.tick([v, v]);
            if i > 72000 {
                pk = pk.max(y[0].abs());
            }
        }
        // in at -6 dB; the envelope rides a few dB below the peaks of a sine, as in LSP
        assert!(20.0 * pk.log10() < -17.0, "{}", 20.0 * pk.log10());
    }
}

#[cfg(all(test, target_arch = "x86_64"))]
mod timing {
    use super::*;
    use crate::simd::Avx;
    use std::{time::Instant, vec::Vec};

    fn blocks(f: &mut dyn FnMut(&mut [[f32; BLOCK]; 2]), x: &[f32]) -> f64 {
        let _ftz = crate::mxcsr::FtzGuard::new();
        let t = Instant::now();
        for b in x.as_chunks::<BLOCK>().0 {
            f(&mut [*b; 2]);
        }
        t.elapsed().as_nanos() as f64 / x.len() as f64
    }

    #[target_feature(enable = "avx2,fma")]
    fn side(r: &mut Reg, [a, b]: &mut [[f32; BLOCK]; 2]) {
        core::hint::black_box(r.sidechain::<Avx>(a, b, BLOCK));
    }
    #[target_feature(enable = "avx2,fma")]
    fn shelves(r: &mut Reg, [a, b]: &mut [[f32; BLOCK]; 2]) {
        let p = r.delay.advance(BLOCK);
        r.shelves::<Avx>(p - r.la, a, b, BLOCK);
    }
    #[target_feature(enable = "avx2,fma")]
    fn gains(r: &mut Reg) {
        r.env.0 = r.env.0.map(|e| if e > 0.5 { 0.3 } else { e * 1.001 + 1e-4 });
        let e = r.env;
        r.update_gains::<Avx>(&e);
    }
    #[target_feature(enable = "avx2,fma")]
    fn full(r: &mut Reg, x: &mut [[f32; BLOCK]; 2]) {
        r.run::<Avx>(x, BLOCK, false);
    }

    #[test]
    #[ignore]
    fn parts() {
        let mut r = Reg::new(48000.0, 20.0);
        r.configure(&tests::neutral());
        let x: Vec<f32> = (0..480000).map(|i| 0.3 * ((i as f32 * 0.07).sin() + (i as f32 * 0.02).sin())).collect();
        // SAFETY: a manual benchmark for this machine.
        unsafe {
            for _ in 0..2 {
                eprintln!("full {:.1} ns/frame", blocks(&mut |x| full(&mut r, x), &x));
                eprintln!("shelves {:.1} ns/frame", blocks(&mut |x| shelves(&mut r, x), &x));
                eprintln!("sidechain {:.1} ns/frame", blocks(&mut |x| side(&mut r, x), &x));
                eprintln!("gains {:.1} ns/frame", blocks(&mut |_| gains(&mut r), &x));
            }
        }
    }
}
