//! Delay line in one flat buffer: reads and writes are always contiguous, the history moves back to the start when
//! the end is reached. `B` is the longest block, `C` the number of channels.

use alloc::{vec, vec::Vec};

pub struct Delay<const B: usize, const C: usize> {
    b: [Vec<f32>; C],
    pos: usize,
    d: usize,
}

impl<const B: usize, const C: usize> Delay<B, C> {
    /// At least `d` frames of history, filled with `init`.
    pub fn new(d: usize, init: f32) -> Self {
        let n = 2 * d + 8 * B;
        Delay { b: core::array::from_fn(|_| vec![init; n]), pos: d, d }
    }

    /// Start the next `n` frames; returns their position for `at` and `put`.
    #[inline(always)]
    pub fn advance(&mut self, n: usize) -> usize {
        if self.pos + B > self.b[0].len() {
            for b in &mut self.b {
                b.copy_within(self.pos - self.d..self.pos, 0);
            }
            self.pos = self.d;
        }
        self.pos += n;
        self.pos - n
    }

    /// Always writes a whole block; what is past the `n` of `advance` is overwritten by the next one.
    #[inline(always)]
    pub fn put(&mut self, c: usize, p: usize, x: &[f32; B]) {
        self.b[c][p..p + B].copy_from_slice(x);
    }

    #[inline(always)]
    pub fn at<const N: usize>(&self, c: usize, p: usize) -> &[f32; N] {
        self.b[c][p..p + N].try_into().unwrap()
    }
}
