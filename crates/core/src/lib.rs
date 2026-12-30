//! Louden stages. Allocation happens only in constructors; `process` paths never allocate, lock or log.
#![no_std]

extern crate alloc;
#[cfg(test)]
#[macro_use]
extern crate std;

pub mod biquad;
pub mod leveler;
#[cfg(not(test))]
mod math;
pub mod mxcsr;
pub mod params;
pub mod post;
pub mod pre;
pub mod reg;
pub mod ring;
pub mod simd;
pub mod tplim;

/// True when the AVX2 + FMA path can run. `LOUDEN_FORCE_SCALAR=1` turns it off.
fn use_avx() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        unsafe extern "C" {
            fn getenv(name: *const core::ffi::c_char) -> *const core::ffi::c_char;
        }
        // SAFETY: a valid C string; the result is only compared with null.
        simd::has_avx2_fma() && unsafe { getenv(c"LOUDEN_FORCE_SCALAR".as_ptr()) }.is_null()
    }
    #[cfg(not(target_arch = "x86_64"))]
    false
}
