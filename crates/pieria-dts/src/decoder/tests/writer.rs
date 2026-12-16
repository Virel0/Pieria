//! A writer of DTS core frames for the tests, for what ffmpeg's encoder doesn't write:
//! transients, several subframes, Huffman-coded scale factors and bit allocation with every
//! book, every sample code book with scale factor adjustments, joint intensity and sum and
//! difference coding, dynamic range coefficients, CRC words, a DSYNC after every subsubframe,
//! the perfect reconstruction filter, the LFE channel at both factors, ADPCM prediction with
//! and without the history of the frame before, and high-frequency vector quantization. Its
//! frames carry
//! random samples from a fixed seed, so the files it writes are the same on every run.

use crate::huffman::Code;

/// Fields most significant bit first.
#[derive(Default)]
pub(super) struct Writer {
    bytes: Vec<u8>,
    bits: usize,
}

impl Writer {
    pub(super) fn put(&mut self, value: u32, n: usize) {
        for i in (0..n).rev() {
            if self.bits.is_multiple_of(8) {
                self.bytes.push(0);
            }
            let bit = (value >> i) & 1;
            *self.bytes.last_mut().unwrap() |= (bit as u8) << (7 - self.bits % 8);
            self.bits += 1;
        }
    }

    pub(super) fn code(&mut self, (len, code): Code) {
        assert!(len > 0, "a level the book has no code for");
        self.put(u32::from(code), usize::from(len));
    }

    pub(super) fn signed(&mut self, value: i32, n: usize) {
        self.put((value as u32) & ((1 << n) - 1), n);
    }
}

/// A book's index of a signed level: 0, 1, −1, 2, −2 and so on.
pub(super) fn index(level: i32) -> usize {
    if level > 0 {
        2 * level as usize - 1
    } else {
        2 * (-level) as usize
    }
}

/// A small deterministic generator.
pub(super) struct Random(u64);

impl Random {
    pub(super) fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// A number from 0 to `n` − 1.
    pub(super) fn below(&mut self, n: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % u64::from(n)) as u32
    }

    /// A number from −`m` to `m`.
    pub(super) fn around(&mut self, m: i32) -> i32 {
        self.below(2 * m as u32 + 1) as i32 - m
    }
}

/// What a crafted stream uses.
#[derive(Clone)]
pub(super) struct Spec {
    pub(super) amode: u8,
    pub(super) channels: usize,
    pub(super) lff: u8,
    pub(super) perfect: bool,
    pub(super) sum_front: bool,
    pub(super) sum_surround: bool,
    pub(super) dynamic_range: bool,
    pub(super) crc: bool,
    pub(super) sync_each: bool,
    /// Subsubframes of each subframe.
    pub(super) subframes: Vec<usize>,
    /// Active subbands, joint source (`JOINX`), `THUFF`, `SHUFF`, `BHUFF` by channel.
    pub(super) subbands: Vec<usize>,
    pub(super) joinx: Vec<u8>,
    pub(super) thuff: Vec<u8>,
    pub(super) shuff: Vec<u8>,
    pub(super) bhuff: Vec<u8>,
    /// `SEL` by channel and quantizer, and the `ADJ` index for each Huffman book chosen.
    pub(super) sel: Vec<[u8; 10]>,
    pub(super) adj: Vec<[u8; 10]>,
    /// The highest `ABITS` a subband may take.
    pub(super) top: u8,
    /// Each channel's first vector-quantized subband, `VQSUB` + 1: 32 for none.
    pub(super) vq_start: Vec<usize>,
    /// Whether subbands below `vq_start` are predicted, a third of them at random.
    pub(super) predict: bool,
    /// Whether prediction carries on from the frame before (`HFLAG`).
    pub(super) history: bool,
    /// An extension in the core frame or a substream after it.
    pub(super) extension: Option<Box<Extension>>,
    /// Whether this spec writes an extension's channels: no `SSC`, `PSC` or LFE samples.
    pub(super) extended: bool,
    /// Whether the header says the surrounds were mastered as DTS ES (`PCMR` 1, else 0).
    pub(super) es: bool,
    /// If not 0, each subband sample is silent but one in this many, at random, so that a
    /// filter bank's response to single samples can be read.
    pub(super) sparse: u32,
    /// The range 7-bit scale factor indexes (`SHUFF` 6) are drawn from, if not 48 to 72: higher
    /// for slots whose subband sample magnitudes sum past 2^22.
    pub(super) loud: Option<(i32, i32)>,
    /// `SFREQ` (table 5-5): 13 for 48 kHz, 8 for 44.1 kHz.
    pub(super) sfreq: u8,
}

