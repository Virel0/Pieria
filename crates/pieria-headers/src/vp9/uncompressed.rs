//! The uncompressed header (VP9 specification 6.2 and 7.2), read against what earlier frames
//! left: the reference slots, the colour configuration, the loop filter deltas and the
//! segmentation features.

use pieria_bits::BitReader;
use pieria_core::Error;

use super::stream::RefFrame;
use super::{
    CS_RGB, ColorConfig, FrameHeader, LoopFilter, MAX_SEGMENTS, NUM_REF_FRAMES, Quantization,
    REFS_PER_FRAME, SEG_LVL_MAX, SWITCHABLE, Segmentation,
};
use crate::invalid;

/// What earlier frames left that a header is read against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Carried {
    pub(super) refs: [Option<RefFrame>; NUM_REF_FRAMES],
    /// The colour configuration of the last key frame or intra-only frame.
    pub(super) color: Option<ColorConfig>,
    pub(super) ref_deltas: [i8; 4],
    pub(super) mode_deltas: [i8; 2],
    /// The segmentation features and `segmentation_abs_or_delta_update`.
    pub(super) segmentation: Segmentation,
}

impl Default for Carried {
    fn default() -> Self {
        Self {
            refs: [None; NUM_REF_FRAMES],
            color: None,
            ref_deltas: PAST_REF_DELTAS,
            mode_deltas: [0; 2],
            segmentation: Segmentation::default(),
        }
    }
}

/// Why a frame naming a reference slot that holds nothing is refused.
pub(super) const EMPTY_SLOT: &str = "a VP9 frame naming an empty reference slot";

/// `loop_filter_ref_deltas` as `setup_past_independence` sets them.
const PAST_REF_DELTAS: [i8; 4] = [1, 0, -1, -1];

/// An uncompressed header read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Parsed {
    /// `show_existing_frame`: the reference slot to show.
    Existing(u8),
    /// A frame to decode.
    Coded(Box<FrameHeader>),
}

/// `f(n)` for `n` up to 16.
fn f(r: &mut BitReader<'_>, n: u32) -> Result<u16, Error> {
    Ok(u16::try_from(r.read_bits(n.min(16))?).unwrap_or(u16::MAX))
}

/// `f(n)` as a byte, for `n` up to 8.
fn f8(r: &mut BitReader<'_>, n: u32) -> Result<u8, Error> {
    Ok(u8::try_from(f(r, n.min(8))?).unwrap_or(u8::MAX))
}

/// `s(n)` (4.9.2): `n` bits of magnitude, then a sign.
fn s(r: &mut BitReader<'_>, n: u32) -> Result<i8, Error> {
    let value = i8::try_from(f(r, n.min(6))?).unwrap_or(i8::MAX);
    Ok(if r.read_bit()? { -value } else { value })
}

/// Reads the uncompressed header at the start of `data` against `c`.
pub(super) fn parse(data: &[u8], c: &Carried) -> Result<Parsed, Error> {
    let r = &mut BitReader::new(data);
    if f(r, 2)? != 2 {
        return Err(invalid("a VP9 frame_marker other than 2"));
    }
    let low = u8::from(r.read_bit()?);
    let profile = (u8::from(r.read_bit()?) << 1) | low;
    if profile == 3 && r.read_bit()? {
        return Err(invalid("a VP9 reserved_zero bit set"));
    }
    if r.read_bit()? {
        return Ok(Parsed::Existing(f8(r, 3)?));
    }
    let key_frame = !r.read_bit()?;
    let show_frame = r.read_bit()?;
    let error_resilient_mode = r.read_bit()?;
    let mut h = FrameHeader {
        profile,
        key_frame,
        show_frame,
        error_resilient_mode,
        intra_only: false,
        reset_frame_context: 0,
        color: c.color.unwrap_or(ColorConfig {
            bit_depth: 8,
            color_space: 0,
            color_range: false,
            subsampling: [true, true],
        }),
        refresh_frame_flags: 0xFF,
        ref_frame_idx: [0; REFS_PER_FRAME],
        ref_frame_sign_bias: [false; 4],
        size: [0, 0],
        render_size: [0, 0],
        allow_high_precision_mv: false,
        interpolation_filter: 0,
        refresh_frame_context: false,
        frame_parallel_decoding_mode: true,
        frame_context_idx: 0,
        coded_frame_context_idx: 0,
        loop_filter: LoopFilter {
            level: 0,
            sharpness: 0,
            delta_enabled: false,
            delta_update: false,
            ref_deltas: c.ref_deltas,
            mode_deltas: c.mode_deltas,
        },
        quantization: Quantization::default(),
        segmentation: c.segmentation,
        tile_cols_log2: 0,
        tile_rows_log2: 0,
        uncompressed_size: 0,
        compressed_size: 0,
        tx_mode: 0,
        reference_mode: 0,
    };
    if key_frame {
        sync_code(r)?;
        h.color = color_config(r, profile)?;
        h.size = frame_size(r)?;
        h.render_size = render_size(r, h.size)?;
    } else {
        not_key(r, &mut h, c)?;
    }
    frame_end(r, &mut h)?;
    Ok(Parsed::Coded(Box::new(h)))
}

