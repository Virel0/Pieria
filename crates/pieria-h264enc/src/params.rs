//! The level, the parameter sets and the slice headers of the streams the encoder writes
//! (ITU-T H.264, 7.3.2.1, 7.3.2.2, 7.3.3 and annexes A and E).

use pieria_core::Error;

use crate::bits::{BitWriter, nal};
use pieria_videnc::signal::Signal;

/// Table A-1's limits for levels 1 to 6.2, leaving out 1b: `level_idc`, MaxMBPS (macroblocks a
/// second), MaxFS (macroblocks a frame), MaxDpbMbs (macroblocks of pictures held), MaxBR and
/// MaxCPB (the bit rate and the buffer, in [`RATE_UNIT`]s) and MinCR (how much smaller than its
/// samples a picture is at least).
const LEVELS: [(u8, [u64; 6]); 19] = [
    (10, [1_485, 99, 396, 64, 175, 2]),
    (11, [3_000, 396, 900, 192, 500, 2]),
    (12, [6_000, 396, 2_376, 384, 1_000, 2]),
    (13, [11_880, 396, 2_376, 768, 2_000, 2]),
    (20, [11_880, 396, 2_376, 2_000, 2_000, 2]),
    (21, [19_800, 792, 4_752, 4_000, 4_000, 2]),
    (22, [20_250, 1_620, 8_100, 4_000, 4_000, 2]),
    (30, [40_500, 1_620, 8_100, 10_000, 10_000, 2]),
    (31, [108_000, 3_600, 18_000, 14_000, 14_000, 4]),
    (32, [216_000, 5_120, 20_480, 20_000, 20_000, 4]),
    (40, [245_760, 8_192, 32_768, 20_000, 25_000, 4]),
    (41, [245_760, 8_192, 32_768, 50_000, 62_500, 2]),
    (42, [522_240, 8_704, 34_816, 50_000, 62_500, 2]),
    (50, [589_824, 22_080, 110_400, 135_000, 135_000, 2]),
    (51, [983_040, 36_864, 184_320, 240_000, 240_000, 2]),
    (52, [2_073_600, 36_864, 184_320, 240_000, 240_000, 2]),
    (60, [4_177_920, 139_264, 696_320, 240_000, 240_000, 2]),
    (61, [8_355_840, 139_264, 696_320, 480_000, 480_000, 2]),
    (62, [16_711_680, 139_264, 696_320, 800_000, 800_000, 2]),
];

/// High profile's bits, or bits a second, for each unit of MaxCPB and MaxBR (table A-2's
/// `cpbBrVclFactor`).
const RATE_UNIT: u64 = 1_250;

/// Bits of `frame_num` and of the order count's low part: enough that consecutive pictures
/// always differ, as each picture is a reference and refers to the one before.
const COUNT_BITS: u32 = 8;

/// The QP `pic_init_qp_minus26` gives.
const INIT_QP: i32 = 26;

/// What a stream asks of its level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Needs {
    /// Macroblocks across and down.
    size: [u64; 2],
    /// Frames a second, a numerator and a denominator.
    rate: [u32; 2],
    /// Pictures held.
    held: u64,
    /// Bits a second and of the buffer, 0 where none are promised.
    bits: u64,
    buffer: u64,
}

/// The lowest level that takes `needs` (A.3.2 and A.3.3), with its MaxMBPS and MinCR.
fn level(needs: &Needs) -> Option<(u8, u64, u64)> {
    let [num, den] = needs.rate.map(u64::from);
    let [width, height] = needs.size;
    let size = width * height;
    let fits = |&&(idc, [speed, most, held, bits, buffer, _]): &&(u8, [u64; 6])| {
        // However small they are, pictures come no faster than this (`fR`, A.3).
        let fastest = if idc < 60 { 172 } else { 300 };
        size <= most
            && num <= fastest * den
            && width * width <= 8 * most
            && height * height <= 8 * most
            && size * num <= speed * den
            && size * needs.held <= held
            && needs.bits <= bits * RATE_UNIT
            && needs.buffer <= buffer * RATE_UNIT
    };
    let found = LEVELS.iter().find(fits)?;
    let (idc, [speed, .., least]) = *found;
    Some((idc, speed, least))
}

