#[cfg(not(test))] // std has these as methods
use crate::math::Math;

/// A control port: the same names are used by the LADSPA plugin, the CLI `--set` and PipeWire configs.
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub name: &'static str,
    pub min: f32,
    pub max: f32,
    pub def: f32,
    pub toggle: bool,
}

pub const fn port(name: &'static str, min: f32, max: f32, def: f32) -> Spec {
    Spec {
        name,
        min,
        max,
        def,
        toggle: false,
    }
}

pub const fn toggle(name: &'static str, def: f32) -> Spec {
    Spec {
        name,
        min: 0.0,
        max: 1.0,
        def,
        toggle: true,
    }
}

pub fn find(specs: &[Spec], name: &str) -> Option<usize> {
    specs.iter().position(|s| s.name == name)
}

pub fn defaults<const N: usize>(specs: &[Spec; N]) -> [f32; N] {
    core::array::from_fn(|i| specs[i].def)
}

/// One bad sample would stay in the filter states until a restart: NaN is dropped, the rest held to +-64 (+36 dBFS).
#[inline(always)]
pub fn finite(x: f32) -> f32 {
    if x.abs() <= 64.0 {
        x
    } else if x.is_nan() {
        0.0
    } else {
        64f32.copysign(x)
    }
}

pub fn db(x: f32) -> f32 {
    10f32.powf(x / 20.0)
}
