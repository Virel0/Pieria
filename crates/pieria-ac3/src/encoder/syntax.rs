//! Writing a frame's fields: AC-3's syntax (ETSI TS 102 366, 4.3) and E-AC-3's (E.1.2), with
//! what this encoder doesn't use (enhanced coupling, spectral extension, the adaptive hybrid
//! transform, delta bit allocation, dynamic range words, mixing metadata) switched off. The
//! same code writes and counts, through [`Sink`].

use super::allocate::{self, CODES, FGAINCOD};
use super::fill::{CLOSING, Fill};
use super::frame::{Analysis, BLOCKS};
use super::mantissas::Mantissas;
use super::settings::{Kind, Settings};
use super::writer::{Sink, Writer};
use crate::allocation::{BINS, Curve, Params};
use crate::crc::{crc16, first_part};

mod coupling;

/// The lowest end bin a full-bandwidth channel can have (`chbwcod` 0).
pub(crate) const NARROWEST: usize = 73;

/// The LFE channel's end bin.
pub(crate) const LFE_END: usize = 7;

/// A stream's channels as the syntax counts them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shape {
    pub(crate) acmod: u8,
    pub(crate) lfe: bool,
    /// Full-bandwidth channels, `nfchans`.
    pub(crate) full: usize,
}

impl Shape {
    pub(crate) fn new(settings: &Settings) -> Self {
        Self {
            acmod: settings.layout.acmod,
            lfe: settings.layout.lfe,
            full: settings.layout.full_bandwidth(),
        }
    }

    /// Every channel, LFE included.
    pub(crate) fn channels(&self) -> usize {
        self.full + usize::from(self.lfe)
    }
}

/// What writing a frame needs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame<'a> {
    pub(crate) settings: &'a Settings,
    pub(crate) shape: &'a Shape,
    pub(crate) a: &'a Analysis,
    pub(crate) fill: &'a Fill,
    pub(crate) index: u64,
    /// The frame's size in 16-bit words.
    pub(crate) words: usize,
}

impl Frame<'_> {
    fn ac3(&self) -> bool {
        self.settings.kind == Kind::Ac3
    }

    /// Whether the frame couples.
    fn coupled(&self) -> bool {
        self.a.cpl.in_use
    }

    /// Channel `ch`'s exponent strategy in block `b`.
    fn strategy(&self, ch: usize, b: usize) -> u8 {
        self.a
            .plans
            .get(ch)
            .and_then(|p| p.strategy.get(b))
            .copied()
            .unwrap_or(0)
    }

    /// `chbwcod`: the full-bandwidth channels' end bin, `37 + 3·(chbwcod + 12)`.
    fn chbwcod(&self) -> u32 {
        (self.a.end.saturating_sub(NARROWEST) / 3) as u32
    }
}

/// The sync word, and AC-3's or E-AC-3's bit stream information, and E-AC-3's audio frame.
pub(crate) fn header(s: &mut impl Sink, cx: &Frame<'_>) {
    let (set, shape) = (cx.settings, cx.shape);
    s.put(0x0b77, 16);
    if cx.ac3() {
        s.put(0, 16); // crc1, worked out once the frame is written
        s.put(u32::from(set.fscod()), 2);
        s.put(u32::from(set.frmsizecod(cx.index)), 6);
        s.put(8, 5); // bsid
        s.put(0, 3); // bsmod: main audio, complete
        s.put(u32::from(shape.acmod), 3);
        if shape.acmod & 1 != 0 && shape.acmod != 1 {
            s.put(0, 2); // cmixlev: −3 dB
        }
        if shape.acmod & 4 != 0 {
            s.put(0, 2); // surmixlev: −3 dB
        }
        if shape.acmod == 2 {
            s.put(0, 2); // dsurmod: not indicated
        }
        s.flag(shape.lfe);
        s.put(u32::from(set.dialnorm), 5);
        s.put(0, 3); // compre, langcode, audprodie
        s.put(0b01, 2); // copyrightb, origbs
        s.put(0, 3); // timecod1e, timecod2e, addbsie
        return;
    }
    s.put(0, 2); // strmtyp: independent
    s.put(0, 3); // substreamid
    s.put(cx.words.saturating_sub(1) as u32, 11);
    s.put(u32::from(set.fscod()), 2);
    s.put(3, 2); // numblkscod: six blocks
    s.put(u32::from(shape.acmod), 3);
    s.flag(shape.lfe);
    s.put(16, 5); // bsid
    s.put(u32::from(set.dialnorm), 5);
    s.put(0, 4); // compre, mixmdate, infomdate, addbsie
    audio_frame(s, cx);
}