/// The shape of a stream's pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shape {
    /// Width and height in luma samples, both even.
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// Frames a second, a numerator and a denominator.
    pub(crate) rate: [u32; 2],
    /// The most B pictures in a row.
    pub(crate) between: usize,
    level: u8,
    /// The most bits a picture may take at that level (A.3.3).
    pub(crate) most: u64,
    /// The pixels' shape, width to height, where the stream is to say it.
    pub(crate) aspect: Option<[u16; 2]>,
    /// What it is to say of their colours.
    pub(crate) signal: Signal,
}

/// The reference pictures kept where B pictures are predicted from others: the ones before and
/// after, the B picture between them, and one more, as the oldest coded goes first (8.2.5.3).
const PYRAMID_KEPT: u32 = 4;

impl Shape {
    /// The shape of `width` × `height` pictures at `rate` with up to `between` B pictures in a
    /// row, whose stream keeps to `bits`, a second and in the buffer, 0 for no promise; refused
    /// where no level takes them, or where 4:2:0 can't show the size (7.4.2.1.1: cropping goes
    /// by two samples).
    pub(crate) fn new(
        [width, height]: [u32; 2],
        rate: [u32; 2],
        between: usize,
        [bits, buffer]: [u64; 2],
    ) -> Result<Self, Error> {
        if width == 0 || height == 0 || rate.contains(&0) {
            return Err(Error::Invalid {
                at: 0,
                what: "H.264 encoder settings",
            });
        }
        if !width.is_multiple_of(2) || !height.is_multiple_of(2) {
            return Err(Error::Unsupported {
                at: 0,
                what: "H.264 pictures of an odd width or height",
            });
        }
        let blocks = |side: u32| u64::from(side.div_ceil(16));
        let needs = Needs {
            size: [blocks(width), blocks(height)],
            rate,
            held: u64::from(kept(between)),
            bits,
            buffer,
        };
        let (level, speed, least) = level(&needs).ok_or(Error::Unsupported {
            at: 0,
            what: "H.264 pictures larger, faster or of more bits than any level takes",
        })?;
        // The first picture is held to its samples, and each later one to those a decoder goes
        // through in its time, in both cases over MinCR.
        let [across, down] = needs.size;
        let [num, den] = rate.map(u64::from);
        let samples = 384 * 8 * (across * down).min(speed * den / num);
        Ok(Self {
            width: width as usize,
            height: height as usize,
            rate,
            between,
            level,
            most: samples / least,
            aspect: None,
            signal: Signal::default(),
        })
    }

    /// Macroblocks across.
    pub(crate) fn columns(&self) -> usize {
        self.width.div_ceil(16)
    }

    /// Macroblocks down.
    pub(crate) fn rows(&self) -> usize {
        self.height.div_ceil(16)
    }

    /// The sequence and picture parameter sets, as NAL units after start codes.
    pub(crate) fn parameter_sets(&self) -> Vec<u8> {
        let mut out = Vec::new();
        nal(&mut out, 0x67, &self.sequence());
        nal(&mut out, 0x68, &picture());
        out
    }

