//! Hand-built HEVC units for the unit tests: a 64x64 4:2:0 picture of 8-bit samples, coding
//! tree blocks of 64x64, unless said otherwise.

use pieria_core::Limits;

use super::pps::{Pps, parse_picture};
use super::rps::ShortTermRps;
use super::slice::{SliceHeader, parse_slice_header};
use super::sps::{Sps, parse_sequence};
use super::unit::NalHeader;
use crate::test_bits::{pack, se, ue};

/// Fields for [`crate::test_bits::pack`].
pub(crate) type Fields = Vec<(u64, u32)>;

/// A NAL unit of type `nal_type` in the base layer, temporal sub-layer 0, whose RBSP is
/// `fields` then the stop bit, with emulation prevention bytes put in.
pub(crate) fn unit(nal_type: u8, fields: &[(u64, u32)]) -> Vec<u8> {
    let mut all = fields.to_vec();
    all.push((1, 1));
    let mut nal = vec![nal_type << 1, 1];
    nal.extend(crate::nal::emulation_prevented(&pack(&all)));
    nal
}

/// `profile_tier_level( 1, sub_layers )` for Main at level 3, no sub-layer sending its own.
pub(crate) fn ptl(sub_layers: u64) -> Fields {
    let mut f = vec![(0, 2), (0, 1), (1, 5), (0x6000_0000, 32), (0b1001, 4)];
    f.extend([(0, 43), (0, 1), (90, 8)]);
    for _ in 0..sub_layers {
        f.extend([(0, 1), (0, 1)]);
    }
    if sub_layers > 0 {
        f.push((0, 2 * (8 - sub_layers as u32)));
    }
    f
}

/// What a test sequence parameter set says, field by field.
#[derive(Clone)]
pub(crate) struct SpsSpec {
    pub(crate) sub_layers: u64,
    pub(crate) id: u64,
    pub(crate) chroma: u64,
    pub(crate) size: (u64, u64),
    pub(crate) window: Option<[u64; 4]>,
    pub(crate) depths: (u64, u64),
    pub(crate) lsb_minus4: u64,
    /// `(buffering_minus1, reorder, latency_plus1)` for each sub-layer sent; one entry sends
    /// only the highest's.
    pub(crate) ordering: Vec<(u64, u64, u64)>,
    /// The four block size fields and the two depths.
    pub(crate) blocks: [u64; 6],
    /// `scaling_list_enabled_flag`, and the lists' fields if it sends them.
    pub(crate) scaling: Option<Option<Fields>>,
    pub(crate) pcm: Option<Fields>,
    /// `num_short_term_ref_pic_sets` and the sets' fields.
    pub(crate) sets: Fields,
    pub(crate) long_term: Option<Fields>,
    pub(crate) vui: Option<Fields>,
    /// The extension fields after `sps_extension_present_flag`, if it is set.
    pub(crate) extension: Option<Fields>,
}

impl Default for SpsSpec {
    fn default() -> Self {
        Self {
            sub_layers: 0,
            id: 0,
            chroma: 1,
            size: (64, 64),
            window: None,
            depths: (0, 0),
            lsb_minus4: 4,
            ordering: vec![(4, 2, 0)],
            blocks: [0, 3, 0, 3, 1, 1],
            scaling: None,
            pcm: None,
            sets: vec![ue(0)],
            long_term: None,
            vui: None,
            extension: None,
        }
    }
}

impl SpsSpec {
    /// The RBSP's fields.
    pub(crate) fn fields(&self) -> Fields {
        let mut f = vec![(0, 4), (self.sub_layers, 3), (1, 1)];
        f.extend(ptl(self.sub_layers));
        f.extend([ue(self.id), ue(self.chroma)]);
        if self.chroma == 3 {
            f.push((0, 1));
        }
        f.extend([ue(self.size.0), ue(self.size.1)]);
        match self.window {
            Some(w) => {
                f.push((1, 1));
                f.extend(w.map(ue));
            }
            None => f.push((0, 1)),
        }
        f.extend([ue(self.depths.0), ue(self.depths.1), ue(self.lsb_minus4)]);
        f.push((u64::from(self.ordering.len() > 1), 1));
        for &(buffering, reorder, latency) in &self.ordering {
            f.extend([ue(buffering), ue(reorder), ue(latency)]);
        }
        f.extend(self.blocks.map(ue));
        match &self.scaling {
            None => f.push((0, 1)),
            Some(None) => f.extend([(1, 1), (0, 1)]),
            Some(Some(lists)) => {
                f.extend([(1, 1), (1, 1)]);
                f.extend(lists);
            }
        }
        f.extend([(0, 1), (1, 1)]); // amp off, SAO on
        optional(&mut f, self.pcm.as_ref());
        f.extend(&self.sets);
        optional(&mut f, self.long_term.as_ref());
        f.extend([(1, 1), (1, 1)]); // temporal MVP, strong intra smoothing
        optional(&mut f, self.vui.as_ref());
        optional(&mut f, self.extension.as_ref());
        f
    }

