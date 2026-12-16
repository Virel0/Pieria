//! The extensions of a crafted frame (ETSI TS 102 114, clause 6): XCH, XXCH or X96 after the
//! core's audio in its frame, or XXCH and X96 in a DTS-HD extension substream after it (7.5),
//! their channels' samples random from the frame's generator.

use super::{Random, Spec, Writer, index, reach};
use crate::huffman::printed;

/// What a crafted frame carries beyond its core.
#[derive(Clone)]
pub(in crate::decoder) struct Extension {
    /// Whether XXCH and X96 go in a substream after the core frame rather than in it.
    pub(in crate::decoder) substream: bool,
    /// One centre surround channel, coded as `Spec` says.
    pub(in crate::decoder) xch: Option<Spec>,
    /// The speakers the core's channels feed (`nuCoreSpkrActivityMask`), and the sets of
    /// channels XXCH adds.
    pub(in crate::decoder) xxch: Option<(u32, Vec<XxchSet>)>,
    pub(in crate::decoder) x96: Option<X96>,
}

/// One XXCH channel set: its channels' coding, the speakers they feed and how they were mixed
/// into the channels before them.
#[derive(Clone)]
pub(in crate::decoder) struct XxchSet {
    pub(in crate::decoder) spec: Spec,
    pub(in crate::decoder) mask: u32,
    pub(in crate::decoder) downmix: Option<Downmix>,
}

/// An XXCH set's downmix fields: embedded or not, the scale code, and each channel's targets
/// and coefficient codes.
#[derive(Clone)]
pub(in crate::decoder) struct Downmix {
    pub(in crate::decoder) embedded: bool,
    pub(in crate::decoder) scale: u8,
    pub(in crate::decoder) into: Vec<(u32, Vec<u8>)>,
}

/// X96's channel sets: the first the core's channels, then one for each XXCH set.
#[derive(Clone)]
pub(in crate::decoder) struct X96 {
    pub(in crate::decoder) revision: u8,
    pub(in crate::decoder) highres: bool,
    /// `nSBS96`, and each set's channels' ends, `anSBE96`.
    pub(in crate::decoder) start: usize,
    pub(in crate::decoder) ends: Vec<Vec<usize>>,
    /// Each set's `JOINX96`, `SHUFF96`, `BHUFF96` and `SEL96` by channel.
    pub(in crate::decoder) joinx: Vec<Vec<u8>>,
    pub(in crate::decoder) shuff: Vec<Vec<u8>>,
    pub(in crate::decoder) bhuff: Vec<Vec<u8>>,
    pub(in crate::decoder) sel: Vec<Vec<[u8; 10]>>,
    /// The lowest and highest `ABITS96` a subband may take, and whether some are predicted.
    pub(in crate::decoder) abits: (u8, u8),
    pub(in crate::decoder) predict: bool,
    /// Whether `SEL96` for `ABITS96` 7 is written a second time before those
    /// `HIGHRESFLAG96K` adds, as table 6-4's loops read literally.
    pub(in crate::decoder) literal: bool,
}

/// The mask bits XXCH's masks take here.
const MASK_BITS: usize = 16;

/// Annex B's CRC.
fn crc16(data: &[u8]) -> u16 {
    crate::xll::crc16(data)
}

impl Extension {
    /// The core header's `EXT_AUDIO_ID` for an extension in the core frame.
    pub(in crate::decoder) fn audio_id(&self) -> Option<u8> {
        if self.substream {
            return None;
        }
        if self.xch.is_some() {
            Some(0)
        } else if self.xxch.is_some() {
            Some(6)
        } else {
            self.x96.as_ref().map(|_| 2)
        }
    }

    /// The extension's bytes in the core frame, from its sync word.
    pub(in crate::decoder) fn write(&self, core: &Spec, rng: &mut Random) -> Vec<u8> {
        if let Some(spec) = &self.xch {
            let mut w = Writer::default();
            w.put(0x5a5a_5a5a, 32);
            w.put(0, 10); // XChFSIZE, set at the end
            w.put(1, 4);
            w.put(spec.channels as u32 - 1, 3);
            spec.coding_fields(&mut w);
            if core.crc {
                w.put(0, 16);
            }
            for &ssc in &core.subframes {
                spec.subframe(&mut w, rng, ssc);
            }
            return w.bytes;
        }
        if let Some((mask, sets)) = &self.xxch {
            return xxch(core, *mask, sets, rng);
        }
        let x96 = self.x96.as_ref().unwrap();
        let mut w = Writer::default();
        w.put(0x1d95_f262, 32);
        w.put(0, 12); // FSIZE96, set at the end
        w.put(u32::from(x96.revision), 4);
        x96.set_header(&mut w, 0, core.channels);
        if core.crc {
            w.put(0, 16);
        }
        for &ssc in &core.subframes {
            x96.subframe(&mut w, rng, core, 0, ssc);
        }
        w.bytes
    }

