//! Slice data written by the decoder's own parser: while a [`Picker`] is set for the thread,
//! every bin the parser asks the arithmetic decoder for is drawn at random instead, coded with
//! the arithmetic encoder and handed to the parser, which goes on as if it had read it. The
//! parser asks only for bins the syntax allows, so what comes out is a slice segment any decoder
//! can read, with every tool the parser knows. A mistake in the parser would be written into
//! the stream: the comparison with another decoder is what finds it.

use std::cell::RefCell;

use super::{Encoder, Random, Writer};
use crate::cabac::{CONTEXTS, Contexts, ctx};
use crate::inter::{CHROMA, LUMA};

/// More bytes than the samples of any PCM coding unit take: 32x32 at 10 bits, 4:2:0.
const PCM_BYTES: usize = 32 * 32 * 3 / 2 * 10 / 8;

/// Which bin before termination the parser asks for next (9.3.2.5): it checks its data at the
/// end of a coding tree unit, then reads whether the segment ends, then, where a substream
/// does, that bit; any other is `pcm_flag`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    Segment,
    Substream,
    Pcm,
}

/// Draws one slice segment's bins and codes them.
#[derive(Debug)]
pub(super) struct Picker {
    enc: Encoder,
    random: Random,
    /// How many times in a thousand a bin of each context is 1.
    odds: [u64; CONTEXTS],
    /// Coding tree units still to come after the one being written.
    units_left: usize,
    /// How many coding units in a hundred that may be PCM are.
    pcm: u64,
    /// Whether PCM samples are the steepest pattern instead of noise.
    steep: bool,
    ending: Ending,
    /// The context of the last bin that had one, which tells what the bypass bins after it are.
    last: usize,
    /// How many more ones a run of bypass bins may hold; None between runs.
    ones_left: Option<u64>,
    /// PCM samples handed out, of which the parser will say how many bytes it took.
    samples: Option<&'static [u8]>,
    /// Whether the engine has started.
    started: bool,
    /// Where the substreams after the first start.
    pub(super) entries: Vec<usize>,
}

thread_local! {
    static PICKER: RefCell<Option<Picker>> = const { RefCell::new(None) };
}

impl Picker {
    /// A picker for a segment of `units` coding tree units.
    pub(super) fn new(random: Random, units: usize, odds: [u64; CONTEXTS], pcm: u64) -> Self {
        Self {
            enc: Encoder::new(Writer::default(), [0; CONTEXTS]),
            random,
            odds,
            units_left: units - 1,
            pcm,
            steep: false,
            ending: Ending::Pcm,
            last: 0,
            ones_left: None,
            samples: None,
            started: false,
            entries: Vec::new(),
        }
    }

    /// Makes every block PCM of the least size, 8x8 at 8 bits, whose samples are 255 where the
    /// signs of the filter for half a sample agree across and down, and 0 elsewhere: that
    /// filter both ways then gives the most it can, more than 16 bits hold.
    pub(super) fn steep(&mut self) {
        self.odds[ctx::SPLIT_CU..ctx::SPLIT_CU + 3].fill(1000);
        self.odds[ctx::PART_MODE] = 1000;
        (self.pcm, self.steep) = (100, true);
    }

    /// Runs `parse` with this picker answering the parser; gives the picker back, and the
    /// slice data written.
    pub(super) fn run(self, parse: impl FnOnce()) -> (Self, Vec<u8>) {
        PICKER.set(Some(self));
        parse();
        let mut picker = PICKER.take().expect("the picker set above");
        let data = std::mem::take(&mut picker.enc.out.bytes);
        (picker, data)
    }

    /// The most ones a run of bypass bins may hold, so what they code stays in the range
    /// H.265 gives it: short ones mostly, as a long one is a huge level or vector.
    fn longest(&mut self) -> u64 {
        let rare = self.random.one_in(60);
        match self.last {
            // cu_qp_delta_abs: at most 25.
            ctx::CU_QP_DELTA.. if self.last < ctx::CU_QP_DELTA + 2 => 2,
            _ if rare => 10,
            ctx::MVD_GREATER1 => 1 + self.random.below(5),
            _ => 1 + self.random.below(3),
        }
    }