/// The header of a frame other than a key frame, to `read_interpolation_filter`.
fn not_key(r: &mut BitReader<'_>, h: &mut FrameHeader, c: &Carried) -> Result<(), Error> {
    h.intra_only = !h.show_frame && r.read_bit()?;
    if !h.error_resilient_mode {
        h.reset_frame_context = f8(r, 2)?;
    }
    if h.intra_only {
        sync_code(r)?;
        h.color = if h.profile > 0 {
            color_config(r, h.profile)?
        } else {
            // color_range isn't set here (6.2): it stays as the last colour configuration left
            // it.
            ColorConfig {
                bit_depth: 8,
                color_space: 1,
                color_range: c.color.is_some_and(|c| c.color_range),
                subsampling: [true, true],
            }
        };
        h.refresh_frame_flags = f8(r, 8)?;
        h.size = frame_size(r)?;
        h.render_size = render_size(r, h.size)?;
        return Ok(());
    }
    if c.color.is_none() {
        return Err(invalid("a VP9 inter frame before any intra frame"));
    }
    h.refresh_frame_flags = f8(r, 8)?;
    let mut refs = [RefFrame::default(); REFS_PER_FRAME];
    for i in 0..REFS_PER_FRAME {
        let idx = f8(r, 3)?;
        let stored = c
            .refs
            .get(usize::from(idx))
            .copied()
            .flatten()
            .ok_or(invalid(EMPTY_SLOT))?;
        // 7.2: references match the frame in bit depth, profile, subsampling and colour space.
        let same = stored.bit_depth == h.color.bit_depth
            && stored.subsampling == h.color.subsampling
            && stored.profile == h.profile
            && stored.color_space == h.color.color_space;
        if !same {
            return Err(invalid(
                "a VP9 reference of another profile, bit depth, subsampling or colour space",
            ));
        }
        if let (Some(slot), Some(bias)) = (
            h.ref_frame_idx.get_mut(i),
            h.ref_frame_sign_bias.get_mut(i + 1),
        ) {
            *slot = idx;
            *bias = r.read_bit()?;
        }
        if let Some(entry) = refs.get_mut(i) {
            *entry = stored;
        }
    }
    h.size = frame_size_with_refs(r, &refs)?;
    h.render_size = render_size(r, h.size)?;
    let scalable = refs.iter().any(|f| {
        let [w, hh] = f.size.map(u64::from);
        let [fw, fh] = h.size.map(u64::from);
        2 * fw >= w && 2 * fh >= hh && fw <= 16 * w && fh <= 16 * hh
    });
    if !scalable {
        return Err(invalid("a VP9 frame no reference may be scaled to"));
    }
    h.allow_high_precision_mv = r.read_bit()?;
    h.interpolation_filter = if r.read_bit()? {
        SWITCHABLE
    } else {
        // literal_to_type: EIGHTTAP_SMOOTH, EIGHTTAP, EIGHTTAP_SHARP, BILINEAR.
        [1, 0, 2, 3]
            .get(usize::from(f8(r, 2)?))
            .copied()
            .unwrap_or(0)
    };
    Ok(())
}