    /// `seq_parameter_set_rbsp()` (7.3.2.1.1): High profile, 8 bits 4:2:0, frames only.
    fn sequence(&self) -> Vec<u8> {
        let mut w = BitWriter::default();
        w.u(8, 100);
        w.u(8, 0);
        w.u(8, u32::from(self.level));
        w.ue(0); // seq_parameter_set_id
        w.ue(1); // chroma_format_idc
        w.ue(0); // bit_depth_luma_minus8
        w.ue(0); // bit_depth_chroma_minus8
        w.flag(false); // qpprime_y_zero_transform_bypass_flag
        w.flag(false); // seq_scaling_matrix_present_flag
        w.ue(COUNT_BITS - 4); // log2_max_frame_num_minus4
        w.ue(0); // pic_order_cnt_type
        w.ue(COUNT_BITS - 4); // log2_max_pic_order_cnt_lsb_minus4
        w.ue(kept(self.between)); // max_num_ref_frames
        w.flag(false); // gaps_in_frame_num_value_allowed_flag
        w.ue(self.columns() as u32 - 1);
        w.ue(self.rows() as u32 - 1);
        w.flag(true); // frame_mbs_only_flag
        w.flag(true); // direct_8x8_inference_flag
        let past = [
            16 * self.columns() - self.width,
            16 * self.rows() - self.height,
        ];
        w.flag(past != [0, 0]); // frame_cropping_flag
        if past != [0, 0] {
            // Left, right, top and bottom, each in two samples.
            let [right, bottom] = past.map(|p| p as u32 / 2);
            for offset in [0, right, 0, bottom] {
                w.ue(offset);
            }
        }
        w.flag(true); // vui_parameters_present_flag
        self.usability(&mut w);
        w.trailing()
    }

    /// `vui_parameters()` (E.1.1): the pixels' shape and colours, the frame rate, and how many
    /// pictures a decoder has to hold before it can show one.
    fn usability(&self, w: &mut BitWriter) {
        w.flag(self.aspect.is_some()); // aspect_ratio_info_present_flag
        if let Some([width, height]) = self.aspect {
            w.u(8, 255); // aspect_ratio_idc: Extended_SAR (table E-1)
            w.u(16, u32::from(width)); // sar_width
            w.u(16, u32::from(height)); // sar_height
        }
        w.flag(false); // overscan_info_present_flag
        self.signal.write(w);
        let [num, den] = self.rate;
        // A tick is a field's time, so a frame takes two (E.2.1).
        let ticks = num.checked_mul(2);
        w.flag(ticks.is_some()); // timing_info_present_flag
        if let Some(ticks) = ticks {
            w.u(32, den);
            w.u(32, ticks);
            w.flag(true); // fixed_frame_rate_flag
        }
        w.flag(false); // nal_hrd_parameters_present_flag
        w.flag(false); // vcl_hrd_parameters_present_flag
        w.flag(false); // pic_struct_present_flag
        w.flag(true); // bitstream_restriction_flag
        w.flag(true); // motion_vectors_over_pic_boundaries_flag
        w.ue(0); // max_bytes_per_pic_denom
        w.ue(0); // max_bits_per_mb_denom
        w.ue(13); // log2_max_mv_length_horizontal
        w.ue(9); // log2_max_mv_length_vertical
        // A picture shown after B pictures is coded before them, and so is the B picture others
        // are predicted from.
        let before = usize::from(self.between > 0) + usize::from(self.between >= PYRAMID);
        w.ue(before as u32); // max_num_reorder_frames
        w.ue(kept(self.between)); // max_dec_frame_buffering
    }
}

/// How many B pictures in a row make the middle one a reference for the others.
pub(crate) const PYRAMID: usize = 3;

/// The reference pictures kept with up to `between` B pictures in a row.
fn kept(between: usize) -> u32 {
    match between {
        0 => 1,
        1 | 2 => 2,
        _ => PYRAMID_KEPT,
    }
}

/// `pic_parameter_set_rbsp()` (7.3.2.2): CABAC, one reference to a list, 8x8 transforms allowed.
fn picture() -> Vec<u8> {
    let mut w = BitWriter::default();
    w.ue(0); // pic_parameter_set_id
    w.ue(0); // seq_parameter_set_id
    w.flag(true); // entropy_coding_mode_flag
    w.flag(false); // bottom_field_pic_order_in_frame_present_flag
    w.ue(0); // num_slice_groups_minus1
    w.ue(0); // num_ref_idx_l0_default_active_minus1
    w.ue(0); // num_ref_idx_l1_default_active_minus1
    w.flag(false); // weighted_pred_flag
    w.u(2, 0); // weighted_bipred_idc
    w.se(0); // pic_init_qp_minus26
    w.se(0); // pic_init_qs_minus26
    w.se(0); // chroma_qp_index_offset
    w.flag(false); // deblocking_filter_control_present_flag
    w.flag(false); // constrained_intra_pred_flag
    w.flag(false); // redundant_pic_cnt_present_flag
    w.flag(true); // transform_8x8_mode_flag
    w.flag(false); // pic_scaling_matrix_present_flag
    w.se(0); // second_chroma_qp_index_offset
    w.trailing()
}