    /// Sets the size field of the extension at byte `at` of the finished core frame `bytes`.
    pub(in crate::decoder) fn patch_size(&self, bytes: &mut [u8], at: usize) {
        let distance = (bytes.len() - at) as u32;
        let (bits, value) = if self.xch.is_some() {
            (10, distance - 1)
        } else if self.xxch.is_some() {
            return;
        } else {
            (12, distance - 1)
        };
        let word = u32::from_be_bytes(bytes[at + 4..at + 8].try_into().unwrap());
        let word = word & !(((1 << bits) - 1) << (32 - bits)) | value << (32 - bits);
        bytes[at + 4..at + 8].copy_from_slice(&word.to_be_bytes());
    }

    /// A substream carrying the XXCH and X96 data, after the core frame `core` writes.
    pub(in crate::decoder) fn substream(&self, core: &Spec, rng: &mut Random) -> Vec<u8> {
        let xxch = self
            .xxch
            .as_ref()
            .map(|(mask, sets)| xxch(core, *mask, sets, rng));
        let x96 = self.x96.as_ref().map(|x| x.substream(core, rng));
        substream(core, xxch.as_deref(), x96.as_deref())
    }
}

/// An XXCH frame: its header and channel sets (tables 6-21 and 6-23).
fn xxch(core: &Spec, mask: u32, sets: &[XxchSet], rng: &mut Random) -> Vec<u8> {
    let bodies: Vec<Vec<u8>> = sets.iter().map(|s| s.write(core, rng)).collect();
    let mut h = Writer::default();
    h.put(0, 6); // nuHeaderSizeXXCh, set below
    h.put(1, 1);
    h.put(MASK_BITS as u32 - 1, 5);
    h.put(sets.len() as u32 - 1, 2);
    for b in &bodies {
        h.put(b.len() as u32 - 1, 14);
    }
    h.put(mask, MASK_BITS);
    let mut head = h.bytes;
    let size = 4 + head.len() + 2;
    head[0] |= ((size - 1) as u8) << 2;
    let crc = crc16(&head);
    let mut out = 0x4700_4a03u32.to_be_bytes().to_vec();
    out.extend(head);
    out.extend(crc.to_be_bytes());
    out.extend(bodies.concat());
    out
}

impl XxchSet {
    /// The set's header, with its CRC, and its subframes.
    fn write(&self, core: &Spec, rng: &mut Random) -> Vec<u8> {
        let spec = &self.spec;
        let mut w = Writer::default();
        w.put(0, 7); // nuXXChChSetHeaderSize, set below
        w.put(spec.channels as u32 - 1, 3);
        w.put(self.mask >> 6, MASK_BITS - 6);
        w.put(u32::from(self.downmix.is_some()), 1);
        if let Some(d) = &self.downmix {
            w.put(u32::from(d.embedded), 1);
            w.put(u32::from(d.scale), 6);
            for (m, _) in &d.into {
                w.put(*m, MASK_BITS);
            }
            for (_, codes) in &d.into {
                for &c in codes {
                    w.put(u32::from(c), 7);
                }
            }
        }
        spec.coding_fields(&mut w);
        let mut head = w.bytes;
        let size = head.len() + 2;
        head[0] |= ((size - 1) as u8) << 1;
        let crc = crc16(&head);
        head.extend(crc.to_be_bytes());
        let mut w = Writer::default();
        for &ssc in &core.subframes {
            spec.subframe(&mut w, rng, ssc);
        }
        head.extend(w.bytes);
        head
    }
}

