//! LADSPA wrapper. Labels: `louden_pre` (leveler, before the slider) and `louden_post` (8-band limiter +
//! true-peak limiter, after the slider and EQ).
//! Audio ports in_l, in_r, out_l, out_r; control ports named as in louden_core; output control `latency`.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::{boxed::Box, ffi::CString, vec, vec::Vec};
use core::ffi::{c_char, c_int, c_ulong, c_void};
use core::ptr;
use core::sync::atomic::{AtomicPtr, AtomicU64, Ordering};

use louden_core::params::Spec;
use louden_core::post::{self, Post};
use louden_core::pre::{self, Pre};

const IN: c_int = 1;
const OUT: c_int = 2;
const CONTROL: c_int = 4;
const AUDIO: c_int = 8;
const BELOW: c_int = 1;
const ABOVE: c_int = 2;
const TOGGLED: c_int = 4;
const D_MIN: c_int = 0x40;
const D_LOW: c_int = 0x80;
const D_MID: c_int = 0xC0;
const D_HIGH: c_int = 0x100;
const D_MAX: c_int = 0x140;
const D_0: c_int = 0x200;
const D_1: c_int = 0x240;
const INPLACE_BROKEN: c_int = 2;
const HARD_RT: c_int = 4;

#[repr(C)]
#[derive(Clone, Copy)]
struct Hint {
    desc: c_int,
    lower: f32,
    upper: f32,
}

#[repr(C)]
struct Descriptor {
    unique_id: c_ulong,
    label: *const c_char,
    properties: c_int,
    name: *const c_char,
    maker: *const c_char,
    copyright: *const c_char,
    port_count: c_ulong,
    port_descriptors: *const c_int,
    port_names: *const *const c_char,
    port_range_hints: *const Hint,
    implementation_data: *mut c_void,
    instantiate: unsafe extern "C" fn(*const Descriptor, c_ulong) -> *mut c_void,
    connect_port: unsafe extern "C" fn(*mut c_void, c_ulong, *mut f32),
    activate: Option<unsafe extern "C" fn(*mut c_void)>,
    run: unsafe extern "C" fn(*mut c_void, c_ulong),
    run_adding: Option<unsafe extern "C" fn(*mut c_void, c_ulong)>,
    set_run_adding_gain: Option<unsafe extern "C" fn(*mut c_void, f32)>,
    deactivate: Option<unsafe extern "C" fn(*mut c_void)>,
    cleanup: unsafe extern "C" fn(*mut c_void),
}

// SAFETY: the descriptor only holds pointers to leaked, immutable data.
unsafe impl Send for Descriptor {}
unsafe impl Sync for Descriptor {}

/// LADSPA defaults can only sit at 0/25/50/75/100% of the range, so pick an upper bound that puts the
/// default exactly on one of those points, as close to the intended range as possible.
fn hint(s: &Spec) -> Hint {
    if s.toggle {
        return Hint { desc: TOGGLED | if s.def >= 0.5 { D_1 } else { D_0 }, lower: 0.0, upper: 1.0 };
    }
    let (lo, d) = (s.min, s.def);
    if d == lo {
        return Hint { desc: BELOW | ABOVE | D_MIN, lower: lo, upper: s.max };
    }
    if d == s.max {
        return Hint { desc: BELOW | ABOVE | D_MAX, lower: lo, upper: s.max };
    }
    let cands = [(D_MID, 2.0 * d - lo), (D_LOW, 4.0 * d - 3.0 * lo), (D_HIGH, (4.0 * d - lo) / 3.0)];
    let (desc, upper) = cands.into_iter().min_by(|a, b| (a.1 - s.max).abs().total_cmp(&(b.1 - s.max).abs())).unwrap();
    Hint { desc: BELOW | ABOVE | desc, lower: lo, upper }
}

fn leak_str(s: &str) -> *const c_char {
    CString::new(s).unwrap().into_raw()
}

const AUDIO_PORTS: [(&str, c_int); 4] = [("in_l", IN), ("in_r", IN), ("out_l", OUT), ("out_r", OUT)];

