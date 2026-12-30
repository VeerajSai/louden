//! libm functions without std: the same C library calls std makes.

#[link(name = "m")]
unsafe extern "C" {
    safe fn expf(x: f32) -> f32;
    safe fn logf(x: f32) -> f32;
    safe fn log10f(x: f32) -> f32;
    safe fn powf(x: f32, y: f32) -> f32;
    safe fn tanf(x: f32) -> f32;
    safe fn roundf(x: f32) -> f32;
    safe fn sin(x: f64) -> f64;
    safe fn sqrt(x: f64) -> f64;
}

pub trait Math {
    fn exp(self) -> f32;
    fn ln(self) -> f32;
    fn log10(self) -> f32;
    fn powf(self, y: f32) -> f32;
    fn tan(self) -> f32;
    fn round(self) -> f32;
}

impl Math for f32 {
    fn exp(self) -> f32 {
        expf(self)
    }
    fn ln(self) -> f32 {
        logf(self)
    }
    fn log10(self) -> f32 {
        log10f(self)
    }
    fn powf(self, y: f32) -> f32 {
        powf(self, y)
    }
    fn tan(self) -> f32 {
        tanf(self)
    }
    fn round(self) -> f32 {
        roundf(self)
    }
}

pub trait Math64 {
    fn sin(self) -> f64;
    fn sqrt(self) -> f64;
}

impl Math64 for f64 {
    fn sin(self) -> f64 {
        sin(self)
    }
    fn sqrt(self) -> f64 {
        sqrt(self)
    }
}
