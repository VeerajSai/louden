//! True-peak brickwall limiter: 4x oversampled peak estimate, lookahead sliding minimum, boxcar attack that
//! is guaranteed to reach the needed gain in time, one-pole release. Optional automatic level regulation
//! (ALR) as in LSP's limiter: a slower envelope that eases heavy content down to below the ceiling.

#[cfg(not(test))] // std has these as methods
use crate::math::{Math, Math64};
use crate::reg::BLOCK;
use crate::ring::Delay;
use crate::simd::{A8, Simd};

const TAPS: usize = 12;
const FIR_DELAY: usize = TAPS / 2;
const LEVELS: usize = 7; // enough for 256 frames of lookahead

pub struct TpLim {
    fir: [[f32; TAPS]; 3],
    la: usize,
    // required gain, its minimum over 8, 16, 32... frames, and over the last la+1 frames
    mins: Delay<BLOCK, LEVELS>,
    bsum: f64,
    calm: usize, // frames since any gain reduction was needed
    g: f32,
    t_rel: f32,
    ceil: f32,
    bound: f32,
    alr: Option<Alr>,
    alr_e: A8,
    delay: Delay<BLOCK, 2>,
}

#[derive(Clone, Copy)]
struct Alr {
    att: f32,
    rel: f32,
    ks: f32,
    ke: f32,
    gain: f32,
    h: [f32; 3],
}

fn kaiser(n: usize, len: usize, beta: f64) -> f64 {
    fn i0(x: f64) -> f64 {
        let (mut s, mut t) = (1.0, 1.0);
        for k in 1..30 {
            let h = x / (2.0 * k as f64);
            t *= h * h;
            s += t;
        }
        s
    }
    let r = 2.0 * n as f64 / (len - 1) as f64 - 1.0;
    i0(beta * (1.0 - r * r).max(0.0).sqrt()) / i0(beta)
}

impl TpLim {
    pub fn new(fs: f32, lookahead_ms: f32) -> Self {
        let la = ((lookahead_ms * fs / 1000.0).round() as usize).clamp(8, 255);
        let len = 4 * TAPS + 1;
        let c = (4 * FIR_DELAY) as f64;
        let mut fir = [[0f32; TAPS]; 3];
        for p in 1..4 {
            let mut sum = 0.0;
            let mut h = [0f64; TAPS];
            for (j, hj) in h.iter_mut().enumerate() {
                let m = (4 * j + p) as f64 - c;
                let x = core::f64::consts::PI * m / 4.0;
                *hj = x.sin() / x * kaiser(4 * j + p, len, 7.0);
                sum += *hj;
            }
            for j in 0..TAPS {
                fir[p - 1][j] = (h[j] / sum) as f32;
            }
        }
        let n = la + 1;
        let bound = fir
            .iter()
            .map(|p| p.iter().map(|h| h.abs()).sum::<f32>())
            .fold(1f32, f32::max)
            * 1.001;
        TpLim {
            fir,
            la,
            mins: Delay::new(n, 1.0),
            bsum: la as f64,
            calm: 0,
            g: 1.0,
            t_rel: 0.0,
            ceil: 1.0,
            bound,
            alr: None,
            alr_e: A8::default(),
            delay: Delay::new((la + FIR_DELAY).max(TAPS), 0.0),
        }
    }

    pub fn latency(&self) -> usize {
        self.la + FIR_DELAY
    }

    pub fn gain(&self) -> f32 {
        self.g
    }

    /// `alr`: Some((attack_ms, release_ms, knee_level, smooth)) with LSP's meaning of the knee values.
    pub fn configure(
        &mut self,
        fs: f32,
        ceil: f32,
        release_ms: f32,
        alr: Option<(f32, f32, f32, f32)>,
    ) {
        self.ceil = ceil;
        self.t_rel = 1.0 - (-1.0 / (release_ms * fs / 1000.0)).exp();
        let tau = |ms: f32| {
            let n = ms * fs / 1000.0;
            if n < 1.0 {
                1.0
            } else {
                1.0 - ((1.0 - core::f32::consts::FRAC_1_SQRT_2).ln() / n).exp()
            }
        };
        self.alr = alr.map(|(a, r, knee, smooth)| {
            let thresh = ceil * knee * 10f32.powf(-9.0 / 20.0);
            let smooth = if smooth > 1.0 { 1.0 / smooth } else { smooth };
            let (ks, ke) = (thresh * smooth, 2.0 * thresh - thresh * smooth);
            // quadratic y(x) with y(ks) = ks, y'(ks) = 1, y'(ke) = 0; gain = y(e) / e
            let h0 = (1.0 - 0.0) * 0.5 / (ks - ke);
            let h1 = 1.0 - 2.0 * h0 * ks;
            let h2 = ks - (h0 * ks + h1) * ks;
            Alr {
                att: tau(a),
                rel: tau(r),
                ks,
                ke,
                gain: thresh,
                h: [h0, h1, h2],
            }
        });
    }

