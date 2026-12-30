use core::f32::consts::PI;

#[cfg(not(test))] // std has these as methods
use crate::math::Math;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coef {
    pub b0: f32,
    pub b1: f32,
    pub b2: f32,
    pub a1: f32,
    pub a2: f32,
}

pub const IDENTITY: Coef = Coef {
    b0: 1.0,
    b1: 0.0,
    b2: 0.0,
    a1: 0.0,
    a2: 0.0,
};

impl Default for Coef {
    fn default() -> Self {
        IDENTITY
    }
}

impl Coef {
    /// Analog (n0 + n1 s + n2 s^2) / (d0 + d1 s + d2 s^2) through s = k (1 - z^-1) / (1 + z^-1).
    pub fn bilinear(n: [f32; 3], d: [f32; 3], k: f32) -> Self {
        let k2 = k * k;
        let r = 1.0 / (d[0] + d[1] * k + d[2] * k2);
        Coef {
            b0: (n[0] + n[1] * k + n[2] * k2) * r,
            b1: 2.0 * (n[0] - n[2] * k2) * r,
            b2: (n[0] - n[1] * k + n[2] * k2) * r,
            a1: 2.0 * (d[0] - d[2] * k2) * r,
            a2: (d[0] - d[1] * k + d[2] * k2) * r,
        }
    }
}

/// Bilinear prewarp factor that maps the analog corner 1 rad/s onto `f` Hz.
pub fn prewarp(f: f32, fs: f32) -> f32 {
    1.0 / (PI * f / fs).tan()
}

/// Butterworth 4th order as two (cos theta) values; Linkwitz-Riley 8th order is this twice.
pub const BW4_COS: [f32; 2] = [0.923_879_5, 0.382_683_43]; // cos(pi/8), cos(3pi/8)

pub fn lowpass(c: f32, k: f32) -> Coef {
    Coef::bilinear([1.0, 0.0, 0.0], [1.0, 2.0 * c, 1.0], k)
}

pub fn highpass(c: f32, k: f32) -> Coef {
    Coef::bilinear([0.0, 0.0, 1.0], [1.0, 2.0 * c, 1.0], k)
}

#[cfg(test)]
/// One section of LSP's Butterworth-type shelf: gain fg^2 below the corner, 1/fg^2 above (low shelf).
pub fn lo_shelf(fg: f32, c: f32, k: f32) -> Coef {
    let r = 1.0 / fg;
    Coef::bilinear([fg, 2.0 * c, r], [r, 2.0 * c, fg], k)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mag(c: &Coef, f: f32, fs: f32) -> f32 {
        let w = 2.0 * PI * f / fs;
        let (cw, sw, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
        let nr = c.b0 + c.b1 * cw + c.b2 * c2;
        let ni = -(c.b1 * sw + c.b2 * s2);
        let dr = 1.0 + c.a1 * cw + c.a2 * c2;
        let di = -(c.a1 * sw + c.a2 * s2);
        ((nr * nr + ni * ni) / (dr * dr + di * di)).sqrt()
    }

    #[test]
    fn lr8_crossover_is_minus_6_db_at_corner_and_shelves_reach_their_gain() {
        let (fs, fc) = (48000.0, 1000.0);
        let k = prewarp(fc, fs);
        let lp: f32 = BW4_COS
            .iter()
            .map(|&c| mag(&lowpass(c, k), fc, fs).powi(2))
            .product();
        assert!(
            (20.0 * lp.log10() + 6.02).abs() < 0.01,
            "{}",
            20.0 * lp.log10()
        );
        let g = 0.1f32; // -20 dB low shelf, four sections plus sqrt(g) as LSP builds it
        let fg = g.powf(1.0 / 16.0);
        let sh = |f| {
            g.sqrt()
                * [BW4_COS[0], BW4_COS[0], BW4_COS[1], BW4_COS[1]]
                    .iter()
                    .map(|&c| mag(&lo_shelf(fg, c, k), f, fs))
                    .product::<f32>()
        };
        assert!((20.0 * sh(20.0).log10() + 20.0).abs() < 0.05);
        assert!((20.0 * sh(20000.0).log10()).abs() < 0.05);
        assert!((20.0 * sh(fc).log10() + 10.0).abs() < 0.05);
    }
}