/// E-AC-3's audio frame fields (E.1.2.3).
fn audio_frame(s: &mut impl Sink, cx: &Frame<'_>) {
    let shape = cx.shape;
    let a = cx.a;
    s.put(0b10, 2); // expstre, ahte
    s.put(0, 2); // snroffststr: one offset for the frame
    s.flag(false); // transproce
    s.flag(a.blksw.iter().take(shape.full).flatten().any(|&b| b)); // blkswe
    s.flag(a.dither.iter().take(shape.full).flatten().any(|&d| !d)); // dithflage
    s.put(0, 5); // bamode, frmfgaincode, dbaflde, skipflde, spxattene
    if shape.acmod > 1 {
        s.flag(cx.coupled()); // cplinu in block 0
        s.put(0, BLOCKS as u32 - 1); // cplstre in the rest
    }
    for b in 0..BLOCKS {
        if cx.coupled() {
            let strategy = a.cpl.plan.strategy.get(b).copied().unwrap_or(0);
            s.put(u32::from(strategy), 2); // cplexpstr
        }
        for ch in 0..shape.full {
            s.put(u32::from(cx.strategy(ch, b)), 2);
        }
    }
    if shape.lfe {
        for b in 0..BLOCKS {
            s.flag(cx.strategy(shape.full, b) != 0);
        }
    }
    for ch in 0..shape.full {
        let strategies =
            cx.a.plans
                .get(ch)
                .map_or([1, 0, 0, 0, 0, 0], |p| p.strategy);
        s.put(u32::from(converter_strategy(&strategies)), 5);
    }
    let v = cx.fill.offsets.first().copied().unwrap_or(0);
    s.put(u32::from(v >> 4), 6);
    s.put(u32::from(v & 15), 4);
    s.flag(false); // blkstrtinfoe
}

/// The row of table E.1.9 nearest to `strategies`, for `convexpstr`: the one that sends new
/// exponents in the same blocks or, failing that, in the most of the same.
fn converter_strategy(strategies: &[u8; BLOCKS]) -> u8 {
    const ROWS: [[u8; BLOCKS]; 32] = {
        let (r, d15, d25, d45) = (0, 1, 2, 3);
        [
            [d15, r, r, r, r, r],
            [d15, r, r, r, r, d45],
            [d15, r, r, r, d25, r],
            [d15, r, r, r, d45, d45],
            [d25, r, r, d25, r, r],
            [d25, r, r, d25, r, d45],
            [d25, r, r, d45, d25, r],
            [d25, r, r, d45, d45, d45],
            [d25, r, d15, r, r, r],
            [d25, r, d25, r, r, d45],
            [d25, r, d25, r, d25, r],
            [d25, r, d25, r, d45, d45],
            [d25, r, d45, d25, r, r],
            [d25, r, d45, d25, r, d45],
            [d25, r, d45, d45, d25, r],
            [d25, r, d45, d45, d45, d45],
            [d45, d15, r, r, r, r],
            [d45, d15, r, r, r, d45],
            [d45, d25, r, r, d25, r],
            [d45, d25, r, r, d45, d45],
            [d45, d25, r, d25, r, r],
            [d45, d25, r, d25, r, d45],
            [d45, d25, r, d45, d25, r],
            [d45, d25, r, d45, d45, d45],
            [d45, d45, d15, r, r, r],
            [d45, d45, d25, r, r, d45],
            [d45, d45, d25, r, d25, r],
            [d45, d45, d25, r, d45, d45],
            [d45, d45, d45, d25, r, r],
            [d45, d45, d45, d25, r, d45],
            [d45, d45, d45, d45, d25, r],
            [d45, d45, d45, d45, d45, d45],
        ]
    };
    let score = |row: &[u8; BLOCKS]| {
        let new = row
            .iter()
            .zip(strategies)
            .filter(|(a, b)| (**a == 0) == (**b == 0))
            .count();
        let same = row.iter().zip(strategies).filter(|(a, b)| a == b).count();
        2 * new + same
    };
    let mut best = (0, 0);
    for (i, row) in ROWS.iter().enumerate() {
        let sc = score(row);
        if sc > best.1 {
            best = (i, sc);
        }
    }
    best.0 as u8
}