pub(crate) use pieria_videnc::rate::Role;

/// A picture as its slice header tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    pub(crate) role: Role,
    /// Reference pictures coded since the last key picture, that one among them.
    pub(crate) references: u64,
    /// Pictures shown since the last key picture.
    pub(crate) since_key: u64,
    /// Key pictures up to this one.
    pub(crate) keys: u64,
    /// Reference pictures coded since the one a P picture is predicted from.
    pub(crate) between: u32,
    /// The slice's QP.
    pub(crate) qp: u8,
}

impl Header {
    /// Whether other pictures may be predicted from it.
    pub(crate) fn reference(&self) -> bool {
        self.role != Role::B { reference: false }
    }

    /// The header byte of the NAL unit holding the picture's slice (7.3.1): the more pictures
    /// need it, the higher its `nal_ref_idc`.
    pub(crate) fn nal_byte(&self) -> u8 {
        match self.role {
            Role::Key => 0x65,
            Role::P => 0x41,
            Role::B { reference: true } => 0x21,
            Role::B { reference: false } => 0x01,
        }
    }

    /// `slice_header()` of the picture's one slice (7.3.3), with the ones that align the
    /// slice's data.
    pub(crate) fn slice(&self) -> Vec<u8> {
        let count = |n: u64| (n % (1 << COUNT_BITS)) as u32;
        let mut w = BitWriter::default();
        w.ue(0); // first_mb_in_slice
        // slice_type: all of the picture's.
        w.ue(match self.role {
            Role::Key => 7,
            Role::P => 5,
            Role::B { .. } => 6,
        });
        w.ue(0); // pic_parameter_set_id
        w.u(COUNT_BITS, count(self.references)); // frame_num
        if self.role == Role::Key {
            w.ue((self.keys % 65_536) as u32); // idr_pic_id
        }
        w.u(COUNT_BITS, count(2 * self.since_key)); // pic_order_cnt_lsb
        match self.role {
            Role::Key => {
                w.flag(false); // no_output_of_prior_pics_flag
                w.flag(false); // long_term_reference_flag
            }
            Role::P => {
                w.flag(false); // num_ref_idx_active_override_flag
                // The list starts with the last reference picture coded (8.2.4.2.1), unless
                // told how much older the one wanted is.
                w.flag(self.between > 0); // ref_pic_list_modification_flag_l0
                if self.between > 0 {
                    w.ue(0); // modification_of_pic_nums_idc: subtract
                    w.ue(self.between); // abs_diff_pic_num_minus1
                    w.ue(3); // modification_of_pic_nums_idc: no more
                }
                w.flag(false); // adaptive_ref_pic_marking_mode_flag
                w.ue(0); // cabac_init_idc
            }
            Role::B { reference } => {
                w.flag(true); // direct_spatial_mv_pred_flag
                w.flag(false); // num_ref_idx_active_override_flag
                // The lists start with the nearest pictures before and after (8.2.4.2.3).
                w.flag(false); // ref_pic_list_modification_flag_l0
                w.flag(false); // ref_pic_list_modification_flag_l1
                if reference {
                    w.flag(false); // adaptive_ref_pic_marking_mode_flag
                }
                w.ue(0); // cabac_init_idc
            }
        }
        w.se(i32::from(self.qp) - INIT_QP); // slice_qp_delta
        w.align_ones()
    }
}

#[cfg(test)]
mod tests {
    use pieria_core::Limits;
    use pieria_headers::h264::{parse_picture, parse_sequence};
    use pieria_headers::nal::annex_b;

    use super::*;

