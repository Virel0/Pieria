//! What each frame of a crafted stream is: its type, its reference frames and every setting
//! of its header, chosen at random within what the stream's settings and the frames before it
//! allow.

use super::plan_filters::{About, filters};
use super::{Config, Features, FrameSpec, InterSpec, Rng};

/// What the decoder holds when a frame comes: `RefOrderHint`, and the frame's own order
/// hint, and where the frames with film grain are.
#[derive(Debug, Clone)]
pub(crate) struct State {
    pub(crate) hints: [u8; 8],
    pub(crate) order_hint: u32,
    /// Which reference slots hold a frame with film grain.
    pub(crate) grain_slots: [bool; 8],
    /// The frame's ID and each reference slot's, in a stream with frame IDs.
    pub(crate) frame_id: u32,
    pub(crate) slot_ids: [u32; 8],
    /// Whether the frame is of the upper temporal layer.
    pub(crate) upper_layer: bool,
}

/// The segments of a frame: a quantizer change for some, and now and then a reference
/// frame, a skip or the global vector.
fn segments(rng: &mut Rng, inter: bool) -> [Features; 8] {
    [(); 8].map(|()| {
        let mut features: Features = [None; 8];
        if rng.one_in(2) {
            features[0] = Some(rng.below(121) as i16 - 60);
        }
        // A change of each loop filter level.
        for feature in features.iter_mut().take(5).skip(1) {
            if rng.one_in(6) {
                *feature = Some(rng.below(127) as i16 - 63);
            }
        }
        // A reference frame feature names an intra block in an intra frame.
        for (j, max) in [(5usize, if inter { 8u64 } else { 1 }), (6, 1), (7, 1)] {
            if rng.one_in(8) {
                features[j] = Some(rng.below(max) as i16);
            }
        }
        features
    })
}

/// A frame's size, if not the sequence's: any size in a stream of intra frames, and at least
/// half the sequence's in one with inter frames, so that no reference frame is more than
/// twice a frame's size (7.11.3.3).
fn size(config: &Config, rng: &mut Rng) -> Option<[usize; 2]> {
    if !config.sizes || config.seq.reduced_still_picture || rng.one_in(2) {
        return None;
    }
    Some(config.seq.size.map(|most| {
        let least = if config.inter { most.div_ceil(2) } else { 1 };
        least + rng.below((most + 1 - least) as u64) as usize
    }))
}

/// An inter frame's own settings.
fn inter_spec(config: &Config, rng: &mut Rng) -> InterSpec {
    let seq = &config.seq;
    let small = |rng: &mut Rng| {
        // subexp_more_bits set up to four times, then the bits.
        let more = rng.below(5) as u32;
        (more, rng.next() as u32)
    };
    InterSpec {
        primary_ref_frame: if rng.one_in(3) { 7 } else { rng.below(7) as u8 },
        ref_frame_idx: [(); 7].map(|()| rng.below(8) as u8),
        force_integer_mv: rng.one_in(4),
        allow_high_precision_mv: rng.one_in(2),
        interpolation_filter: (!rng.one_in(2)).then(|| rng.below(4) as u8),
        is_motion_mode_switchable: !rng.one_in(3),
        use_ref_frame_mvs: seq.ref_frame_mvs && !rng.one_in(3),
        reference_select: !rng.one_in(3),
        skip_mode_present: rng.one_in(2),
        allow_warped_motion: !rng.one_in(3),
        segmentation_update: [!rng.one_in(3), rng.one_in(2), true],
        global_motion: [(); 7].map(|()| {
            let kind = if rng.one_in(3) {
                1 + rng.below(3) as u8
            } else {
                0
            };
            (kind, [(); 6].map(|()| small(rng)))
        }),
    }
}

/// The settings of the stream's next frame to decode: a key frame for the first, and for
/// `hidden` one not shown.
pub(crate) fn frame_spec(
    config: &Config,
    rng: &mut Rng,
    first: bool,
    hidden: bool,
    state: &State,
) -> FrameSpec {
    let upper = state.upper_layer;
    let seq = &config.seq;
    // A key frame, an inter frame, an intra-only frame or a switch frame.
    let frame_type = if first {
        0
    } else if upper {
        // Nothing may predict from a frame of the upper layer: an inter frame kept nowhere.
        1
    } else if config.inter && !rng.one_in(4) {
        if !hidden && rng.one_in(8) { 3 } else { 1 }
    } else if rng.one_in(2) {
        0
    } else {
        2
    };
    let inter = frame_type == 1 || frame_type == 3;
    let lossless = config.lossless && rng.one_in(2);
    let base_q_idx = if lossless {
        0
    } else {
        1 + rng.below(u64::from(config.max_q)) as u8
    };
    let small = |rng: &mut Rng, n: u64| rng.below(2 * n + 1) as i8 - n as i8;
    let mut delta_q = [0i8; 5];
    if !lossless && rng.one_in(2) {
        delta_q = [0; 5].map(|_| small(rng, 20));
        if seq.mono {
            delta_q[1..].fill(0);
        } else if !seq.separate_uv_delta_q {
            delta_q.copy_within(1..3, 3);
        }
    }
    let deltas = config.deltas && rng.one_in(2);
    let allow_screen_content_tools = rng.one_in(2);
    // A reduced still picture header leaves the choice to the frame, whatever the sequence
    // would say.
    let screen_content = if seq.frames_choose_screen_content() {
        allow_screen_content_tools
    } else {
        seq.screen_content == 1
    };
    let refresh_frame_flags = match frame_type {
        _ if upper => 0,
        0 if rng.one_in(2) => 0xFF,
        2 => 1 + rng.below(254) as u8,
        _ if hidden => 1 + rng.below(255) as u8,
        _ => rng.below(256) as u8,
    };
    let size = size(config, rng);
    let inter_spec = if inter {
        inter_spec(config, rng)
    } else {
        InterSpec::default()
    };
    let about = About {
        frame_type,
        inter,
        width: size.unwrap_or(seq.size)[0],
        seen: true,
        ref_frame_idx: &inter_spec.ref_frame_idx,
        grain_slots: &state.grain_slots,
    };
    let filters = filters(config, rng, &about);
    FrameSpec {
        show_existing: None,
        frame_type,
        show_frame: !hidden,
        showable_frame: hidden,
        error_resilient_mode: rng.one_in(3),
        disable_cdf_update: rng.one_in(4),
        allow_screen_content_tools,
        order_hint: state.order_hint,
        refresh_frame_flags,
        ref_order_hints: state.hints,
        size,
        render_size: rng
            .one_in(4)
            .then(|| [1 + rng.below(300) as usize, 1 + rng.below(300) as usize]),
        disable_frame_end_update_cdf: rng.one_in(3),
        tiles_log2: [rng.below(u64::from(config.tiles_log2) + 1) as u32; 2],
        context_tile: rng.below(256) as u32,
        base_q_idx,
        delta_q,
        qmatrix: (config.qmatrix && rng.one_in(2)).then(|| [(); 3].map(|()| rng.below(16) as u8)),
        segments: (config.segments && rng.one_in(2)).then(|| segments(rng, inter)),
        delta_q_res: deltas.then(|| rng.below(4) as u8),
        delta_lf: (deltas && rng.one_in(2)).then(|| (rng.below(4) as u8, rng.one_in(2))),
        tx_mode_select: !rng.one_in(4),
        reduced_tx_set: rng.one_in(4),
        allow_intrabc: !inter && screen_content && config.intrabc && filters.superres.is_none(),
        filters,
        inter: inter_spec,
        frame_id: state.frame_id,
        slot_ids: state.slot_ids,
    }
}