/// Block `b`'s side information, up to its mantissas.
pub(crate) fn block(s: &mut impl Sink, cx: &Frame<'_>, b: usize) {
    let (shape, a) = (cx.shape, cx.a);
    let ac3 = cx.ac3();
    let blkswe = a.blksw.iter().take(shape.full).flatten().any(|&x| x);
    let dithflage = a.dither.iter().take(shape.full).flatten().any(|&d| !d);
    for (on, flags) in [(ac3 || blkswe, &a.blksw), (ac3 || dithflage, &a.dither)] {
        if on {
            for channel in flags.iter().take(shape.full) {
                s.flag(channel.get(b).copied().unwrap_or(false));
            }
        }
    }
    s.flag(false); // dynrnge
    if ac3 {
        s.flag(b == 0); // cplstre
        if b == 0 {
            s.flag(cx.coupled()); // cplinu
        }
    } else {
        s.flag(false); // spxinu in block 0, spxstre after
    }
    if b == 0 && cx.coupled() {
        coupling::strategy(s, cx);
    }
    if cx.coupled() {
        coupling::coordinates(s, cx, b);
    }
    if shape.acmod == 2 {
        let flags = a.rematrix.get(b).copied().unwrap_or_default();
        let changed = b == 0 || a.rematrix.get(b - 1) != Some(&flags);
        if ac3 || b > 0 {
            s.flag(changed); // rematstr
        }
        if changed {
            flags
                .iter()
                .take(rematrix_bands(cx))
                .for_each(|&f| s.flag(f));
        }
    }
    if ac3 {
        if cx.coupled() {
            let strategy = a.cpl.plan.strategy.get(b).copied().unwrap_or(0);
            s.put(u32::from(strategy), 2); // cplexpstr
        }
        for ch in 0..shape.full {
            s.put(u32::from(cx.strategy(ch, b)), 2);
        }
        if shape.lfe {
            s.flag(cx.strategy(shape.full, b) != 0);
        }
    }
    for ch in 0..shape.full {
        if cx.strategy(ch, b) != 0 && !a.cpl.has(ch) {
            s.put(cx.chbwcod(), 6);
        }
    }
    if cx.coupled() {
        coupling::exponents(s, cx, b);
    }
    exponents(s, cx, b);
    tail(s, cx, b);
}

/// How many rematrixing flags a block has (table 4.10): four, or fewer when coupling starts
/// below the fourth band.
fn rematrix_bands(cx: &Frame<'_>) -> usize {
    match (cx.coupled(), cx.a.cpl.range.begin) {
        (true, 0) => 2,
        (true, 1..=2) => 3,
        _ => 4,
    }
}

/// The exponents of every channel with new ones in block `b`.
fn exponents(s: &mut impl Sink, cx: &Frame<'_>, b: usize) {
    for (ch, plan) in cx.a.plans.iter().enumerate().take(cx.shape.channels()) {
        let strategy = cx.strategy(ch, b);
        if strategy == 0 {
            continue;
        }
        let (Some(exponents), Some(&groups)) = (plan.exponents.get(b), plan.groups.get(b)) else {
            continue;
        };
        let (first, codes) = super::exponents::codes(exponents, strategy, groups);
        s.put(u32::from(first), 4);
        codes.for_each(|c| s.put(u32::from(c), 7));
        if ch < cx.shape.full {
            s.put(0, 2); // gainrng
        }
    }
}

/// The bit allocation fields after the exponents: AC-3's parameters and offsets, E-AC-3's
/// converter offset, then AC-3's delta bit allocation and skip fields.
fn tail(s: &mut impl Sink, cx: &Frame<'_>, b: usize) {
    let shape = cx.shape;
    if !cx.ac3() {
        s.flag(false); // convsnroffste
        if cx.coupled() {
            coupling::leak(s, cx, b);
        }
        return;
    }
    s.flag(b == 0); // baie
    if b == 0 {
        let [sdcy, fdcy, sgain, dbpb, floor] = CODES.map(u32::from);
        s.put(sdcy, 2);
        s.put(fdcy, 2);
        s.put(sgain, 2);
        s.put(dbpb, 2);
        s.put(floor, 3);
    }
    let v = cx.fill.offsets.get(b).copied().unwrap_or(0);
    let send = b == 0 || cx.fill.offsets.get(b - 1) != Some(&v);
    s.flag(send); // snroffste
    if send {
        s.put(u32::from(v >> 4), 6);
        for _ in 0..shape.channels() + usize::from(cx.coupled()) {
            s.put(u32::from(v & 15), 4);
            s.put(u32::from(FGAINCOD), 3);
        }
    }
    if cx.coupled() {
        coupling::leak(s, cx, b);
    }
    s.flag(false); // deltbaie
    let skip = cx.fill.skip.get(b).copied().unwrap_or(0);
    s.flag(skip > 0); // skiple
    if skip > 0 {
        s.put(u32::from(skip), 9);
        for _ in 0..skip {
            s.put(0, 8);
        }
    }
}