    fn bypass(&mut self) -> bool {
        let left = match self.ones_left {
            Some(n) => n,
            None => self.longest(),
        };
        let bin = left > 0 && self.random.one_in(2);
        self.ones_left = bin.then(|| left - 1);
        self.enc.bypass(bin);
        bin
    }

    fn terminate(&mut self) -> bool {
        let bin = match self.ending {
            Ending::Segment => self.units_left == 0,
            Ending::Substream => true,
            Ending::Pcm => self.random.below(100) < self.pcm,
        };
        if self.ending == Ending::Segment && !bin {
            self.units_left -= 1;
            self.ending = Ending::Substream;
        } else {
            self.ending = Ending::Pcm;
        }
        self.enc.terminate(bin);
        bin
    }
}

/// `f` of the thread's picker, if one is set.
fn with<T>(f: impl FnOnce(&mut Picker) -> T) -> Option<T> {
    PICKER.with_borrow_mut(|p| p.as_mut().map(f))
}

/// The engine starts, at byte `at` of the data: with the segment, after PCM samples or where a
/// substream does. Says whether a picker is set.
pub(crate) fn start(at: usize) -> bool {
    with(|p| {
        if let Some(samples) = p.samples.take() {
            for &b in &samples[..at] {
                p.enc.out.put(u64::from(b), 8);
            }
        } else if p.started {
            p.entries.push(p.enc.out.bytes.len());
        }
        p.started = true;
        p.enc.restart();
    })
    .is_some()
}

/// The next bin with context `at` of `contexts`, which it adapts.
pub(crate) fn decision(contexts: &mut Contexts, at: usize) -> Option<bool> {
    with(|p| {
        let bin = p.random.below(1000) < p.odds[at];
        p.enc.contexts = *contexts;
        p.enc.decision(at, bin);
        *contexts = p.enc.contexts;
        (p.last, p.ones_left, p.ending) = (at, None, Ending::Pcm);
        bin
    })
}

/// The next bypass bin.
pub(crate) fn bypass() -> Option<bool> {
    with(Picker::bypass)
}

/// The next `n` bypass bins, as a number.
pub(crate) fn bypass_bits(n: u32) -> Option<u32> {
    with(|p| {
        let value = p.random.below(1 << n);
        p.enc.bypass_bits(value, n);
        p.ones_left = None;
        value as u32
    })
}

/// The next bin before termination.
pub(crate) fn terminate() -> Option<bool> {
    with(Picker::terminate)
}

/// The end of a coding tree unit. Says whether a picker is set.
pub(crate) fn unit_ends() -> bool {
    with(|p| p.ending = Ending::Segment).is_some()
}

/// Bytes for a PCM coding unit's samples, noise or all alike; the engine then starts again
/// after those taken.
pub(crate) fn samples() -> Option<&'static [u8]> {
    with(|p| {
        if p.steep {
            let bytes: &'static [u8] = steepest().leak();
            p.samples = Some(bytes);
            return bytes;
        }
        let flat = p.random.one_in(2).then(|| p.random.next() as u8);
        let bytes: Vec<u8> = (0..PCM_BYTES)
            .map(|_| flat.unwrap_or_else(|| (p.random.next() >> 20) as u8))
            .collect();
        // The parser keeps the slice data for as long as it likes; these few bytes stay until
        // the tests end.
        let bytes: &'static [u8] = bytes.leak();
        p.samples = Some(bytes);
        bytes
    })
}

/// The samples [`Picker::steep`] describes, luma's and then chroma's.
fn steepest() -> Vec<u8> {
    let block = |filter: &[i32]| -> Vec<u8> {
        let up = |i: usize| filter[i] > 0;
        let at = |i: usize| {
            if up(i / filter.len()) == up(i % filter.len()) {
                255
            } else {
                0
            }
        };
        (0..filter.len() * filter.len()).map(at).collect()
    };
    let chroma = block(&CHROMA[4][2..6]);
    [block(&LUMA[2]), chroma.clone(), chroma].concat()
}

/// Whether a picker is set.
pub(crate) fn picking() -> bool {
    with(|_| ()).is_some()
}