/// The header from `refresh_frame_context` on.
fn frame_end(r: &mut BitReader<'_>, h: &mut FrameHeader) -> Result<(), Error> {
    if !h.error_resilient_mode {
        h.refresh_frame_context = r.read_bit()?;
        h.frame_parallel_decoding_mode = r.read_bit()?;
    }
    h.coded_frame_context_idx = f8(r, 2)?;
    h.frame_context_idx = h.coded_frame_context_idx;
    if h.intra() || h.error_resilient_mode {
        // setup_past_independence (7.2).
        h.segmentation = Segmentation::default();
        h.loop_filter.ref_deltas = PAST_REF_DELTAS;
        h.loop_filter.mode_deltas = [0; 2];
        h.ref_frame_sign_bias = [false; 4];
        h.frame_context_idx = 0;
    }
    loop_filter_params(r, &mut h.loop_filter)?;
    h.quantization = Quantization {
        base_q_idx: f8(r, 8)?,
        delta_q_y_dc: delta_q(r)?,
        delta_q_uv_dc: delta_q(r)?,
        delta_q_uv_ac: delta_q(r)?,
    };
    segmentation_params(r, &mut h.segmentation)?;
    tile_info(r, h)?;
    h.compressed_size = f(r, 16)?;
    if h.compressed_size == 0 {
        return Err(invalid("a VP9 frame with an empty compressed header"));
    }
    while !r.is_byte_aligned() {
        if r.read_bit()? {
            return Err(invalid("a VP9 trailing bit set"));
        }
    }
    h.uncompressed_size =
        u32::try_from(r.position() / 8).map_err(|_| invalid("a VP9 header too long"))?;
    Ok(())
}

/// `frame_sync_code` (6.2.1).
fn sync_code(r: &mut BitReader<'_>) -> Result<(), Error> {
    if r.read_bits(24)? != 0x49_83_42 {
        return Err(invalid("a VP9 frame sync code other than 49 83 42"));
    }
    Ok(())
}

/// `color_config` (6.2.2).
fn color_config(r: &mut BitReader<'_>, profile: u8) -> Result<ColorConfig, Error> {
    let bit_depth = if profile >= 2 {
        if r.read_bit()? { 12 } else { 10 }
    } else {
        8
    };
    let color_space = f8(r, 3)?;
    let odd = profile == 1 || profile == 3;
    let (color_range, subsampling) = if color_space == CS_RGB {
        if !odd {
            return Err(invalid("VP9 sRGB in profile 0 or 2"));
        }
        if r.read_bit()? {
            return Err(invalid("a VP9 reserved_zero bit set"));
        }
        (true, [false, false])
    } else {
        let range = r.read_bit()?;
        if odd {
            let sub = [r.read_bit()?, r.read_bit()?];
            if r.read_bit()? {
                return Err(invalid("a VP9 reserved_zero bit set"));
            }
            if sub == [true, true] {
                return Err(invalid("VP9 4:2:0 in profile 1 or 3"));
            }
            (range, sub)
        } else {
            (range, [true, true])
        }
    };
    Ok(ColorConfig {
        bit_depth,
        color_space,
        color_range,
        subsampling,
    })
}

/// `frame_size` (6.2.3).
fn frame_size(r: &mut BitReader<'_>) -> Result<[u32; 2], Error> {
    Ok([u32::from(f(r, 16)?) + 1, u32::from(f(r, 16)?) + 1])
}

/// `render_size` (6.2.4).
fn render_size(r: &mut BitReader<'_>, size: [u32; 2]) -> Result<[u32; 2], Error> {
    if r.read_bit()? {
        frame_size(r)
    } else {
        Ok(size)
    }
}

/// `frame_size_with_refs` (6.2.5), less its `render_size`.
fn frame_size_with_refs(
    r: &mut BitReader<'_>,
    refs: &[RefFrame; REFS_PER_FRAME],
) -> Result<[u32; 2], Error> {
    for stored in refs {
        if r.read_bit()? {
            return Ok(stored.size);
        }
    }
    frame_size(r)
}