/// The largest index a quantizer's samples may take: its Huffman or block levels, or its words.
pub(super) fn reach(abits: u8, sel: u8) -> i32 {
    const LEVELS: [i32; 10] = [3, 5, 7, 9, 13, 17, 25, 33, 65, 129];
    let huffman =
        abits <= 10 && usize::from(sel) < [1, 3, 3, 3, 3, 7, 7, 7, 7, 7][usize::from(abits) - 1];
    if abits <= 7 || huffman {
        let r = (LEVELS[usize::from(abits) - 1] - 1) / 2;
        // D65 has no codes for ±31 and ±32.
        if abits == 9 && sel == 3 { 30 } else { r }
    } else {
        (1 << (abits - 4)) - 1
    }
}

impl Spec {
    /// One frame from `rng`.
    pub(super) fn frame(&self, rng: &mut Random) -> Vec<u8> {
        let mut w = Writer::default();
        let blocks: usize = self.subframes.iter().sum::<usize>() * 8;
        w.put(0x7ffe_8001, 32);
        w.put(1, 1);
        w.put(31, 5);
        w.put(u32::from(self.crc), 1);
        w.put(blocks as u32 - 1, 7);
        w.put(0, 14); // FSIZE, set at the end
        w.put(u32::from(self.amode), 6);
        w.put(u32::from(self.sfreq), 4);
        w.put(15, 5); // 768 kbit/s
        w.put(0, 1);
        w.put(u32::from(self.dynamic_range), 1);
        w.put(0, 3); // TIMEF, AUXF, HDCD
        match self.extension.as_deref().and_then(Extension::audio_id) {
            Some(id) => w.put(u32::from(id) << 1 | 1, 4),
            None => w.put(0, 4), // no extension
        }
        w.put(u32::from(self.sync_each), 1);
        w.put(u32::from(self.lff), 2);
        w.put(u32::from(self.history), 1);
        if self.crc {
            w.put(0, 16);
        }
        w.put(u32::from(self.perfect), 1);
        w.put(7, 4);
        w.put(0, 2);
        w.put(u32::from(self.es), 3);
        w.put(u32::from(self.sum_front), 1);
        w.put(u32::from(self.sum_surround), 1);
        w.put(0, 4);
        self.coding_header(&mut w);
        let mut tmodes: Vec<Vec<[u8; 32]>> = self
            .subframes
            .iter()
            .map(|&ssc| self.subframe(&mut w, rng, ssc))
            .collect();
        let mut bytes = w.bytes;
        let mut at = None;
        if let Some(ext) = self.extension.as_deref().filter(|e| e.audio_id().is_some()) {
            bytes.resize(bytes.len().next_multiple_of(4), 0);
            at = Some(bytes.len());
            bytes.extend(ext.write(self, rng, &mut tmodes));
        }
        bytes.resize(bytes.len().max(96).next_multiple_of(4), 0);
        let size = bytes.len() as u32 - 1;
        // FSIZE sits at bits 46 to 59.
        let word = u32::from_be_bytes(bytes[4..8].try_into().unwrap());
        let word = word & !(0x3fff << 4) | size << 4;
        bytes[4..8].copy_from_slice(&word.to_be_bytes());
        if let (Some(at), Some(ext)) = (at, self.extension.as_deref()) {
            ext.patch_size(&mut bytes, at);
        }
        if let Some(ext) = self
            .extension
            .as_deref()
            .filter(|e| e.substream || e.audio_id().is_none() || e.xbr.is_some() || e.xll.is_some())
        {
            let substream = ext.substream(self, &tmodes, rng);
            bytes.extend(substream);
        }
        bytes
    }

    fn coding_header(&self, w: &mut Writer) {
        w.put(self.subframes.len() as u32 - 1, 4);
        w.put(self.channels as u32 - 1, 3);
        self.coding_fields(w);
        if self.crc {
            w.put(0, 16);
        }
    }

    /// The coding header's fields after `PCHS`, which XCH and XXCH repeat: `SUBS` to `ADJ`.
    pub(super) fn coding_fields(&self, w: &mut Writer) {
        for &s in &self.subbands {
            w.put(s as u32 - 2, 5);
        }
        for &v in &self.vq_start {
            w.put(v as u32 - 1, 5);
        }
        for &j in &self.joinx {
            w.put(u32::from(j), 3);
        }
        for &t in &self.thuff {
            w.put(u32::from(t), 2);
        }
        for &s in &self.shuff {
            w.put(u32::from(s), 3);
        }
        for &b in &self.bhuff {
            w.put(u32::from(b), 3);
        }
        let width = |q: usize| match q {
            0 => 1,
            1..=4 => 2,
            _ => 3,
        };
        for q in 0..10 {
            for sel in &self.sel {
                w.put(u32::from(sel[q]), width(q));
            }
        }
        for q in 0..10 {
            for (sel, adj) in self.sel.iter().zip(&self.adj) {
                if sel[q] < (1 << width(q)) - 1 {
                    w.put(u32::from(adj[q]), 2);
                }
            }
        }
    }
}

mod extension;
mod lossless;
mod subframe;
mod substream;
mod xbr;

pub(super) use extension::{Downmix, Extension, X96, XxchSet};
pub(super) use lossless::{zero, zero_at};
pub(super) use xbr::Xbr;