fn build<S: Stage>(id: c_ulong, label: &str, name: &str) -> Descriptor {
    let specs = S::PORTS;
    let mut descs: Vec<c_int> = AUDIO_PORTS.iter().map(|&(_, d)| d | AUDIO).collect();
    let mut names: Vec<*const c_char> = AUDIO_PORTS.iter().map(|&(n, _)| leak_str(n)).collect();
    let mut hints = vec![Hint { desc: 0, lower: 0.0, upper: 0.0 }; 4];
    for s in specs {
        descs.push(IN | CONTROL);
        names.push(leak_str(s.name));
        hints.push(hint(s));
    }
    descs.push(OUT | CONTROL);
    names.push(leak_str("latency"));
    hints.push(Hint { desc: BELOW, lower: 0.0, upper: 0.0 });
    Descriptor {
        unique_id: id,
        label: leak_str(label),
        properties: INPLACE_BROKEN | HARD_RT,
        name: leak_str(name),
        maker: leak_str("Louden"),
        copyright: leak_str("LGPL-3.0-or-later"),
        port_count: descs.len() as c_ulong,
        port_descriptors: descs.leak().as_ptr(),
        port_names: names.leak().as_ptr(),
        port_range_hints: hints.leak().as_ptr(),
        implementation_data: ptr::null_mut(),
        instantiate: instantiate::<S>,
        connect_port: connect_port::<S>,
        activate: Some(activate::<S>),
        run: run::<S>,
        run_adding: None,
        set_run_adding_gain: None,
        deactivate: None,
        cleanup: cleanup::<S>,
    }
}

trait Stage: Sized {
    const PORTS: &'static [Spec];
    fn new(fs: f32) -> Self;
    fn params(&mut self) -> &mut [f32];
    fn latency(&self) -> usize;
    fn memory(&self) -> Option<[f32; 2]> {
        None
    }
    fn recall(&mut self, _: [f32; 2]) {}
    fn process(&mut self, inl: &[f32], inr: &[f32], outl: &mut [f32], outr: &mut [f32]);
}

macro_rules! stage {
    ($t:ty, $ports:expr $(, $memory:item $recall:item)?) => {
        impl Stage for $t {
            const PORTS: &'static [Spec] = &$ports;
            fn new(fs: f32) -> Self {
                <$t>::new(fs)
            }
            fn params(&mut self) -> &mut [f32] {
                &mut self.params
            }
            fn latency(&self) -> usize {
                <$t>::latency(self)
            }
            $($memory $recall)?
            fn process(&mut self, a: &[f32], b: &[f32], c: &mut [f32], d: &mut [f32]) {
                <$t>::process(self, a, b, c, d)
            }
        }
    };
}
stage!(Post, post::PORTS);
stage!(
    Pre,
    pre::PORTS,
    fn memory(&self) -> Option<[f32; 2]> {
        Pre::memory(self)
    }
    fn recall(&mut self, m: [f32; 2]) {
        Pre::recall(self, m)
    }
);

/// The auto volume of the last instance. PipeWire resets the plugin when playback stops for a moment, also when skipping
/// in a video, and replaces it after a longer pause; without this the volume would start from zero again each time.
static MEMORY: AtomicU64 = AtomicU64::new(0);

fn remember<S: Stage>(st: &S) {
    if let Some([a, b]) = st.memory() {
        MEMORY.store((a.to_bits() as u64) << 32 | b.to_bits() as u64, Ordering::Relaxed);
    }
}

fn start<S: Stage>(fs: f32) -> S {
    let mut st = S::new(fs);
    let m = MEMORY.load(Ordering::Relaxed);
    if m != 0 {
        st.recall([f32::from_bits((m >> 32) as u32), f32::from_bits(m as u32)]);
    }
    st
}

struct Instance<S> {
    fs: f32,
    st: S,
    audio: [*mut f32; 4],
    ctl: Vec<*mut f32>,
    latency: *mut f32,
}

impl<S: Stage> Instance<S> {
    fn report_latency(&self) {
        if !self.latency.is_null() {
            // SAFETY: the host connected this port to a valid float.
            unsafe { *self.latency = self.st.latency() as f32 }
        }
    }
}

unsafe extern "C" fn instantiate<S: Stage>(_: *const Descriptor, sr: c_ulong) -> *mut c_void {
    let fs = sr as f32;
    let i = Instance::<S> { fs, st: start(fs), audio: [ptr::null_mut(); 4], ctl: vec![ptr::null_mut(); S::PORTS.len()], latency: ptr::null_mut() };
    Box::into_raw(Box::new(i)) as *mut c_void
}

unsafe extern "C" fn connect_port<S: Stage>(h: *mut c_void, port: c_ulong, data: *mut f32) {
    // SAFETY: h comes from instantiate::<S>.
    let i = unsafe { &mut *(h as *mut Instance<S>) };
    let (p, np) = (port as usize, S::PORTS.len());
    match p {
        0..4 => i.audio[p] = data,
        _ if p - 4 < np => i.ctl[p - 4] = data,
        _ if p - 4 == np => {
            i.latency = data;
            i.report_latency();
        }
        _ => {}
    }
}

