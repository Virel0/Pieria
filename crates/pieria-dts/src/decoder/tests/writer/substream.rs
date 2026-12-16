//! The DTS-HD extension substream after a crafted core frame (ETSI TS 102 114, 7.5): one asset
//! that extends the core with XBR, XXCH or X96, and may carry a lossless frame.

use super::{Spec, Writer};

/// Annex B's CRC.
fn crc16(data: &[u8]) -> u16 {
    crate::xll::crc16(data)
}

/// What a crafted substream's asset holds.
pub(super) struct Parts<'a> {
    pub(super) xbr: Option<&'a [u8]>,
    pub(super) xxch: Option<&'a [u8]>,
    pub(super) x96: Option<&'a [u8]>,
    pub(super) xll: Option<(&'a [u8], usize)>,
    pub(super) in_core: u32,
    /// The asset's rate (table 8-5's `sFreqIndex`).
    pub(super) rate: u32,
}

/// A DTS-HD extension substream (table 7-2) with one asset (tables 7-5 to 7-7) that extends the
/// core substream's core with `parts`.
pub(super) fn substream(core: &Spec, parts: &Parts<'_>) -> Vec<u8> {
    let Parts {
        xbr,
        xxch,
        x96,
        xll,
        in_core,
        rate,
    } = *parts;
    let channels = xll.map_or(core.channels + usize::from(core.lff > 0), |(_, c)| c);
    let mut a = Writer::default();
    a.put(0, 9); // nuAssetDescriptFsize, set below
    a.put(0, 3);
    a.put(0, 3); // no type, language or text
    a.put(23, 5);
    a.put(rate, 4);
    a.put(channels as u32 - 1, 8);
    a.put(1, 1); // one-to-one
    a.put(0, usize::from(channels > 2) + usize::from(channels > 6));
    a.put(0, 1); // no speaker mask
    a.put(0, 3); // no remapping
    a.put(0, 2); // no DRC or dialogue normalisation
    a.put(0, 2); // coding mode 0
    let has = |x: Option<&[u8]>, bit: u32| if x.is_some() { bit } else { 0 };
    let lossless = if xll.is_some() { 0x200 } else { 0 };
    let components =
        0x001 | in_core | has(xbr, 0x020) | has(xxch, 0x040) | has(x96, 0x080) | lossless;
    a.put(components, 12);
    if let Some(x) = xbr {
        a.put(x.len() as u32 - 1, 14);
    }
    if let Some(x) = xxch {
        a.put(x.len() as u32 - 1, 14);
    }
    if let Some(x) = x96 {
        a.put(x.len() as u32 - 1, 12);
    }
    if let Some((x, _)) = xll {
        // Its size, a sync word at its start without delay, the stream ID.
        a.put(x.len() as u32 - 1, 16);
        a.put(1, 1);
        a.put(0, 4 + 5 + 1 + 16 + 3);
    }
    a.put(0, 2);
    let mut asset = a.bytes;
    let len = asset.len() as u32 - 1;
    asset[0] = (len >> 1) as u8;
    asset[1] = (asset[1] & 0x7f) | ((len & 1) as u8) << 7;
    let data: Vec<u8> = [
        xbr.unwrap_or_default(),
        xxch.unwrap_or_default(),
        x96.unwrap_or_default(),
        xll.map(|(x, _)| x).unwrap_or_default(),
    ]
    .concat();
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