impl X96 {
    /// A channel set header's fields from `HIGHRESFLAG96K` to `SEL96`, of set `set`.
    fn set_header(&self, w: &mut Writer, set: usize, channels: usize) {
        w.put(u32::from(self.highres), 1);
        if self.revision < 8 {
            w.put(self.start as u32, 5);
        }
        for ch in 0..channels {
            w.put(self.ends[set][ch] as u32 - 1, 6);
        }
        for ch in 0..channels {
            w.put(u32::from(self.joinx[set][ch]), 3);
        }
        for ch in 0..channels {
            w.put(u32::from(self.shuff[set][ch]), 3);
        }
        for ch in 0..channels {
            w.put(u32::from(self.bhuff[set][ch]), 3);
        }
        let last = if self.highres { 10 } else { 6 };
        let repeat = (self.highres && self.literal).then_some(5);
        for q in (0..last).flat_map(|q| std::iter::once(q).chain(repeat.filter(|&r| r == q))) {
            let width = match q {
                0 => 1,
                1..=4 => 2,
                _ => 3,
            };
            for ch in 0..channels {
                w.put(u32::from(self.sel[set][ch][q]), width);
            }
        }
    }

    /// The X96 frame of a substream: its header and channel sets.
    fn substream(&self, core: &Spec, rng: &mut Random) -> Vec<u8> {
        let mut channels = vec![core.channels];
        channels.extend(self.ends.iter().skip(1).map(Vec::len));
        let bodies: Vec<Vec<u8>> = (0..self.ends.len())
            .map(|set| {
                let mut w = Writer::default();
                w.put(0, 7); // nuChSetHeaderSizeX96, set below
                self.set_header(&mut w, set, channels[set]);
                let mut head = w.bytes;
                let size = head.len() + 2;
                head[0] |= ((size - 1) as u8) << 1;
                let crc = crc16(&head);
                head.extend(crc.to_be_bytes());
                let mut w = Writer::default();
                for &ssc in &core.subframes {
                    self.subframe(&mut w, rng, core, set, ssc);
                }
                head.extend(w.bytes);
                head
            })
            .collect();
        let mut h = Writer::default();
        h.put(0, 6); // nHeaderSizeX96, set below
        h.put(u32::from(self.revision), 4);
        h.put(1, 1);
        h.put(bodies.len() as u32 - 1, 2);
        for b in &bodies {
            h.put(b.len() as u32 - 1, 12);
        }
        for &c in &channels {
            h.put(c as u32 - 1, 3);
        }
        let mut head = h.bytes;
        let size = 4 + head.len() + 2;
        head[0] |= ((size - 1) as u8) << 2;
        let crc = crc16(&head);
        let mut out = 0x1d95_f262u32.to_be_bytes().to_vec();
        out.extend(head);
        out.extend(crc.to_be_bytes());
        out.extend(bodies.concat());
        out
    }

    /// One subframe of set `set` (tables 6-9 and 6-10), `ssc` subsubframes long.
    fn subframe(&self, w: &mut Writer, rng: &mut Random, core: &Spec, set: usize, ssc: usize) {
        let ends = &self.ends[set];
        let channels = ends.len();
        let mut predicted = Vec::new();
        for &end in ends {
            for _ in self.start..end {
                let on = self.predict && rng.below(3) == 0;
                w.put(u32::from(on), 1);
                if on {
                    predicted.push(rng.below(4096));
                }
            }
        }
        for p in predicted {
            w.put(p, 12);
        }
        let (lo, hi) = self.abits;
        let mut abits = vec![[0u8; 64]; channels];
        for ((a, &end), &bhuff) in abits.iter_mut().zip(ends).zip(&self.bhuff[set]) {
            let mut sum = 0i32;
            for slot in &mut a[self.start..end] {
                let value = (u32::from(lo) + rng.below(u32::from(hi - lo) + 1)) as i32;
                if bhuff < 7 {
                    let book = printed::audio(if self.highres { 8 } else { 6 }, bhuff);
                    w.code(book[index(value - sum)]);
                } else {
                    w.put(value as u32, if self.highres { 4 } else { 3 });
                }
                sum = value;
                *slot = value as u8;
            }
        }
        for (&end, &shuff) in ends.iter().zip(&self.shuff[set]) {
            let mut sum = 0;
            for _ in self.start..end {
                let target = 24 + rng.below(13) as i32;
                if shuff < 5 {
                    w.code(printed::scales(shuff)[index(target - sum)]);
                } else {
                    w.put(target as u32, 6);
                }
                sum = target;
            }
        }
        for &j in &self.joinx[set] {
            if j > 0 {
                w.put(0, 3);
            }
        }
        let base = if set == 0 { 1 } else { 2 };
        for (&j, &end) in self.joinx[set].iter().zip(ends) {
            if j > 0 {
                for _ in end..ends[usize::from(j) - base] {
                    w.code(printed::scales(0)[index(rng.around(12))]);
                }
            }
        }
        if core.crc {
            w.put(0, 16);
        }
        for (a, &end) in abits.iter().zip(ends) {
            for _ in a[self.start..end].iter().filter(|&&a| a == 1) {
                for _ in 0..(ssc * 8).div_ceil(16) {
                    w.put(rng.below(1024), 10);
                }
            }
        }
        for sub in 0..ssc {
            for ((a, &end), sel) in abits.iter().zip(ends).zip(&self.sel[set]) {
                for &a in a[self.start..end].iter().filter(|&&a| a >= 2) {
                    let q = a - 1;
                    let sel = sel.get(usize::from(q) - 1).copied().unwrap_or(0);
                    codes(w, rng, q, sel);
                }
            }
            if sub + 1 == ssc || core.sync_each {
                w.put(0xffff, 16);
            }
        }
    }
}

