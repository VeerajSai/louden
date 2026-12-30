//! The stages after the EQ: 8-band limiter, then the true-peak limiter. The sink volume (vol_l/vol_r) is
//! applied before both, so they act on the real speaker level: normal volumes are not squashed, and above 100% the
//! band and peak limits still hold.

#[cfg(not(test))] // std has these as methods
use crate::math::Math;
use crate::mxcsr::FtzGuard;
use crate::params::{Spec, db, defaults, finite, port, toggle};
use crate::reg::{BANDS, BLOCK, Reg, Settings};
#[cfg(target_arch = "x86_64")]
use crate::simd::Avx;
use crate::simd::{Plain, Simd};
use crate::tplim::TpLim;

pub const LOOKAHEAD_MS: f32 = 1.0;

/// Neutral values: the band limiter needs a speaker tuning, so without one it is bypassed.
pub const PORTS: [Spec; 35] = [
    toggle("reg_bypass", 1.0),
    port("reg_in_gain_db", -24.0, 24.0, 0.0),
    port("reg_split1", 20.0, 20000.0, 100.0),
    port("reg_split2", 20.0, 20000.0, 200.0),
    port("reg_split3", 20.0, 20000.0, 400.0),
    port("reg_split4", 20.0, 20000.0, 800.0),
    port("reg_split5", 20.0, 20000.0, 1600.0),
    port("reg_split6", 20.0, 20000.0, 3200.0),
    port("reg_split7", 20.0, 20000.0, 6400.0),
    port("reg_thr0_db", -60.0, THR_OFF, 0.0),
    port("reg_thr1_db", -60.0, THR_OFF, 0.0),
    port("reg_thr2_db", -60.0, THR_OFF, 0.0),
    port("reg_thr3_db", -60.0, THR_OFF, 0.0),
    port("reg_thr4_db", -60.0, THR_OFF, 0.0),
    port("reg_thr5_db", -60.0, THR_OFF, 0.0),
    port("reg_thr6_db", -60.0, THR_OFF, 0.0),
    port("reg_thr7_db", -60.0, THR_OFF, 0.0),
    port("reg_attack_ms", 0.5, 200.0, 20.0),
    port("reg_release_ms", 1.0, 2000.0, 50.0),
    port("reg_ratio", 1.0, 100.0, 100.0),
    port("reg_knee_db", 0.0, 24.0, 6.0),
    toggle("tp_bypass", 0.0),
    port("tp_ceiling_db", -12.0, 0.0, -1.0),
    port("tp_release_ms", 1.0, 1000.0, 5.0),
    port("over_tighten", 0.0, 1.0, 0.0),
    port("out_gain_db", -24.0, 24.0, 0.0),
    toggle("tp_alr", 1.0),
    port("tp_alr_attack_ms", 0.1, 200.0, 10.0),
    port("tp_alr_release_ms", 10.0, 1000.0, 200.0),
    port("tp_alr_knee_db", 0.0, 12.0, 6.0),
    port("tp_alr_smooth_db", -12.0, 0.0, -5.0),
    port("over_from_hz", 20.0, 20000.0, 20.0),
    port("over_to_hz", 20.0, 20000.0, 20000.0),
    port("vol_l", 0.0, 10.0, 1.0),
    port("vol_r", 0.0, 10.0, 1.0),
];
const THR_OFF: f32 = 60.0; // a band with this threshold is never limited
const VOL: usize = 33;

pub struct Post {
    fs: f32,
    pub params: [f32; PORTS.len()],
    seen: [f32; PORTS.len()],
    reg: Reg,
    tp: TpLim,
    in_gain: f32,
    out_gain: f32,
    vol: [f32; 2],
    vol_k: f32,
    avx: bool,
}

impl Post {
    pub fn new(fs: f32) -> Self {
        let mut p = Post {
            fs,
            params: defaults(&PORTS),
            seen: [f32::NAN; PORTS.len()],
            reg: Reg::new(fs, LOOKAHEAD_MS),
            tp: TpLim::new(fs, LOOKAHEAD_MS),
            in_gain: 1.0,
            out_gain: 1.0,
            vol: [f32::NAN; 2],
            vol_k: 1.0 - (-1.0 / (0.010 * fs)).exp(),
            avx: crate::use_avx(),
        };
        p.apply();
        p
    }

    pub fn latency(&self) -> usize {
        self.reg.latency() + self.tp.latency()
    }

    pub fn band_gains(&self) -> [f32; BANDS] {
        self.reg.gains()
    }

    pub fn tp_gain(&self) -> f32 {
        self.tp.gain()
    }

    fn apply(&mut self) {
        let over = |p: &[f32]| p[VOL].max(p[VOL + 1]).clamp(1.0, 10.0);
        if self.params[..VOL] == self.seen[..VOL] && over(&self.params) == over(&self.seen) {
            return;
        }
        self.seen = self.params;
        let p = &self.params;
        // optional: above 100% the bands between over_from_hz and over_to_hz tighten by this share of the extra gain in dB
        let extra = over(p).powf(p[24].clamp(0.0, 1.0));
        let splits: [f32; BANDS - 1] = core::array::from_fn(|i| p[2 + i]);
        let thr = core::array::from_fn(|b| {
            let lo = if b == 0 { 20.0 } else { splits[b - 1] };
            let hi = if b == BANDS - 1 { 20000.0 } else { splits[b] };
            db(p[9 + b]) / if p[31] <= lo && hi <= p[32] { extra } else { 1.0 }
        });
        self.reg.configure(&Settings {
            in_gain: db(p[1]),
            splits,
            thr,
            attack_ms: p[17],
            release_ms: p[18],
            ratio: p[19],
            knee: db(-p[20]),
            lookahead_ms: LOOKAHEAD_MS,
        });
        self.in_gain = db(p[1]);
        self.out_gain = db(p[25]);
        let alr = (p[26] >= 0.5).then(|| (p[27], p[28], db(p[29]), db(p[30])));
        self.tp.configure(self.fs, db(p[22]), p[23], alr);
    }

