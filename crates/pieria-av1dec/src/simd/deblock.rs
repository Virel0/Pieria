//! The loop filter's sample filtering (7.14.6) at eight places along an edge, with SSE4.1. The
//! steps are those of `deblock/lines.rs`, which run on any
//! [`Eight`](crate::deblock::lines::Eight); here are the lanes. The twin is the same steps on
//! arrays of eight.

use crate::deblock::lines::Job;

/// Runs `job` on the lanes of eight places.
pub(crate) fn run<J: Job>(job: J) {
    #[cfg(target_arch = "x86_64")]
    if let Some(has) = super::x86::Sse41::ask() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe { super::x86::deblock::run(job, has) };
    }
    twin(job);
}

/// [`run`] in plain Rust.
pub(crate) fn twin<J: Job>(job: J) {
    job.run::<[i16; 8]>(());
}

/// Both ways of filtering eight places of an edge, for the tests and the fuzz target.
#[cfg(any(test, feature = "twins"))]
mod both {
    use super::{run, twin};
    use crate::deblock::lines::{self, Eight, Job, filtered};

    /// The lines after the filter, the first eight turned into columns, and what was used.
    pub(crate) type Deblocked = ([[u16; 8]; 14], [[u16; 8]; 8], [bool; 3]);

    /// Filters eight places of an edge.
    struct Deblock<'a> {
        lines: &'a [[u16; 8]; 14],
        limits: [[u16; 8]; 3],
        len: usize,
        depth: u32,
        out: &'a mut Deblocked,
    }

    impl Job for Deblock<'_> {
        #[inline(always)]
        fn run<V: Eight>(self, has: V::Has) {
            let mut lines = self.lines.each_ref().map(|line| V::load(has, line));
            let [a, b, c, d, e, f, g, h, ..] = lines;
            self.out.1 = V::turned([a, b, c, d, e, f, g, h]).map(V::store);
            let [limit, blimit, thresh] = self.limits.each_ref().map(|v| V::load(has, v));
            let limits = lines::Limits {
                limit,
                blimit,
                thresh,
            };
            self.out.2 = match self.len {
                4 => filtered::<V, 4>(&mut lines, &limits, self.depth),
                6 => filtered::<V, 6>(&mut lines, &limits, self.depth),
                8 => filtered::<V, 8>(&mut lines, &limits, self.depth),
                _ => filtered::<V, 16>(&mut lines, &limits, self.depth),
            };
            self.out.0 = lines.map(V::store);
        }
    }

    /// The filter of `len` samples at the places of an edge between `lines`, whose `limit`,
    /// `blimit` and `thresh` are `limits`, with the vector code and in plain Rust.
    pub(crate) fn with_twin(
        lines: &[[u16; 8]; 14],
        limits: [[u16; 8]; 3],
        len: usize,
        depth: u32,
    ) -> [Deblocked; 2] {
        let mut both = [Deblocked::default(); 2];
        let [vector, plain] = &mut both;
        let job = |out| Deblock {
            lines,
            limits,
            len,
            depth,
            out,
        };
        run(job(vector));
        twin(job(plain));
        both
    }
}
#[cfg(feature = "twins")]
pub(crate) use both::Deblocked;
#[cfg(any(test, feature = "twins"))]
pub(crate) use both::with_twin;

#[cfg(test)]
mod tests;
