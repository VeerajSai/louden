//! Flush-to-zero / denormals-are-zero for the duration of a process call.

pub struct FtzGuard(#[allow(dead_code)] u32);

impl FtzGuard {
    #[inline(always)]
    pub fn new() -> Self {
        #[cfg(target_arch = "x86_64")]
        {
            let mut old: u32 = 0;
            // SAFETY: stmxcsr/ldmxcsr only touch the SSE control register of this thread.
            unsafe {
                core::arch::asm!("stmxcsr [{}]", in(reg) &mut old, options(nostack));
                let new = old | 0x8040;
                core::arch::asm!("ldmxcsr [{}]", in(reg) &new, options(nostack, readonly));
            }
            FtzGuard(old)
        }
        #[cfg(not(target_arch = "x86_64"))]
        FtzGuard(0)
    }
}

impl Default for FtzGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for FtzGuard {
    #[inline(always)]
    fn drop(&mut self) {
        #[cfg(target_arch = "x86_64")]
        // SAFETY: restores the value saved in new().
        unsafe {
            core::arch::asm!("ldmxcsr [{}]", in(reg) &self.0, options(nostack, readonly));
        }
    }
}