/// Eight random samples of the core's quantizer `a` coded as `sel` chooses.
fn codes(w: &mut Writer, rng: &mut Random, a: u8, sel: u8) {
    let reach = reach(a, sel);
    let q: Vec<i32> = (0..8).map(|_| rng.around(reach)).collect();
    let huffman = a <= 10 && usize::from(sel) < [1, 3, 3, 3, 3, 7, 7, 7, 7, 7][usize::from(a) - 1];
    if huffman {
        let book = printed::audio(a, sel);
        for x in q {
            w.code(book[index(x)]);
        }
    } else if a <= 7 {
        let levels = 2 * reach + 1;
        let bits = [7, 10, 12, 13, 15, 17, 19][usize::from(a) - 1];
        for four in q.chunks(4) {
            let code = four
                .iter()
                .rev()
                .fold(0, |code, &x| code * levels + x + reach);
            w.put(code as u32, bits);
        }
    } else {
        for x in q {
            w.signed(x, usize::from(a) - 3);
        }
    }
}

/// A DTS-HD extension substream (table 7-2) with one asset (tables 7-5 to 7-7) that extends the
/// core substream's core with `xxch` and `x96`.
fn substream(core: &Spec, xxch: Option<&[u8]>, x96: Option<&[u8]>) -> Vec<u8> {
    let channels = core.channels + usize::from(core.lff > 0);
    let mut a = Writer::default();
    a.put(0, 9); // nuAssetDescriptFsize, set below
    a.put(0, 3);
    a.put(0, 3); // no type, language or text
    a.put(23, 5);
    a.put(12, 4); // 48 kHz
    a.put(channels as u32 - 1, 8);
    a.put(1, 1); // one-to-one
    a.put(0, usize::from(channels > 2) + usize::from(channels > 6));
    a.put(0, 1); // no speaker mask
    a.put(0, 3); // no remapping
    a.put(0, 2); // no DRC or dialogue normalisation
    a.put(0, 2); // coding mode 0
    let components =
        0x001 | if xxch.is_some() { 0x040 } else { 0 } | if x96.is_some() { 0x080 } else { 0 };
    a.put(components, 12);
    if let Some(x) = xxch {
        a.put(x.len() as u32 - 1, 14);
    }
    if let Some(x) = x96 {
        a.put(x.len() as u32 - 1, 12);
    }
    a.put(0, 2);
    let mut asset = a.bytes;
    let len = asset.len() as u32 - 1;
    asset[0] = (len >> 1) as u8;
    asset[1] = (asset[1] & 0x7f) | ((len & 1) as u8) << 7;
    let data: Vec<u8> = [xxch.unwrap_or_default(), x96.unwrap_or_default()].concat();
    let blocks: usize = core.subframes.iter().sum::<usize>() * 8;
    let header = |size: usize| {
        let mut h = Writer::default();
        h.put(0x6458_2025, 32);
        h.put(0, 8);
        h.put(0, 2);
        h.put(0, 1);
        h.put(size as u32 - 1, 8);
        h.put((size + data.len()) as u32 - 1, 16);
        h.put(1, 1);
        h.put(0, 2);
        h.put((blocks * 32 / 512) as u32 - 1, 3);
        h.put(0, 1);
        h.put(0, 3);
        h.put(0, 3);
        h.put(1, 1);
        h.put(1, 8);
        h.put(0, 1);
        h.put(data.len() as u32 - 1, 16);
        for &b in &asset {
            h.put(u32::from(b), 8);
        }
        h.put(1, 1); // the core substream's core
        h.put(0, 5);
        h.bytes
    };
    let size = header(1).len() + 2;
    let mut head = header(size);
    let crc = crc16(&head[5..]);
    head.extend(crc.to_be_bytes());
    head.extend(data);
    head
}