    /// True-peak estimate (delayed by FIR_DELAY) of the block written at `p`.
    #[inline(always)]
    fn true_peak<V: Simd>(&self, p: usize) -> [f32; BLOCK] {
        let mut pk = [V::splat(0.0); 2];
        for c in 0..2 {
            // x[TAPS + i - j] is the sample j frames before frame i
            let x: &[f32; TAPS + BLOCK] = self.delay.at(c, p - TAPS);
            let v = |i: usize| V::load(x[i..i + 8].try_into().unwrap());
            for (h, pk) in pk.iter_mut().enumerate() {
                *pk = pk.max(v(8 * h + TAPS - FIR_DELAY).abs());
            }
            // |interpolated| <= sum|h| * max|x| over the window, so the filters only matter near samples above
            // ceil / sum|h|
            let mut m = [0f32; 8];
            v(0).abs().max(v(8).abs()).max(v(16).abs()).max(v(TAPS + BLOCK - 8).abs()).store(&mut m);
            if m.iter().all(|m| m * self.bound <= self.ceil) {
                continue;
            }
            for ph in &self.fir {
                let mut s = [V::splat(0.0); 2];
                for (j, &t) in ph.iter().enumerate() {
                    for (h, s) in s.iter_mut().enumerate() {
                        *s = V::splat(t).fma(v(8 * h + TAPS - j), *s);
                    }
                }
                for (pk, s) in pk.iter_mut().zip(s) {
                    *pk = pk.max(s.abs());
                }
            }
        }
        halves(pk)
    }

    /// Gain each frame needs, for the peaks and for ALR.
    #[inline(always)]
    fn required<V: Simd>(&mut self, pk: &[f32; BLOCK], x: &[[f32; BLOCK]; 2], n: usize) -> [f32; BLOCK] {
        let (one, ceil) = (V::splat(1.0), V::splat(self.ceil));
        let pk = split::<V>(pk);
        // above the ceiling: ceil / peak
        let mut req = pk.map(|pk| ceil.lt_select(pk, ceil.div(pk), one));
        let Some(a) = &self.alr else { return halves(req) };
        // per-channel envelopes, linked by taking the smaller gain (LSP stereo link 100%), so by the higher envelope
        let (att, rel, zero) = (V::splat(a.att), V::splat(a.rel), V::splat(0.0));
        let mut e = V::load(&self.alr_e.0);
        let mut env = [0f32; BLOCK];
        for i in 0..n {
            let d = V::pair(x[0][i], x[1][i]).abs().sub(e);
            e = zero.lt_select(d, att.fma(d, e), rel.fma(d, e));
            let mut t = [0f32; 8];
            e.store(&mut t);
            env[i] = if t[0] > t[4] { t[0] } else { t[4] };
        }
        e.store(&mut self.alr_e.0);
        for (q, e) in req.iter_mut().zip(split::<V>(&env)) {
            let knee = V::splat(a.h[0]).fma(e, V::splat(a.h[1])).fma(e, V::splat(a.h[2]));
            let y = e.lt_select(V::splat(a.ke), knee, V::splat(a.gain));
            *q = q.min(V::splat(a.ks).lt_select(e, y.div(e), one));
        }
        halves(req)
    }

    /// One block of `n` frames in place.
    #[inline(always)]
    pub fn run<V: Simd>(&mut self, x: &mut [[f32; BLOCK]; 2], n: usize, bypass: bool) {
        let p = self.delay.advance(n);
        self.delay.put(0, p, &x[0]);
        self.delay.put(1, p, &x[1]);
        let pk = self.true_peak::<V>(p);
        let req = self.required::<V>(&pk, x, n);
        let gain = self.smooth::<V>(&req, n);
        for (c, y) in x.iter_mut().enumerate() {
            *y = *self.delay.at(c, p - self.latency());
            if !bypass {
                for (y, g) in y.iter_mut().zip(&gain) {
                    *y *= g;
                }
            }
        }
    }