/// Block `b`'s mantissas, every channel's in order, the coupling channel's after the first
/// coupled one's, from `curves`, each channel's in block `b` and then the coupling channel's.
pub(crate) fn mantissas(
    s: &mut impl Sink,
    cx: &Frame<'_>,
    params: &Params,
    curves: &[Curve],
    m: &mut Mantissas,
    b: usize,
) {
    let v = cx.fill.offsets.get(b).copied().unwrap_or(0);
    let mut bap = [0u8; BINS];
    let cpl = &cx.a.cpl;
    let channels = cx.shape.channels();
    let coupling = cpl.in_use.then_some(channels);
    let first = cpl.first();
    let order = (0..channels).flat_map(|ch| {
        let after = (Some(ch) == first).then_some(coupling).flatten();
        std::iter::once(ch).chain(after)
    });
    for ch in order {
        let Some(curve) = curves.get(ch) else {
            continue;
        };
        let (coefficients, exponents) = if ch == channels {
            (cpl.coefficients.get(b), cpl.exponents.get(b))
        } else {
            let plan = cx.a.plans.get(ch);
            let coefficients = cx.a.coefficients.get(ch).and_then(|c| c.get(b));
            (coefficients, plan.and_then(|p| p.exponents.get(b)))
        };
        let (Some(coefficients), Some(exponents)) = (coefficients, exponents) else {
            continue;
        };
        allocate::baps(params, curve, v, &mut bap);
        m.add(coefficients, exponents, &bap, (curve.start, curve.end));
    }
    m.write(s);
}

/// Pads the frame to its size, writes what follows the last block and the CRCs.
pub(crate) fn finish(mut w: Writer, cx: &Frame<'_>) -> Vec<u8> {
    let total = cx.words * 16;
    while w.bits() < total - CLOSING {
        let n = (total - CLOSING - w.bits()).min(32) as u32;
        w.put(0, n);
    }
    w.put(0, 2); // auxdatae, then crcrsv or encinfo
    w.put(0, 16);
    let mut bytes = w.finish(total);
    let size = bytes.len();
    if cx.ac3() {
        let part = first_part(size);
        let crc1 = solve_leading(crc16(bytes.get(4..part).unwrap_or_default()), part - 4);
        if let Some(slot) = bytes.get_mut(2..4) {
            slot.copy_from_slice(&crc1.to_be_bytes());
        }
        set_last_crc(&mut bytes, part);
    } else {
        set_last_crc(&mut bytes, 2);
    }
    bytes
}

/// Writes `crc2` over the bytes from `from` to the end, setting the reserved bit before it if
/// the CRC would read as a sync word (4.4.5.1).
fn set_last_crc(bytes: &mut [u8], from: usize) {
    let size = bytes.len();
    for _ in 0..2 {
        let crc = crc16(bytes.get(from..size - 2).unwrap_or_default());
        if let Some(slot) = bytes.get_mut(size - 2..) {
            slot.copy_from_slice(&crc.to_be_bytes());
        }
        if crc != 0x0b77 {
            return;
        }
        if let Some(byte) = bytes.get_mut(size - 3) {
            *byte |= 1;
        }
    }
}

/// The 16-bit word that, put before `len` bytes whose CRC is `crc`, makes the CRC of the whole
/// zero: `crc`·x^−(8·len + 16) modulo the generator, since the CRC of a word followed by `len`
/// zero bytes is the word times x^(8·len + 16). Dividing by x is linear, so eight divisions at
/// once take the value's low byte through [`DIVIDE_BY_X8`] and shift the rest down.
fn solve_leading(crc: u16, len: usize) -> u16 {
    let mut v = crc;
    for _ in 0..len + 2 {
        v = (v >> 8)
            ^ DIVIDE_BY_X8
                .get(usize::from(v & 0xff))
                .copied()
                .unwrap_or(0);
    }
    v
}

/// Each byte divided by x eight times modulo the generator.
const DIVIDE_BY_X8: [u16; 256] = divide_by_x8();

#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get_mut; b runs from 0 to 255 over a table of that size"
)]
const fn divide_by_x8() -> [u16; 256] {
    let mut table = [0u16; 256];
    let mut b = 0;
    while b < 256 {
        let mut v = b as u16;
        let mut bit = 0;
        while bit < 8 {
            // Dividing by x: the generator's constant term is 1, so an odd value has it added
            // first.
            v = if v & 1 == 0 {
                v >> 1
            } else {
                (v ^ 0x8005) >> 1 | 0x8000
            };
            bit += 1;
        }
        table[b] = v;
        b += 1;
    }
    table
}

#[cfg(test)]
mod tests;
