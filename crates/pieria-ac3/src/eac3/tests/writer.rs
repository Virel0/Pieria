//! A writer of E-AC-3 frames for the tests: the syntax of annex E written from the
//! specification apart from the decoder's reader, with exponents and mantissas drawn from a
//! seeded generator, so that frames can use what no encoder at hand writes. The bit allocation
//! is the crate's own (checked against ffmpeg on AC-3), since mantissas can't be written
//! without it.

use crate::layout::Layout;

mod aht;
mod block;
mod ext;

pub(crate) use ext::SpxSpec;

/// Bits, most significant first.
#[derive(Default)]
pub(crate) struct Writer {
    pub(crate) bits: Vec<bool>,
}

impl Writer {
    pub(crate) fn put(&mut self, value: u32, n: u32) {
        self.bits.extend((0..n).rev().map(|i| value >> i & 1 == 1));
    }

    pub(crate) fn flag(&mut self, on: bool) {
        self.bits.push(on);
    }

    /// Overwrites `n` bits at `at`.
    pub(crate) fn patch(&mut self, at: usize, value: u32, n: u32) {
        for (k, i) in (0..n).rev().enumerate() {
            self.bits[at + k] = value >> i & 1 == 1;
        }
    }

    fn bytes(&self) -> Vec<u8> {
        self.bits
            .chunks(8)
            .map(|c| c.iter().fold(0, |b, &v| b << 1 | u8::from(v)))
            .collect()
    }
}

/// A 32-bit xorshift generator.
pub(crate) struct Rng(pub(crate) u32);

impl Rng {
    pub(crate) fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    /// A number from 0 to `n` − 1.
    pub(crate) fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
}

/// What a written frame has.
#[derive(Clone)]
pub(crate) struct Spec {
    pub(crate) stream_type: u8,
    pub(crate) substream_id: u8,
    /// `fscod`, or with `reduced` `fscod2`.
    pub(crate) fscod: u8,
    pub(crate) reduced: bool,
    pub(crate) blocks: usize,
    pub(crate) acmod: u8,
    pub(crate) lfe: bool,
    pub(crate) chanmap: Option<u16>,
    /// Standard coupling in every block: `cplbegf` and `cplendf`, and whether the default band
    /// structure is used.
    pub(crate) coupling: Option<(usize, usize, bool)>,
    /// Mixing metadata with `mixdef` 3, informational metadata and additional information.
    pub(crate) metadata: bool,
    /// `dynrng` in every block.
    pub(crate) dynrng: Option<u8>,
    /// `blkswe`, with `blksw` set in odd blocks.
    pub(crate) short: bool,
    /// `frmcsnroffst` and `frmfsnroffst`.
    pub(crate) snr: (u8, u8),
    /// `chbwcod` of channels that aren't coupled.
    pub(crate) bandwidth: u8,
    /// The largest exponent written (the quietest bins): 24, or less for a loud spectrum.
    pub(crate) quietest: u8,
    /// Which sets use the adaptive hybrid transform: full-bandwidth channels 0 to 4, coupling,
    /// LFE. Frames with any have exponents in block 0 only.
    pub(crate) aht: [bool; 7],
    /// Whether to write the copy ffmpeg decodes for the references (see `aht::mantissas`).
    pub(crate) for_ffmpeg: bool,
    /// Spectral extension for every full-bandwidth channel.
    pub(crate) spx: Option<SpxSpec>,
    /// Enhanced coupling, `ecplbegf` and `ecplendf`, in place of `coupling`'s bands (which
    /// must be there for coupling to be in use).
    pub(crate) ecpl: Option<(usize, usize)>,
    pub(crate) seed: u32,
}

impl Default for Spec {
    fn default() -> Self {
        Self {
            stream_type: 0,
            substream_id: 0,
            fscod: 0,
            reduced: false,
            blocks: 6,
            acmod: 2,
            lfe: false,
            chanmap: None,
            coupling: None,
            metadata: false,
            dynrng: None,
            short: false,
            snr: (20, 4),
            bandwidth: 40,
            quietest: 24,
            aht: [false; 7],
            for_ffmpeg: false,
            spx: None,
            ecpl: None,
            seed: 1,
        }
    }
}

/// Writes one frame of `spec`.
pub(crate) fn frame(spec: &Spec) -> Vec<u8> {
    written(spec).0
}

/// Writes one frame of `spec`, and says where each block starts and where the last ends.
pub(crate) fn written(spec: &Spec) -> (Vec<u8>, Vec<usize>) {
    let mut w = Writer::default();
    let mut rng = Rng(spec.seed | 1);
    let layout = Layout {
        acmod: spec.acmod,
        lfe: spec.lfe,
    };
    let full = layout.full_bandwidth();
    bsi(&mut w, spec);
    audfrm(&mut w, spec, full);
    let mut state = block::State::default();
    let mut starts = Vec::new();
    for blk in 0..spec.blocks {
        starts.push(w.bits.len());
        block::block(&mut w, spec, &mut rng, &mut state, blk, full);
    }
    starts.push(w.bits.len());
    // auxdatae, encinfo and crc2, after zero padding to a whole number of words.
    let words = (w.bits.len() + 18).div_ceil(16);
    w.bits.resize(words * 16 - 18, false);
    w.put(0, 18);
    w.patch(16 + 2 + 3, (words - 1) as u32, 11);
    let mut bytes = w.bytes();
    let size = bytes.len();
    let crc = crate::crc::crc16(&bytes[2..size - 2]);
    bytes[size - 2..].copy_from_slice(&crc.to_be_bytes());
    (bytes, starts)
}

