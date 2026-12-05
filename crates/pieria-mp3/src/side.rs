//! Side information (`docs/observations/mp3-layout.md`): where each granule's main data
//! starts, and each granule and channel's lengths, gain, block type, tables and regions.

use pieria_core::Error;

use crate::bits::Bits;
use crate::header::Header;

/// One granule of one channel's side information.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Granule {
    /// Bits of scale factors and Huffman data.
    pub(crate) part2_3_length: u16,
    /// Pairs of values in the big-values region.
    pub(crate) big_values: u16,
    pub(crate) global_gain: u8,
    /// 4 bits (MPEG-1) or 9 (MPEG-2 and 2.5).
    pub(crate) scalefac_compress: u16,
    /// 0 for a long block without window switching, else 1 to 3.
    pub(crate) block_type: u8,
    pub(crate) mixed: bool,
    /// The Huffman table of each region (two with window switching).
    pub(crate) tables: [u8; 3],
    pub(crate) subblock_gain: [u8; 3],
    pub(crate) region0_count: u8,
    pub(crate) region1_count: u8,
    pub(crate) preflag: bool,
    pub(crate) scalefac_scale: bool,
    pub(crate) count1_table: bool,
}

/// A frame's side information.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SideInfo {
    /// How many bytes before this frame's main data area its main data starts.
    pub(crate) main_data_begin: u16,
    /// MPEG-1's scale factor selection information, four bits per channel.
    pub(crate) scfsi: [u8; 2],
    /// By granule, then channel.
    pub(crate) granules: [[Granule; 2]; 2],
}

impl SideInfo {
    /// Reads the side information of a frame whose header is `header` from `data`, which
    /// starts with the side information.
    pub(crate) fn parse(header: &Header, data: &[u8]) -> Result<Self, Error> {
        if data.len() < header.side_length() {
            return Err(Error::Truncated {
                at: data.len() as u64,
            });
        }
        let lsf = header.lsf();
        let channels = header.channels();
        let mut bits = Bits::new(data, 0);
        let mut side = Self {
            main_data_begin: bits.read(if lsf { 8 } else { 9 }) as u16,
            ..Self::default()
        };
        bits.skip(match (lsf, channels) {
            (false, 1) => 5,
            (false, _) => 3,
            (true, 1) => 1,
            (true, _) => 2,
        });
        if !lsf {
            for scfsi in side.scfsi.iter_mut().take(channels) {
                *scfsi = bits.read(4) as u8;
            }
        }
        for granule in side.granules.iter_mut().take(header.granules()) {
            for g in granule.iter_mut().take(channels) {
                *g = read_granule(&mut bits, lsf)?;
            }
        }
        Ok(side)
    }
}

fn read_granule(bits: &mut Bits<'_>, lsf: bool) -> Result<Granule, Error> {
    let mut g = Granule {
        part2_3_length: bits.read(12) as u16,
        big_values: bits.read(9) as u16,
        global_gain: bits.read(8) as u8,
        scalefac_compress: bits.read(if lsf { 9 } else { 4 }) as u16,
        ..Granule::default()
    };
    if g.big_values > 288 {
        return Err(Error::Invalid {
            at: 0,
            what: "an MP3 granule of more than 288 value pairs",
        });
    }
    if bits.bit() {
        g.block_type = bits.read(2) as u8;
        if g.block_type == 0 {
            return Err(Error::Invalid {
                at: 0,
                what: "an MP3 granule switching to block type 0",
            });
        }
        g.mixed = bits.bit();
        g.tables = [bits.read(5) as u8, bits.read(5) as u8, 0];
        for gain in &mut g.subblock_gain {
            *gain = bits.read(3) as u8;
        }
        // Region 0 ends at the eighth long band, or with short blocks the ninth short band's
        // lines (mp3-layout.md); region 1 runs to the end of the big values.
        g.region0_count = if g.block_type == 2 && !g.mixed { 8 } else { 7 };
        g.region1_count = 20;
    } else {
        g.tables = [bits.read(5) as u8, bits.read(5) as u8, bits.read(5) as u8];
        g.region0_count = bits.read(4) as u8;
        g.region1_count = bits.read(3) as u8;
    }
    if !lsf {
        g.preflag = bits.bit();
    }
    g.scalefac_scale = bits.bit();
    g.count1_table = bits.bit();
    Ok(g)
}