    pub fn process(&mut self, inl: &[f32], inr: &[f32], outl: &mut [f32], outr: &mut [f32]) {
        let _ftz = FtzGuard::new();
        self.apply();
        #[cfg(target_arch = "x86_64")]
        if self.avx {
            // SAFETY: use_avx() checked the CPU.
            return unsafe { self.run_avx(inl, inr, outl, outr) };
        }
        self.run::<Plain>(inl, inr, outl, outr)
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    fn run_avx(&mut self, inl: &[f32], inr: &[f32], outl: &mut [f32], outr: &mut [f32]) {
        self.run::<Avx>(inl, inr, outl, outr)
    }

    #[inline(always)]
    fn run<V: Simd>(&mut self, inl: &[f32], inr: &[f32], outl: &mut [f32], outr: &mut [f32]) {
        let (reg_bypass, tp_bypass) = (self.params[0] >= 0.5, self.params[21] >= 0.5);
        let (gi, go) = (if reg_bypass { 1.0 } else { self.in_gain }, self.out_gain);
        let target = [0, 1].map(|c| {
            let v = self.params[VOL + c];
            if v.is_finite() { v.clamp(0.0, 10.0) } else { 0.0 }
        });
        for (v, t) in self.vol.iter_mut().zip(target) {
            if !v.is_finite() {
                *v = t;
            }
        }
        let len = inl.len().min(inr.len()).min(outl.len()).min(outr.len());
        let mut at = 0;
        while at < len {
            let n = self.reg.room().min(len - at);
            let mut buf = [[0f32; BLOCK]; 2];
            for (c, x) in [inl, inr].into_iter().enumerate() {
                let (x, y) = (&x[at..at + n], &mut buf[c][..n]);
                if self.vol[c] == target[c] {
                    let g = target[c] * gi;
                    for i in 0..n {
                        y[i] = finite(x[i]) * g;
                    }
                } else {
                    for i in 0..n {
                        let d = target[c] - self.vol[c];
                        self.vol[c] = if d.abs() <= 1e-6 * target[c].max(1e-3) { target[c] } else { self.vol[c] + self.vol_k * d };
                        y[i] = finite(x[i]) * self.vol[c] * gi;
                    }
                }
            }
            self.reg.run::<V>(&mut buf, n, reg_bypass);
            for v in buf.as_flattened_mut() {
                *v *= go;
            }
            self.tp.run::<V>(&mut buf, n, tp_bypass);
            outl[at..at + n].copy_from_slice(&buf[0][..n]);
            outr[at..at + n].copy_from_slice(&buf[1][..n]);
            at += n;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    fn limited() -> Post {
        let mut p = Post::new(48000.0);
        p.params[0] = 0.0;
        p.params[9..17].fill(-24.0);
        p
    }

    fn run(vol: f32, amp: f32) -> Vec<f32> {
        let mut p = limited();
        p.params[VOL] = vol;
        p.params[VOL + 1] = vol;
        let w = 2.0 * core::f32::consts::PI * 1000.0 / 48000.0;
        let x: Vec<f32> = (0..48000).map(|i| amp * (w * i as f32).sin()).collect();
        let (mut l, mut r) = (vec![0.0; x.len()], vec![0.0; x.len()]);
        for k in (0..x.len()).step_by(256) {
            let e = (k + 256).min(x.len());
            p.process(&x[k..e], &x[k..e], &mut l[k..e], &mut r[k..e]);
        }
        l[24000..].to_vec()
    }

    fn pk(y: &[f32]) -> f32 {
        y.iter().fold(0f32, |m, s| m.max(s.abs()))
    }

    #[test]
    fn volume_is_exact_on_quiet_content_and_mute_is_silent() {
        let full = run(1.0, 0.001);
        for v in [0.512, 0.125] {
            assert!((pk(&run(v, 0.001)) / pk(&full) / v - 1.0).abs() < 1e-3);
        }
        assert!(run(0.0, 0.9).iter().all(|&s| s == 0.0));
    }

    #[test]
    fn a_bad_sample_does_not_stick() {
        let mut p = limited();
        let (mut l, mut r) = ([0.0; 512], [0.0; 512]);
        let mut x = [0.1; 512];
        x[10] = f32::NAN;
        x[20] = f32::INFINITY;
        x[30] = 1e30;
        p.process(&x, &x, &mut l, &mut r);
        assert!(l.iter().chain(&r).all(|v| v.is_finite()));
    }

    #[test]
    fn limits_follow_the_output_level() {
        // loud tone: limited at 100 %, less so at 12.5 % (no squashing at low volume)
        assert!(pk(&run(0.125, 0.9)) > pk(&run(1.0, 0.9)) * 0.125 * 1.5);
        assert!(pk(&run(3.375, 0.9)) <= db(-1.0) * 1.0001);
    }

    #[test]
    fn tightening_is_off_by_default_and_only_acts_above_100_percent_in_its_range() {
        let thr = |sets: &[(usize, f32)]| {
            let mut p = Post::new(48000.0);
            for &(i, v) in sets {
                p.params[i] = v;
            }
            p.apply();
            p.reg.thresholds()
        };
        let flat = [1.0; BANDS];
        assert_eq!(thr(&[(VOL, 4.0)]), flat);
        assert_eq!(thr(&[(24, 0.5)]), flat);
        let t = thr(&[(VOL, 4.0), (24, 0.5), (31, 100.0), (32, 800.0)]);
        assert_eq!(t, [1.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0]);
    }
}