    /// The whole NAL unit.
    pub(crate) fn nal(&self) -> Vec<u8> {
        unit(33, &self.fields())
    }

    /// The set it reads as.
    pub(crate) fn read(&self) -> Result<Sps, pieria_core::Error> {
        parse_sequence(&self.nal(), &Limits::default())
    }
}

/// A presence flag, then `fields` if present.
fn optional(f: &mut Fields, fields: Option<&Fields>) {
    f.push((u64::from(fields.is_some()), 1));
    if let Some(fields) = fields {
        f.extend(fields);
    }
}

/// A picture parameter set's fields up to `tiles_enabled_flag`, for sequence 0 and picture
/// parameter set `id`: no dependent slices, no output flag, `extra` extra slice header bits,
/// one reference each way, QP 26, no transform skip or QP deltas, no chroma offsets, and the
/// weighted prediction flags.
pub(crate) fn pps_start(id: u64, extra: u64, weighted: (bool, bool)) -> Fields {
    let mut f = vec![ue(id), ue(0), (0, 1), (0, 1), (extra, 3), (0, 1), (0, 1)];
    f.extend([
        ue(0),
        ue(0),
        se(0),
        (0, 1),
        (0, 1),
        (0, 1),
        se(0),
        se(0),
        (0, 1),
    ]);
    f.extend([
        (u64::from(weighted.0), 1),
        (u64::from(weighted.1), 1),
        (0, 1),
    ]);
    f
}

/// The rest of a picture parameter set after its start: no tiles, no WPP, loop filter across
/// slices, no deblocking control, no scaling lists, no list modification, merge level 2, no
/// header extension, no extensions.
pub(crate) fn pps_rest() -> Fields {
    vec![
        (0, 1),
        (0, 1),
        (1, 1),
        (0, 1),
        (0, 1),
        (0, 1),
        ue(0),
        (0, 1),
        (0, 1),
    ]
}

/// Reads a picture parameter set built from `fields` under `sps`.
pub(crate) fn pps(fields: &[(u64, u32)], sps: &Sps) -> Result<Pps, pieria_core::Error> {
    parse_picture(&unit(34, fields), sps)
}

/// A sequence of 64x64 pictures buffering `buffering_minus1` + 1, reordering `reorder` and
/// with a latency of `latency_plus1` (0 for none), with 8-bit order count LSBs.
pub(crate) fn sps_with(buffering_minus1: u64, reorder: u64, latency_plus1: u64) -> SpsSpec {
    SpsSpec {
        ordering: vec![(buffering_minus1, reorder, latency_plus1)],
        ..SpsSpec::default()
    }
}

/// The first slice of an I picture of type `nal_type` with order count LSB `lsb` and no
/// reference picture set: read from an IDR slice, its type then changed.
pub(crate) fn header(nal_type: u8, lsb: u32) -> SliceHeader {
    let sps = SpsSpec::default().read().unwrap();
    let mut f = pps_start(0, 0, (false, false));
    f.extend(pps_rest());
    let pps = pps(&f, &sps).unwrap();
    let f = [
        (1, 1),
        (0, 1),
        ue(0),
        ue(2),
        (0, 1),
        (0, 1),
        se(0),
        (1, 1),
        (1, 1),
    ];
    let nal = unit(NalHeader::IDR_W_RADL, &f);
    let mut s = parse_slice_header(&nal, &sps, &pps, None, &Limits::default()).unwrap();
    s.nal.nal_unit_type = nal_type;
    s.slice_pic_order_cnt_lsb = lsb;
    if !s.nal.is_idr() {
        s.short_term_ref_pic_set = Some(ShortTermRps::default());
    }
    s
}