unsafe extern "C" fn activate<S: Stage>(h: *mut c_void) {
    // SAFETY: h comes from instantiate::<S>.
    let i = unsafe { &mut *(h as *mut Instance<S>) };
    remember(&i.st);
    let mut st: S = start(i.fs);
    st.params().copy_from_slice(i.st.params());
    i.st = st;
    i.report_latency();
}

unsafe extern "C" fn run<S: Stage>(h: *mut c_void, n: c_ulong) {
    // SAFETY: h comes from instantiate::<S>; the host guarantees connected buffers of n samples that do not
    // alias (INPLACE_BROKEN) and valid control port floats.
    unsafe {
        let i = &mut *(h as *mut Instance<S>);
        let params = i.st.params();
        for (k, &c) in i.ctl.iter().enumerate() {
            if !c.is_null() {
                params[k] = *c;
            }
        }
        if i.audio.iter().any(|p| p.is_null()) {
            return;
        }
        let n = n as usize;
        let inl = core::slice::from_raw_parts(i.audio[0], n);
        let inr = core::slice::from_raw_parts(i.audio[1], n);
        let outl = core::slice::from_raw_parts_mut(i.audio[2], n);
        let outr = core::slice::from_raw_parts_mut(i.audio[3], n);
        i.st.process(inl, inr, outl, outr);
        i.report_latency();
    }
}

unsafe extern "C" fn cleanup<S: Stage>(h: *mut c_void) {
    // SAFETY: h comes from instantiate::<S> and is not used after cleanup.
    let i: Box<Instance<S>> = unsafe { Box::from_raw(h as *mut Instance<S>) };
    remember(&i.st);
}

static DESCS: AtomicPtr<[Descriptor; 2]> = AtomicPtr::new(ptr::null_mut());

/// # Safety
/// LADSPA entry point; returns null past the last plugin.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ladspa_descriptor(index: c_ulong) -> *const c_void {
    let mut d = DESCS.load(Ordering::Acquire);
    if d.is_null() {
        let new = Box::into_raw(Box::new([
            build::<Post>(0x4C4402, "louden_post", "Louden post: band limiter + true-peak limiter"),
            build::<Pre>(0x4C4401, "louden_pre", "Louden pre: auto volume"),
        ]));
        // two threads asking first at the same time: the second copy is simply leaked
        d = DESCS.compare_exchange(ptr::null_mut(), new, Ordering::AcqRel, Ordering::Acquire).map_or_else(|d| d, |_| new);
    }
    // SAFETY: never freed or changed once published.
    unsafe { &*d }.get(index as usize).map_or(ptr::null(), |d| d as *const Descriptor as *const c_void)
}

/// The host's C allocator, so the library does not have to carry Rust's std.
#[cfg(not(test))]
mod rt {
    use core::alloc::{GlobalAlloc, Layout};
    use core::ffi::c_void;

    #[link(name = "c")]
    unsafe extern "C" {
        fn aligned_alloc(align: usize, size: usize) -> *mut c_void;
        fn free(p: *mut c_void);
        fn abort() -> !;
    }

    struct Libc;
    // SAFETY: aligned_alloc and free meet the GlobalAlloc contract; Layout alignments are powers of two.
    unsafe impl GlobalAlloc for Libc {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            let a = l.align().max(16);
            unsafe { aligned_alloc(a, l.size().next_multiple_of(a)) as *mut u8 }
        }
        unsafe fn dealloc(&self, p: *mut u8, _: Layout) {
            unsafe { free(p as *mut c_void) }
        }
    }
    #[global_allocator]
    static A: Libc = Libc;

    #[panic_handler]
    fn panic(_: &core::panic::PanicInfo) -> ! {
        unsafe { abort() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ladspa_defaults_land_exactly() {
        for s in post::PORTS.iter().chain(pre::PORTS.iter()) {
            let h = hint(s);
            let d = match h.desc & 0x3C0 {
                D_MIN => h.lower,
                D_MAX => h.upper,
                D_MID => 0.5 * (h.lower + h.upper),
                D_LOW => 0.75 * h.lower + 0.25 * h.upper,
                D_HIGH => 0.25 * h.lower + 0.75 * h.upper,
                D_0 => 0.0,
                D_1 => 1.0,
                _ => f32::NAN,
            };
            assert!((d - s.def).abs() < 1e-4 * s.def.abs().max(1.0), "{} {} vs {}", s.name, d, s.def);
        }
    }
}