/// `loop_filter_params` (6.2.8), into `lf`, which holds the deltas carried over.
fn loop_filter_params(r: &mut BitReader<'_>, lf: &mut LoopFilter) -> Result<(), Error> {
    lf.level = f8(r, 6)?;
    lf.sharpness = f8(r, 3)?;
    lf.delta_enabled = r.read_bit()?;
    lf.delta_update = lf.delta_enabled && r.read_bit()?;
    if lf.delta_update {
        for delta in &mut lf.ref_deltas {
            if r.read_bit()? {
                *delta = s(r, 6)?;
            }
        }
        for delta in &mut lf.mode_deltas {
            if r.read_bit()? {
                *delta = s(r, 6)?;
            }
        }
    }
    Ok(())
}

/// `read_delta_q` (6.2.10).
fn delta_q(r: &mut BitReader<'_>) -> Result<i8, Error> {
    if r.read_bit()? { s(r, 4) } else { Ok(0) }
}

/// `read_prob` (6.2.12).
fn prob(r: &mut BitReader<'_>) -> Result<u8, Error> {
    if r.read_bit()? { f8(r, 8) } else { Ok(255) }
}

/// `segmentation_params` (6.2.11), into `seg`, which holds the features carried over.
fn segmentation_params(r: &mut BitReader<'_>, seg: &mut Segmentation) -> Result<(), Error> {
    const BITS: [u32; SEG_LVL_MAX] = [8, 6, 2, 0];
    const SIGNED: [bool; SEG_LVL_MAX] = [true, true, false, false];
    seg.enabled = r.read_bit()?;
    seg.update_map = false;
    seg.temporal_update = false;
    seg.update_data = false;
    seg.tree_probs = [255; 7];
    seg.pred_probs = [255; 3];
    if !seg.enabled {
        return Ok(());
    }
    seg.update_map = r.read_bit()?;
    if seg.update_map {
        for p in &mut seg.tree_probs {
            *p = prob(r)?;
        }
        seg.temporal_update = r.read_bit()?;
        if seg.temporal_update {
            for p in &mut seg.pred_probs {
                *p = prob(r)?;
            }
        }
    }
    seg.update_data = r.read_bit()?;
    if !seg.update_data {
        return Ok(());
    }
    seg.abs_or_delta_update = r.read_bit()?;
    for i in 0..MAX_SEGMENTS {
        for j in 0..SEG_LVL_MAX {
            let enabled = r.read_bit()?;
            let mut value = 0i16;
            if enabled {
                let bits = BITS.get(j).copied().unwrap_or(0);
                value = i16::try_from(r.read_bits(bits)?).unwrap_or(0);
                if SIGNED.get(j) == Some(&true) && r.read_bit()? {
                    value = -value;
                }
            }
            if let Some(row) = seg.feature_enabled.get_mut(i)
                && let Some(e) = row.get_mut(j)
            {
                *e = enabled;
            }
            if let Some(row) = seg.feature_data.get_mut(i)
                && let Some(d) = row.get_mut(j)
            {
                *d = value;
            }
        }
    }
    Ok(())
}

/// `tile_info` (6.2.13 and 6.2.14).
fn tile_info(r: &mut BitReader<'_>, h: &mut FrameHeader) -> Result<(), Error> {
    const MIN_TILE_WIDTH_B64: u32 = 4;
    const MAX_TILE_WIDTH_B64: u32 = 64;
    let sb64_cols = h.mi_size()[0].div_ceil(8);
    let mut min_log2 = 0u32;
    while (MAX_TILE_WIDTH_B64 << min_log2) < sb64_cols {
        min_log2 += 1;
    }
    let mut max_log2 = 1u32;
    while (sb64_cols >> max_log2) >= MIN_TILE_WIDTH_B64 {
        max_log2 += 1;
    }
    let max_log2 = max_log2 - 1;
    let mut cols = min_log2;
    while cols < max_log2 {
        if r.read_bit()? {
            cols += 1;
        } else {
            break;
        }
    }
    if cols > 6 {
        return Err(invalid("a VP9 tile_cols_log2 above 6"));
    }
    h.tile_cols_log2 = u8::try_from(cols).unwrap_or(6);
    h.tile_rows_log2 = u8::from(r.read_bit()?);
    if h.tile_rows_log2 == 1 {
        h.tile_rows_log2 += u8::from(r.read_bit()?);
    }
    Ok(())
}
