//! Ways into the layers the crate doesn't export, for the fuzz targets (`fuzz/`). Not part of
//! the crate's interface.

use crate::celt::{BANDS, CeltDecoder, MAX_FRAME};
use crate::range::RangeDecoder;

/// A distribution for [`range`] to read with.
const ICDF: [u8; 6] = [250, 200, 120, 40, 3, 0];

/// Reads `frame` with the range decoder, each read chosen by the next byte of `ops`, and checks
/// every value is within its range and the bits used only grow.
pub fn range(ops: &[u8], frame: &[u8]) {
    let mut rd = RangeDecoder::new(frame);
    let mut tell = rd.tell();
    for &op in ops {
        let arg = u32::from(op >> 3);
        match op & 7 {
            0 => {
                rd.bit_logp(1 + arg % 15);
            }
            1 => assert!(rd.icdf(&ICDF, 8) < ICDF.len()),
            2 => {
                let ft = 2 + arg * 977;
                assert!(rd.uint(ft) < ft);
            }
            3 => {
                let bits = 1 + arg % 25;
                assert!(rd.bits(bits) < 1 << bits);
            }
            4 => {
                let ft = 2 + arg;
                let s = rd.decode(ft);
                assert!(s < ft);
                rd.update(s, s + 1, ft);
            }
            5 => {
                let s = rd.decode_bin(1 + arg % 15);
                assert!(s < 1 << (1 + arg % 15));
                rd.update(s, s + 1, 1 << (1 + arg % 15));
            }
            _ => {
                let frac = rd.tell_frac();
                assert!(frac <= (rd.tell() as u32) << 3 && frac + 8 > (rd.tell() as u32) << 3);
            }
        }
        let now = rd.tell();
        assert!(now >= tell, "the bits used only grow");
        tell = now;
    }
}

/// Decodes `frames` in turn as CELT frames of `n` samples (120 to 960) in `stream` coded
/// channels (1 or 2) for `channels` output channels, coding bands up to `end`, and checks every
/// sample is finite.
pub fn celt(frames: &[&[u8]], n: usize, channels: usize, stream: usize, end: usize) {
    let mut celt = CeltDecoder::new(channels.clamp(1, 2));
    celt.set_stream_channels(stream);
    celt.end = end.clamp(1, BANDS);
    let mut out = vec![0.0; 2 * MAX_FRAME];
    for frame in frames {
        let mut rd = RangeDecoder::new(frame);
        celt.decode(&mut rd, n, &mut out, MAX_FRAME);
        assert!(out.iter().all(|s| s.is_finite()));
    }
}
