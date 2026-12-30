//! What comes before a stream's pictures: annex L's sequence layer, or the Advanced profile's
//! sequence and entry-point headers (clause 6).

use pieria_headers::vc1::Profile;

use super::{Config, Writer, escaped};

/// The units before the first picture.
pub(super) fn start(c: &Config, frames: usize) -> Vec<Vec<u8>> {
    if !c.advanced() {
        let mut w = Writer::default();
        w.put(if c.profile == Profile::Main { 4 } else { 0 }, 4);
        w.put(7, 3); // FRMRTQ_POSTPROC
        w.put(31, 5); // BITRTQ_POSTPROC
        w.bit(c.loop_filter);
        w.bit(false); // Reserved3
        w.bit(false); // MULTIRES
        w.bit(true); // Reserved4
        w.bit(c.fast_uv_mc);
        w.bit(c.extended_mv);
        w.put(u32::from(c.dquant), 2);
        w.bit(c.vstransform);
        w.bit(false); // Reserved5
        w.bit(c.overlap);
        w.bit(false); // SYNCMARKER
        w.bit(c.range_reduction);
        w.put(u32::from(c.max_b_frames), 3);
        w.put(u32::from(c.quantizer), 2);
        w.bit(false); // FINTERPFLAG
        w.bit(true); // Reserved6
        let mut layer = Vec::new();
        layer.extend((0xC500_0000u32 | frames as u32).to_le_bytes());
        layer.extend(4u32.to_le_bytes());
        layer.extend(&w.bytes);
        layer.extend(c.size.1.to_le_bytes());
        layer.extend(c.size.0.to_le_bytes());
        layer.extend(12u32.to_le_bytes());
        layer.extend([0u8; 8]);
        layer.extend(25u32.to_le_bytes());
        return vec![layer];
    }
    let mut seq = Writer::default();
    seq.put(3, 2); // PROFILE
    seq.put(3, 3); // LEVEL
    seq.put(1, 2); // COLORDIFF_FORMAT
    seq.put(7, 3);
    seq.put(31, 5);
    seq.bit(false); // POSTPROCFLAG
    seq.put((c.size.0 - 2) / 2, 12);
    seq.put((c.size.1 - 2) / 2, 12);
    seq.bit(c.pulldown);
    seq.bit(c.interlace);
    seq.bit(false); // TFCNTRFLAG
    seq.bit(false); // FINTERPFLAG
    seq.bit(true); // RESERVED
    seq.bit(false); // PSF
    seq.bit(false); // DISPLAY_EXT
    seq.bit(false); // HRD_PARAM_FLAG
    seq.stop();
    let mut entry = Writer::default();
    entry.bit(false); // BROKEN_LINK
    entry.bit(true); // CLOSED_ENTRY
    entry.bit(false); // PANSCAN_FLAG
    entry.bit(c.refdist); // REFDIST_FLAG
    entry.bit(c.loop_filter);
    entry.bit(c.fast_uv_mc);
    entry.bit(c.extended_mv);
    entry.put(u32::from(c.dquant), 2);
    entry.bit(c.vstransform);
    entry.bit(c.overlap);
    entry.put(u32::from(c.quantizer), 2);
    entry.bit(false); // CODED_SIZE_FLAG
    if c.extended_mv {
        entry.bit(c.extended_dmv);
    }
    for map in c.range_map {
        entry.bit(map.is_some());
        if let Some(m) = map {
            entry.put(u32::from(m), 3);
        }
    }
    entry.stop();
    vec![unit(0x0F, &seq.bytes), unit(0x0E, &entry.bytes)]
}

/// A BDU: its suffix and its payload, emulation prevented.
pub(super) fn unit(suffix: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![suffix];
    out.extend(escaped(payload));
    out
}