    #[test]
    fn levels_hold_the_usual_sizes() {
        let of = |w, h, fps| Shape::new([w, h], [fps, 1], 3, [0; 2]).map(|s| s.level);
        assert_eq!(of(1920, 1080, 30), Ok(40));
        assert_eq!(of(1920, 1080, 60), Ok(42));
        assert_eq!(of(1280, 720, 30), Ok(31));
        assert_eq!(of(3840, 2160, 30), Ok(51));
        assert_eq!(of(16, 16, 30), Ok(10));
        // Pictures a second have a limit of their own, 172 below level 6 and 300 from it.
        assert_eq!(of(16, 16, 172), Ok(10));
        assert_eq!(of(16, 16, 173), Ok(60));
        assert_eq!(of(16, 16, 300), Ok(60));
        assert_eq!(of(352, 288, 172), Ok(31));
        assert_eq!(of(352, 288, 272), Ok(60));
        assert!(matches!(of(16, 16, 301), Err(Error::Unsupported { .. })));
        // Level 1.1 has room for 900 macroblocks of pictures held, short of four of 396.
        assert_eq!(of(352, 288, 7), Ok(12));
        let bits = |bits| Shape::new([1920, 1080], [30, 1], 3, bits).map(|s| s.level);
        assert_eq!(bits([10_000_000, 20_000_000]), Ok(40));
        assert_eq!(bits([25_000_001, 25_000_001]), Ok(41));
        assert_eq!(bits([25_000_000, 31_250_001]), Ok(41));
        assert!(matches!(
            bits([1_000_000_001; 2]),
            Err(Error::Unsupported { .. })
        ));
        assert!(matches!(of(16_896, 16, 30), Err(Error::Unsupported { .. })));
        assert!(matches!(
            of(1920, 1080, 2100),
            Err(Error::Unsupported { .. })
        ));
        assert!(matches!(of(63, 64, 30), Err(Error::Unsupported { .. })));
        assert!(matches!(of(0, 64, 30), Err(Error::Invalid { .. })));
    }

    #[test]
    fn parameter_sets_read_back() {
        for (w, h) in [(1920, 1080), (176, 144), (2, 2), (854, 480)] {
            let shape = Shape::new([w, h], [30_000, 1_001], 3, [0; 2]).unwrap();
            let sets = shape.parameter_sets();
            let units = annex_b(&sets);
            let [sequence, picture] = units[..] else {
                panic!("{} units", units.len());
            };
            let sps = parse_sequence(sequence, &Limits::default()).unwrap();
            assert_eq!(
                (
                    sps.pic_width_in_mbs_minus1,
                    sps.pic_height_in_map_units_minus1
                ),
                (w.div_ceil(16) - 1, h.div_ceil(16) - 1)
            );
            assert_eq!(sps.profile_idc, 100);
            assert_eq!(sps.max_num_ref_frames, 4);
            let pps = parse_picture(picture, &sps, &Limits::default()).unwrap();
            assert!(pps.entropy_coding_mode && pps.transform_8x8_mode);
        }
    }

    #[test]
    fn a_sequence_says_the_colours_it_was_given() {
        let said = |signal| {
            let mut shape = Shape::new([176, 144], [25, 1], 3, [0; 2]).unwrap();
            shape.signal = signal;
            let sets = shape.parameter_sets();
            let vui = parse_sequence(annex_b(&sets)[0], &Limits::default()).unwrap();
            let vui = vui.vui.unwrap();
            let colour = vui.colour.map(|c| {
                let codes = [c.primaries, c.transfer, c.matrix];
                (codes, c.full_range)
            });
            // What comes after them is still in its place.
            assert_eq!(vui.restriction.unwrap().max_num_reorder_frames, 2);
            (colour, vui.chroma_sample_loc)
        };
        let signal = |colour, full_range, siting| Signal {
            colour,
            full_range,
            siting,
        };
        assert_eq!(said(Signal::default()), (None, None));
        let bt709 = Some([1, 1, 1]);
        assert_eq!(said(signal(bt709, false, None)).0, Some(([1, 1, 1], false)));
        assert_eq!(said(signal(None, true, None)).0, Some(([2, 2, 2], true)));
        let hlg = said(signal(Some([9, 18, 9]), true, Some(2)));
        assert_eq!(hlg, (Some(([9, 18, 9], true)), Some((2, 2))));
    }
}
