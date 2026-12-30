//! Minimal 8-lane f32 vector, chosen at runtime: AVX2 + FMA, or plain arrays that also run on any older CPU.
//! Every method is `inline(always)`, so it takes the target features of the `process` entry point it ends up in.

#[derive(Clone, Copy, Default)]
#[repr(C, align(32))]
pub struct A8(pub [f32; 8]);

pub trait Simd: Copy {
    fn load(a: &[f32; 8]) -> Self;
    fn store(self, a: &mut [f32; 8]);
    fn splat(x: f32) -> Self;
    /// [l, l, l, l, r, r, r, r]
    fn pair(l: f32, r: f32) -> Self;
    fn add(self, b: Self) -> Self;
    fn sub(self, b: Self) -> Self;
    fn mul(self, b: Self) -> Self;
    fn div(self, b: Self) -> Self;
    fn max(self, b: Self) -> Self;
    /// self * b + c
    fn fma(self, b: Self, c: Self) -> Self;
    /// c - self * b
    fn fnma(self, b: Self, c: Self) -> Self;
    fn xor(self, b: Self) -> Self;
    fn abs(self) -> Self;
    /// lanes where self < b take t, else f
    fn lt_select(self, b: Self, t: Self, f: Self) -> Self;
    fn min(self, b: Self) -> Self;
    /// Each half moves up one lane, the top one wraps around: [s3, s0, s1, s2, s7, s4, s5, s6].
    fn rotate(self) -> Self;
    /// First lane of each half from p, the others from self.
    fn first_from(self, p: Self) -> Self;
    /// Scalar a * b + c
    fn madd(a: f32, b: f32, c: f32) -> f32;
}

#[cfg(target_arch = "x86_64")]
mod avx {
    use super::Simd;
    use core::arch::x86_64::*;

    #[derive(Clone, Copy)]
    #[repr(transparent)]
    pub struct Avx(__m256);

    // SAFETY (whole impl): only used below `process` entry points that were picked after `has_avx2_fma()`.
    impl Simd for Avx {
        #[inline(always)]
        fn load(a: &[f32; 8]) -> Self {
            unsafe { Avx(_mm256_loadu_ps(a.as_ptr())) }
        }
        #[inline(always)]
        fn store(self, a: &mut [f32; 8]) {
            unsafe { _mm256_storeu_ps(a.as_mut_ptr(), self.0) }
        }
        #[inline(always)]
        fn splat(x: f32) -> Self {
            unsafe { Avx(_mm256_set1_ps(x)) }
        }
        #[inline(always)]
        fn pair(l: f32, r: f32) -> Self {
            unsafe { Avx(_mm256_set_m128(_mm_set1_ps(r), _mm_set1_ps(l))) }
        }
        #[inline(always)]
        fn add(self, b: Self) -> Self {
            unsafe { Avx(_mm256_add_ps(self.0, b.0)) }
        }
        #[inline(always)]
        fn sub(self, b: Self) -> Self {
            unsafe { Avx(_mm256_sub_ps(self.0, b.0)) }
        }
        #[inline(always)]
        fn mul(self, b: Self) -> Self {
            unsafe { Avx(_mm256_mul_ps(self.0, b.0)) }
        }
        #[inline(always)]
        fn div(self, b: Self) -> Self {
            unsafe { Avx(_mm256_div_ps(self.0, b.0)) }
        }
        #[inline(always)]
        fn max(self, b: Self) -> Self {
            unsafe { Avx(_mm256_max_ps(self.0, b.0)) }
        }
        #[inline(always)]
        fn fma(self, b: Self, c: Self) -> Self {
            unsafe { Avx(_mm256_fmadd_ps(self.0, b.0, c.0)) }
        }
        #[inline(always)]
        fn fnma(self, b: Self, c: Self) -> Self {
            unsafe { Avx(_mm256_fnmadd_ps(self.0, b.0, c.0)) }
        }
        #[inline(always)]
        fn xor(self, b: Self) -> Self {
            unsafe { Avx(_mm256_xor_ps(self.0, b.0)) }
        }
        #[inline(always)]
        fn abs(self) -> Self {
            unsafe { Avx(_mm256_andnot_ps(_mm256_set1_ps(-0.0), self.0)) }
        }
        #[inline(always)]
        fn lt_select(self, b: Self, t: Self, f: Self) -> Self {
            unsafe { Avx(_mm256_blendv_ps(f.0, t.0, _mm256_cmp_ps::<_CMP_LT_OQ>(self.0, b.0))) }
        }
        #[inline(always)]
        fn min(self, b: Self) -> Self {
            unsafe { Avx(_mm256_min_ps(self.0, b.0)) }
        }
        #[inline(always)]
        fn rotate(self) -> Self {
            unsafe { Avx(_mm256_permute_ps::<0b10_01_00_11>(self.0)) }
        }
        #[inline(always)]
        fn first_from(self, p: Self) -> Self {
            unsafe { Avx(_mm256_blend_ps::<0b0001_0001>(self.0, p.0)) }
        }
        #[inline(always)]
        fn madd(a: f32, b: f32, c: f32) -> f32 {
            unsafe { _mm_cvtss_f32(_mm_fmadd_ss(_mm_set_ss(a), _mm_set_ss(b), _mm_set_ss(c))) }
        }
    }