    /// Sliding minimum of the required gain, boxcar attack, one-pole release.
    #[inline(always)]
    fn smooth<V: Simd>(&mut self, req: &[f32; BLOCK], n: usize) -> [f32; BLOCK] {
        self.calm = if req[..n].iter().fold(true, |a, &r| a & (r == 1.0)) { self.calm + n } else { 0 };
        if self.calm > 2 * self.la + BLOCK && self.g > 1.0 - 1e-5 {
            // everything in the windows is 1.0 and the release has ended
            (self.g, self.bsum) = (1.0, self.la as f64);
            return [1.0; BLOCK];
        }
        let p = self.mins.advance(n);
        self.mins.put(0, p, req);
        // eight plain steps first: short overlaps on a level just written would stall on the store buffer
        let mut m = split::<V>(req);
        for back in 1..8 {
            let b = split::<V>(self.mins.at(0, p - back));
            m = [m[0].min(b[0]), m[1].min(b[1])];
        }
        self.mins.put(1, p, &halves(m));
        // two spans of w frames make one of 2w; two overlapping ones make the full window
        let (win, mut w, mut k) = (self.la + 1, 8, 1);
        while w < win {
            let b = split::<V>(self.mins.at(k, p - w.min(win - w)));
            m = [m[0].min(b[0]), m[1].min(b[1])];
            (w, k) = ((2 * w).min(win), k + 1);
            self.mins.put(k, p, &halves(m));
        }
        let (new, old): (&[f32; BLOCK], &[f32; BLOCK]) = (self.mins.at(k, p), self.mins.at(k, p - self.la));
        let (mut gain, scale) = ([1f32; BLOCK], 1.0 / self.la as f64);
        let (mut sum, mut g, rel) = (self.bsum, self.g, self.t_rel);
        for i in 0..n {
            sum += (new[i] - old[i]) as f64;
            let target = (sum * scale) as f32;
            // falling, the one-pole stays above the target, so the minimum is the target itself
            let up = V::madd(rel, target - g, g);
            g = if up < target { up } else { target };
            gain[i] = g;
        }
        (self.bsum, self.g) = (sum, g);
        gain
    }
}

#[inline(always)]
fn split<V: Simd>(x: &[f32; BLOCK]) -> [V; 2] {
    let (h, _) = x.as_chunks::<8>();
    [V::load(&h[0]), V::load(&h[1])]
}

#[inline(always)]
fn halves<V: Simd>(v: [V; 2]) -> [f32; BLOCK] {
    let mut x = [0f32; BLOCK];
    let (h, _) = x.as_chunks_mut::<8>();
    v[0].store(&mut h[0]);
    v[1].store(&mut h[1]);
    x
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;
    use crate::simd::Plain;

    impl TpLim {
        fn tick(&mut self, x: [f32; 2], bypass: bool) -> [f32; 2] {
            let mut b = x.map(|x| [x; BLOCK]);
            self.run::<Plain>(&mut b, 1, bypass);
            [b[0][0], b[1][0]]
        }

        fn frame_peak(&mut self, x: [f32; 2]) -> f32 {
            let p = self.delay.advance(1);
            self.delay.put(0, p, &[x[0]; BLOCK]);
            self.delay.put(1, p, &[x[1]; BLOCK]);
            self.true_peak::<Plain>(p)[0]
        }
    }

    #[test]
    fn smoothing_matches_a_brute_force_window() {
        for fs in [8000.0, 44100.0, 48000.0, 192000.0] {
            let mut l = TpLim::new(fs, 1.0);
            l.configure(fs, 1.0, 5.0, None);
            let (la, mut seed) = (l.la, 1u32);
            let mut req = vec![1f32; 2 * la];
            let (mut g, mut i) = (1f32, req.len());
            while i < 40000 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let n = 1 + (seed >> 20) as usize % BLOCK;
                let mut b = [1f32; BLOCK];
                for (k, b) in b[..n].iter_mut().enumerate() {
                    if (i + k) % 9000 < 4000 && (seed >> k) & 15 == 0 {
                        *b = 0.1 + 0.05 * k as f32;
                    }
                }
                req.extend(&b[..n]);
                let out = l.smooth::<Plain>(&b, n);
                for o in &out[..n] {
                    let min = |t: usize| req[t - la..=t].iter().fold(1f32, |a, &b| a.min(b)) as f64;
                    let target = ((i + 1 - la..=i).map(min).sum::<f64>() / la as f64) as f32;
                    g = (g + l.t_rel * (target - g)).min(target);
                    assert!((o - g).abs() < 2e-5, "{fs} {i}: {o} {g}");
                    i += 1;
                }
            }
        }
    }

    #[test]
    fn output_never_exceeds_ceiling_including_intersample_peaks() {
        let mut l = TpLim::new(48000.0, 1.0);
        let ceil = 10f32.powf(-1.0 / 20.0);
        l.configure(48000.0, ceil, 5.0, Some((10.0, 200.0, 1.995, 0.562)));
        let mut seed = 1u32;
        let mut out = Vec::new();
        for i in 0..48000 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let noise = (seed >> 8) as f32 / 16777216.0 - 0.5;
            // bursts of a near-Nyquist/4 tone that has inter-sample peaks, plus loud noise
            let tone = 1.8 * (core::f32::consts::PI * 0.5 * i as f32 + 0.785).sin();
            let v = if (i / 4800) % 2 == 0 {
                tone
            } else {
                3.0 * noise
            };
            out.push(l.tick([v, -v], false));
        }
        let mut worst = 0f32;
        let mut l2 = TpLim::new(48000.0, 1.0);
        l2.configure(48000.0, 100.0, 5.0, None);
        for y in &out {
            worst = worst.max(l2.frame_peak(*y));
        }
        assert!(
            worst <= ceil * 1.02,
            "true peak {} dBFS",
            20.0 * worst.log10()
        );
    }
}
