//! A lossless (XLL) frame whose residual is zero (ETSI TS 102 114, clause 8), as
//! `tests/files/xll_writer.py` writes one: one channel set of 24-bit channels at 48 or 96 kHz,
//! no prediction, binary codes of no bits. ffmpeg's decode of a stream that carries it after each
//! core frame is its fixed-point decode of the core, with the core's extensions.

use super::Writer;

/// Annex B's CRC.
fn crc16(data: &[u8]) -> [u8; 2] {
    crate::xll::crc16(data).to_be_bytes()
}

/// The bits of a channel set's speaker mask.
const MASK_BITS: usize = 11;
/// Bits of each binary code parameter, for 24-bit channels.
const PARAMETER_BITS: usize = 5;

/// A zero-residual frame of `samples` samples at 48 kHz, in two segments, for the speakers of
/// `mask`.
pub(in crate::decoder) fn zero(mask: u32, samples: usize) -> Vec<u8> {
    zero_at(mask, samples, 12)
}

/// [`zero`] at the rate `sFreqIndex` `rate` gives (table 8-5), in four segments at 88.2 and
/// 96 kHz.
pub(in crate::decoder) fn zero_at(mask: u32, samples: usize, rate: u32) -> Vec<u8> {
    let n = mask.count_ones() as usize;
    let mut h = Writer::default();
    h.put(0, 10); // nCSHeaderSize, set below
    h.put(n as u32 - 1, 4);
    h.put(0, n); // no residual over the core's channels is coded apart
    h.put(23, 5);
    h.put(23, 5);
    h.put(rate, 4);
    h.put(0, 4);
    h.put(1, 1); // primary
    h.put(0, 1); // no downmix
    h.put(1, 1); // in the hierarchy
    h.put(1, 1); // speaker mask
    h.put(mask, MASK_BITS);
    h.put(0, 1); // no pairwise decorrelation
    h.put(0, 4 * n); // no adaptive prediction
    h.put(0, 2 * n); // nor fixed
    let mut set = h.bytes;
    let size = set.len() + 2;
    set[0] = ((size - 1) >> 2) as u8;
    set[1] = (set[1] & 0x3F) | (((size - 1) & 3) << 6) as u8;
    let crc = crc16(&set);
    set.extend(crc);
    // Each segment: its coding parameters, all binary codes of no bits, so no samples.
    let mut first = Writer::default();
    first.put(0, 1 + n);
    for _ in 0..2 * n {
        first.put(0, PARAMETER_BITS);
    }
    let mut second = Writer::default();
    second.put(0, 2 + n);
    for _ in 0..n {
        second.put(0, PARAMETER_BITS);
    }
    // ffmpeg's decoder takes at most 512 samples a segment.
    let count = if matches!(rate, 7 | 13) { 4 } else { 2 };
    let mut segments = vec![first.bytes];
    segments.resize(count, second.bytes);
    let size_bits = (segments.iter().map(Vec::len).max().unwrap_or(1) - 1)
        .max(1)
        .ilog2() as usize
        + 1;
    let mut navigation = Writer::default();
    for s in &segments {
        navigation.put(s.len() as u32 - 1, size_bits);
    }
    let mut body = set;
    let navigation = navigation.bytes;
    body.extend(&navigation);
    body.extend(crc16(&navigation));
    body.extend(segments.concat());
    let length_bits = samples / count;
    let header = |frame_bits: usize, header_size: usize, total: usize| {
        let mut w = Writer::default();
        w.put(0x41A2_9547, 32);
        w.put(0, 4);
        w.put(header_size as u32 - 1, 8);
        w.put(frame_bits as u32 - 1, 5);
        w.put(total as u32 - 1, frame_bits);
        w.put(0, 4); // one channel set
        w.put(count.ilog2(), 4); // two or four segments
        w.put(length_bits.ilog2(), 4);
        w.put(size_bits as u32 - 1, 5);
        w.put(0, 2 + 1); // no band CRCs, no MSB and LSB split
        w.put(MASK_BITS as u32 - 1, 5);
        w.bytes
    };
    let (frame_bits, header_size, total) = (8..33)
        .map(|frame_bits| {
            let header_size = header(frame_bits, 1, 1).len() + 2;
            let total = (header_size + body.len()).next_multiple_of(4);
            (frame_bits, header_size, total)
        })
        .find(|&(bits, _, total)| total - 1 < 1 << bits)
        .unwrap();
    let mut frame = header(frame_bits, header_size, total);
    let crc = crc16(&frame[4..]);
    frame.extend(crc);
    frame.extend(body);
    frame.resize(total, 0);
    frame
}