fn bsi(w: &mut Writer, spec: &Spec) {
    w.put(0x0b77, 16);
    w.put(u32::from(spec.stream_type), 2);
    w.put(u32::from(spec.substream_id), 3);
    w.put(0, 11); // frmsiz, patched
    if spec.reduced {
        w.put(3, 2);
        w.put(u32::from(spec.fscod), 2);
    } else {
        w.put(u32::from(spec.fscod), 2);
        w.put([0, 0, 1, 2, 2, 2, 3][spec.blocks], 2);
    }
    w.put(u32::from(spec.acmod), 3);
    w.flag(spec.lfe);
    w.put(16, 5);
    w.put(27, 5); // dialnorm
    w.flag(false); // compre
    if spec.acmod == 0 {
        w.put(25, 5);
        w.flag(false);
    }
    if spec.stream_type == 1 {
        w.flag(spec.chanmap.is_some());
        if let Some(map) = spec.chanmap {
            w.put(u32::from(map), 16);
        }
    }
    w.flag(spec.metadata);
    if spec.metadata {
        mixing(w, spec);
    }
    w.flag(spec.metadata);
    if spec.metadata {
        w.put(0b0_0111, 5); // bsmod 1, copyrightb, origbs
        if spec.acmod == 2 {
            w.put(0, 4);
        }
        if spec.acmod >= 6 {
            w.put(1, 2);
        }
        w.flag(true);
        w.put(0b1010_1010, 8); // mixlevel, roomtyp, adconvtyp
        if spec.acmod == 0 {
            w.flag(false);
        }
        if !spec.reduced {
            w.flag(true); // sourcefscod
        }
    }
    if spec.stream_type == 0 && spec.blocks != 6 {
        w.flag(true); // convsync
    }
    w.flag(spec.metadata); // addbsie
    if spec.metadata {
        w.put(1, 6);
        w.put(0xa5c3, 16);
    }
}

/// Mixing metadata with every field it can have for the layout, and `mixdef` 3's
/// variable-length data: two bytes past `mixdeflen`'s minimum of two, of set bits.
fn mixing(w: &mut Writer, spec: &Spec) {
    let acmod = spec.acmod;
    if acmod > 2 {
        w.put(2, 2);
    }
    if acmod & 1 != 0 && acmod > 2 {
        w.put(0b100_100, 6);
    }
    if acmod & 4 != 0 {
        w.put(0b100_100, 6);
    }
    if spec.lfe {
        w.flag(true);
        w.put(10, 5);
    }
    if spec.stream_type != 0 {
        return;
    }
    w.flag(true);
    w.put(51, 6); // pgmscl
    if acmod == 0 {
        w.flag(false);
    }
    w.flag(false); // extpgmscle
    w.put(3, 2); // mixdef
    w.put(2, 5); // mixdeflen: 4 bytes
    w.flag(false); // mixdata2e
    w.flag(false); // mixdata3e
    w.put(0x3fff_ffff, 30);
    if acmod < 2 {
        w.flag(false);
        if acmod == 0 {
            w.flag(false);
        }
    }
    w.flag(true); // frmmixcfginfoe
    if spec.blocks == 1 {
        w.put(5, 5);
    } else {
        for blk in 0..spec.blocks {
            w.flag(blk % 2 == 0);
            if blk % 2 == 0 {
                w.put(3, 5);
            }
        }
    }
}

/// The audio frame: exponent strategies for each block (new in block 0, in block 3 of six,
/// reused otherwise), no AHT, SNR offsets for the frame and dither flags in the blocks.
fn audfrm(w: &mut Writer, spec: &Spec, full: usize) {
    let six = spec.blocks == 6;
    if six {
        w.flag(true); // expstre
        w.flag(spec.aht.contains(&true)); // ahte
    }
    w.put(0, 2); // snroffststr
    w.flag(false); // transproce
    w.flag(spec.short);
    w.flag(true); // dithflage
    w.put(0, 4); // bamode, frmfgaincode, dbaflde, skipflde
    w.flag(spec.spx.is_some_and(|s| s.attenuation.is_some())); // spxattene
    if spec.acmod > 1 {
        w.flag(spec.coupling.is_some());
        for _ in 1..spec.blocks {
            w.flag(false); // cplstre
        }
    }
    for blk in 0..spec.blocks {
        if spec.coupling.is_some() {
            w.put(u32::from(strategy(spec, blk)), 2);
        }
        for _ in 0..full {
            w.put(u32::from(strategy(spec, blk)), 2);
        }
    }
    if spec.lfe {
        for blk in 0..spec.blocks {
            w.flag(strategy(spec, blk) != 0);
        }
    }
    if spec.stream_type == 0 {
        if !six {
            w.flag(true);
        }
        w.put(0, 5 * full as u32); // convexpstr
    }
    if spec.aht.contains(&true) {
        if spec.coupling.is_some() {
            w.flag(spec.aht[5]);
        }
        (0..full).for_each(|ch| w.flag(spec.aht[ch]));
        if spec.lfe {
            w.flag(spec.aht[6]);
        }
    }
    w.put(u32::from(spec.snr.0), 6);
    w.put(u32::from(spec.snr.1), 4);
    ext::attenuation(w, spec, full);
    if spec.blocks > 1 {
        w.flag(false); // blkstrtinfoe
    }
}

/// The exponent strategy of each block: D15 in block 0, D45 in block 3 unless a channel uses the
/// adaptive hybrid transform, reuse elsewhere.
pub(crate) fn strategy(spec: &Spec, blk: usize) -> u8 {
    match blk {
        0 => 1,
        3 if !spec.aht.contains(&true) => 3,
        _ => 0,
    }
}
