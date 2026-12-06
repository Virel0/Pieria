//! Writing a frame's header, side information and main data, in the layout
//! `docs/observations/mp3-layout.md` records.

use super::granule::{Coded, switched_region0};
use super::layout;
use super::scalefac;
use super::settings::Settings;
use super::writer::Writer;
use crate::tables::scale::LONG_EDGES;

/// A frame's granules (by granule, then channel) and how they are coded.
#[derive(Debug, Clone, Default)]
pub(crate) struct Frame {
    pub(crate) granules: Vec<[Coded; 2]>,
    /// MPEG-1's scale factor selection information of each channel.
    pub(crate) scfsi: [u8; 2],
    /// Joint stereo with mid/side.
    pub(crate) mid_side: bool,
    /// The bit rate index and padding planned (for a quality, chosen when written).
    pub(crate) index: u8,
    pub(crate) padded: bool,
    /// The noise offset its granules were quantized at.
    pub(crate) offset: i32,
}

/// The four-byte header: no CRC, the original bit set as LAME sets it.
pub(crate) fn header(
    settings: &Settings,
    bitrate_index: u8,
    padded: bool,
    mid_side: bool,
) -> [u8; 4] {
    let version = match settings.version() {
        0 => 3,
        1 => 2,
        _ => 0,
    };
    let (mode, extension) = match (settings.channels, settings.stereo, mid_side) {
        (1, _, _) => (3, 0),
        (_, super::settings::Stereo::LeftRight, _) => (0, 0),
        (_, _, ms) => (1, if ms { 2 } else { 0 }),
    };
    let word: u32 = 0x7FF << 21
        | version << 19
        | 1 << 17
        | 1 << 16
        | u32::from(bitrate_index & 15) << 12
        | u32::from(settings.rate_index().unwrap_or(0)) << 10
        | u32::from(padded) << 9
        | mode << 6
        | extension << 4
        | 1 << 2;
    word.to_be_bytes()
}

/// Where region 0 ends for a granule of `block_type`, if it switches windows.
pub(crate) fn switched(settings: &Settings, block_type: u8) -> Option<usize> {
    (block_type != 0).then(|| switched_region0(settings, block_type))
}

/// Writes the side information with `main_data_begin`.
pub(crate) fn side_info(
    w: &mut Writer,
    settings: &Settings,
    main_data_begin: usize,
    frame: &Frame,
) {
    let lsf = settings.lsf();
    let channels = usize::from(settings.channels);
    w.put(main_data_begin as u32, if lsf { 8 } else { 9 });
    let private = match (lsf, channels) {
        (false, 1) => 5,
        (false, _) => 3,
        (true, 1) => 1,
        (true, _) => 2,
    };
    w.put(0, private);
    if !lsf {
        for &s in frame.scfsi.iter().take(channels) {
            w.put(u32::from(s), 4);
        }
    }
    for granule in &frame.granules {
        for c in granule.iter().take(channels) {
            w.put(c.bits(), 12);
            w.put(u32::from(c.big_values), 9);
            w.put(u32::from(c.global_gain), 8);
            w.put(u32::from(c.scalefac_compress), if lsf { 9 } else { 4 });
            let switching = c.block_type != 0;
            w.put(u32::from(switching), 1);
            if switching {
                w.put(u32::from(c.block_type), 2);
                w.put(0, 1);
                for &t in c.tables.iter().take(2) {
                    w.put(u32::from(t), 5);
                }
                for &g in &c.subblock_gain {
                    w.put(u32::from(g), 3);
                }
            } else {
                for &t in &c.tables {
                    w.put(u32::from(t), 5);
                }
                w.put(u32::from(c.region0_count), 4);
                w.put(u32::from(c.region1_count), 3);
            }
            if !lsf {
                w.put(u32::from(c.preflag), 1);
            }
            w.put(u32::from(c.scalefac_scale), 1);
            w.put(u32::from(c.count1_table), 1);
        }
    }
}

/// Writes the main data: each granule and channel's scale factors, then its Huffman data.
pub(crate) fn main_data(w: &mut Writer, settings: &Settings, frame: &Frame) {
    let lsf = settings.lsf();
    let edges = LONG_EDGES
        .get(settings.rate_table())
        .unwrap_or(&LONG_EDGES[0]);
    let channels = usize::from(settings.channels);
    for (gr, granule) in frame.granules.iter().enumerate() {
        for (ch, c) in granule.iter().enumerate().take(channels) {
            let scfsi = if gr == 1 {
                frame.scfsi.get(ch).copied().unwrap_or(0)
            } else {
                0
            };
            scalefac::write(w, c, scfsi, lsf);
            layout::write(w, c, edges, switched(settings, c.block_type));
        }
    }
}