    pub fn has_avx2_fma() -> bool {
        let id = __cpuid(0);
        let c = __cpuid(1).ecx;
        // FMA, OSXSAVE, AVX, then the OS saving the ymm registers, then AVX2
        let need = 1 << 12 | 1 << 27 | 1 << 28;
        // SAFETY: xgetbv is only reached when OSXSAVE is set.
        id.eax >= 7 && c & need == need && unsafe { xcr0() } & 6 == 6 && __cpuid_count(7, 0).ebx & 1 << 5 != 0
    }

    #[target_feature(enable = "xsave")]
    unsafe fn xcr0() -> u64 {
        unsafe { _xgetbv(0) }
    }
}
#[cfg(target_arch = "x86_64")]
pub use avx::{Avx, has_avx2_fma};

#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct Plain(A8);

impl Plain {
    #[inline(always)]
    fn zip(self, b: Self, f: impl Fn(f32, f32) -> f32) -> Self {
        Plain(A8(core::array::from_fn(|i| f(self.0.0[i], b.0.0[i]))))
    }
}

impl Simd for Plain {
    #[inline(always)]
    fn load(a: &[f32; 8]) -> Self {
        Plain(A8(*a))
    }
    #[inline(always)]
    fn store(self, a: &mut [f32; 8]) {
        *a = self.0.0
    }
    #[inline(always)]
    fn splat(x: f32) -> Self {
        Plain(A8([x; 8]))
    }
    #[inline(always)]
    fn pair(l: f32, r: f32) -> Self {
        Plain(A8([l, l, l, l, r, r, r, r]))
    }
    #[inline(always)]
    fn add(self, b: Self) -> Self {
        self.zip(b, |a, b| a + b)
    }
    #[inline(always)]
    fn sub(self, b: Self) -> Self {
        self.zip(b, |a, b| a - b)
    }
    #[inline(always)]
    fn mul(self, b: Self) -> Self {
        self.zip(b, |a, b| a * b)
    }
    #[inline(always)]
    fn div(self, b: Self) -> Self {
        self.zip(b, |a, b| a / b)
    }
    #[inline(always)]
    fn max(self, b: Self) -> Self {
        self.zip(b, |a, b| if a > b { a } else { b })
    }
    #[inline(always)]
    fn fma(self, b: Self, c: Self) -> Self {
        self.mul(b).add(c)
    }
    #[inline(always)]
    fn fnma(self, b: Self, c: Self) -> Self {
        c.sub(self.mul(b))
    }
    #[inline(always)]
    fn xor(self, b: Self) -> Self {
        self.zip(b, |a, b| f32::from_bits(a.to_bits() ^ b.to_bits()))
    }
    #[inline(always)]
    fn abs(self) -> Self {
        Plain(A8(self.0.0.map(f32::abs)))
    }
    #[inline(always)]
    fn lt_select(self, b: Self, t: Self, f: Self) -> Self {
        Plain(A8(core::array::from_fn(|i| if self.0.0[i] < b.0.0[i] { t.0.0[i] } else { f.0.0[i] })))
    }
    #[inline(always)]
    fn min(self, b: Self) -> Self {
        self.zip(b, |a, b| if a < b { a } else { b })
    }
    #[inline(always)]
    fn rotate(self) -> Self {
        let s = self.0.0;
        Plain(A8([s[3], s[0], s[1], s[2], s[7], s[4], s[5], s[6]]))
    }
    #[inline(always)]
    fn first_from(self, p: Self) -> Self {
        let (mut s, p) = (self.0.0, p.0.0);
        (s[0], s[4]) = (p[0], p[4]);
        Plain(A8(s))
    }
    #[inline(always)]
    fn madd(a: f32, b: f32, c: f32) -> f32 {
        a * b + c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[inline(always)]
    fn ops<V: Simd>() {
        let a = V::load(&[1., 2., 3., 4., 5., 6., 7., 8.]);
        let mut o = [0f32; 8];
        a.rotate().store(&mut o);
        assert_eq!(o, [4., 1., 2., 3., 8., 5., 6., 7.]);
        a.rotate().first_from(V::splat(9.0)).store(&mut o);
        assert_eq!(o, [9., 1., 2., 3., 9., 5., 6., 7.]);
        a.fnma(V::splat(2.0), V::splat(1.0)).store(&mut o);
        assert_eq!(o[1], -3.0);
        V::splat(-1.0).lt_select(a, V::splat(5.0), V::splat(6.0)).store(&mut o);
        assert_eq!(o, [5.0; 8]);
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    fn ops_avx() {
        ops::<Avx>()
    }

    #[test]
    fn shift_and_ops() {
        ops::<Plain>();
        #[cfg(target_arch = "x86_64")]
        if has_avx2_fma() {
            assert!(std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma"));
            unsafe { ops_avx() }
        }
    }
}
