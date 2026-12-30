//! A frame's header (RFC 6386, 9.2 to 9.11 and 19.2), and what of it holds until a later frame
//! changes it.

use crate::boolean::Bits;
use crate::tables::{
    AC_STEPS, COEF_UPDATE_PROBS, DC_STEPS, DEFAULT_COEF_PROBS, DEFAULT_MV_PROBS, DEFAULT_UV_PROBS,
    DEFAULT_Y_PROBS, MV_UPDATE_PROBS, MvProbs,
};

/// The probabilities of the tokens of each kind of block, by band, context and place in the tree.
pub(crate) type CoefProbs = [[[[u8; 11]; 3]; 8]; 4];

/// The probabilities frames change, for themselves or for those after them too.
#[derive(Debug, Clone)]
pub(crate) struct Probs {
    pub(crate) coef: CoefProbs,
    pub(crate) mv: [MvProbs; 2],
    pub(crate) y: [u8; 4],
    pub(crate) uv: [u8; 3],
}

impl Default for Probs {
    /// What a key frame starts from.
    fn default() -> Self {
        Self {
            coef: DEFAULT_COEF_PROBS,
            mv: DEFAULT_MV_PROBS,
            y: DEFAULT_Y_PROBS,
            uv: DEFAULT_UV_PROBS,
        }
    }
}

/// What the segments of a frame change (9.3), and the loop filter's changes by reference frame and
/// mode (9.4).
#[derive(Debug, Clone, Default)]
pub(crate) struct Adjustments {
    /// Whether macroblocks are in segments.
    pub(crate) segmented: bool,
    /// Whether a segment's numbers stand for the frame's, rather than being added to them.
    absolute: bool,
    quantizer: [i32; 4],
    level: [i32; 4],
    /// Whether the level is changed by reference frame and mode, and by how much.
    by_mode: bool,
    references: [i32; 4],
    modes: [i32; 4],
}

/// What a frame's header leaves for those after it.
#[derive(Debug, Clone, Default)]
pub(crate) struct State {
    pub(crate) probs: Probs,
    pub(crate) adjust: Adjustments,
    /// Whether vectors into each reference frame count as pointing the other way: the last frame's
    /// (never), the golden frame's and the altref frame's, after one for none.
    pub(crate) sign_bias: [bool; 4],
}

/// The loop filter of a frame.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Filter {
    pub(crate) simple: bool,
    pub(crate) level: u8,
    pub(crate) sharpness: u8,
}

/// The quantizer steps of a segment: of the first coefficient of a block and of the others, for the
/// luma, the luma's second-order block and the chroma.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Steps {
    pub(crate) y: [i16; 2],
    pub(crate) y2: [i16; 2],
    pub(crate) uv: [i16; 2],
}

/// Which frame takes the golden or altref frame's place (9.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Update {
    /// None: it stays.
    #[default]
    Keep,
    /// This one.
    This,
    /// The last frame, as it was before this one.
    Last,
    /// The other of the two, as it was before this one.
    Other,
}

/// A frame's header, with all a macroblock is read by.
#[derive(Debug, Clone)]
pub(crate) struct Header {
    pub(crate) key: bool,
    pub(crate) version: u8,
    pub(crate) probs: Probs,
    pub(crate) adjust: Adjustments,
    pub(crate) sign_bias: [bool; 4],
    /// The probabilities of the segments' tree, where the frame says which segment each macroblock
    /// is in.
    pub(crate) segment_probs: Option<[u8; 3]>,
    pub(crate) filter: Filter,
    /// How many partitions hold the coefficients.
    pub(crate) partitions: usize,
    /// The quantizer steps, of each segment.
    pub(crate) steps: [Steps; 4],
    pub(crate) golden: Update,
    pub(crate) altref: Update,
    /// Whether it is the last frame to the next one.
    pub(crate) refresh_last: bool,
    /// How likely a macroblock has coefficients, where the frame says which have none.
    pub(crate) coded_prob: Option<u8>,
    /// How likely a macroblock is predicted from its own frame; from the last frame, if from
    /// another; and from the golden frame, if not from the last.
    pub(crate) intra_prob: u8,
    pub(crate) last_prob: u8,
    pub(crate) golden_prob: u8,
}

/// A number the frame gives only if a flag says so.
fn optional<B: Bits>(bits: &mut B, read: impl FnOnce(&mut B) -> i32) -> Option<i32> {
    bits.flag().then(|| read(bits))
}

impl Adjustments {
    /// Reads the segments' part of the header, giving their tree's probabilities.
    fn segments<B: Bits>(&mut self, bits: &mut B) -> Option<[u8; 3]> {
        self.segmented = bits.flag();
        if !self.segmented {
            return None;
        }
        let map = bits.flag();
        if bits.flag() {
            self.absolute = bits.flag();
            for value in &mut self.quantizer {
                *value = optional(bits, |b| b.signed(7)).unwrap_or(0);
            }
            for value in &mut self.level {
                *value = optional(bits, |b| b.signed(6)).unwrap_or(0);
            }
        }
        map.then(|| {
            std::array::from_fn(|_| optional(bits, |b| b.literal(8) as i32).unwrap_or(255) as u8)
        })
    }

    /// Reads the loop filter's changes by reference frame and mode.
    fn filter<B: Bits>(&mut self, bits: &mut B) {
        self.by_mode = bits.flag();
        if self.by_mode && bits.flag() {
            for value in self.references.iter_mut().chain(&mut self.modes) {
                if let Some(new) = optional(bits, |b| b.signed(6)) {
                    *value = new;
                }
            }
        }
    }

    /// The loop filter's level for macroblocks of `segment` predicted from `reference` (0 for their
    /// own frame), with `mode` the change by mode that applies, if any.
    pub(crate) fn level(&self, frame: u8, segment: u8, reference: u8, mode: Option<usize>) -> u8 {
        let mut level = i32::from(frame);
        if self.segmented {
            let own = self.level.get(usize::from(segment)).copied();
            let own = own.unwrap_or(0);
            level = if self.absolute { own } else { level + own };
            level = level.clamp(0, 63);
        }
        if self.by_mode {
            let by = |deltas: &[i32; 4], i: usize| deltas.get(i).copied().unwrap_or(0);
            level += by(&self.references, usize::from(reference));
            level += mode.map_or(0, |mode| by(&self.modes, mode));
        }
        level.clamp(0, 63) as u8
    }

    /// The quantizer index of `segment`, where the frame's is `frame`.
    fn quantizer(&self, frame: i32, segment: usize) -> i32 {
        let own = self.quantizer.get(segment).copied().unwrap_or(0);
        match (self.segmented, self.absolute) {
            (false, _) => frame,
            (true, true) => own,
            (true, false) => frame + own,
        }
        .clamp(0, 127)
    }
}

/// The steps of the quantizer index `index`, changed by `deltas` for the luma's first coefficients,
/// the second-order block's first and others, and the chroma's first and others. How the
/// second-order block's and the chroma's follow from the tables was measured
/// (`docs/observations/vp8.md`), as the specification's text leaves it out.
fn steps(index: i32, deltas: [i32; 5]) -> Steps {
    let at = |table: &[i16; 128], delta: i32| {
        let index = (index + delta).clamp(0, 127) as usize;
        table.get(index).copied().unwrap_or(0)
    };
    let [y_dc, y2_dc, y2_ac, uv_dc, uv_ac] = deltas;
    Steps {
        y: [at(&DC_STEPS, y_dc), at(&AC_STEPS, 0)],
        y2: [
            at(&DC_STEPS, y2_dc) * 2,
            (i32::from(at(&AC_STEPS, y2_ac)) * 31 / 20).max(8) as i16,
        ],
        uv: [at(&DC_STEPS, uv_dc).min(132), at(&AC_STEPS, uv_ac)],
    }
}

/// Which frame takes the place of the golden or altref frame, of one the frame itself doesn't: none for
/// the value the format gives no meaning.
fn copied<B: Bits>(bits: &mut B) -> Update {
    match bits.literal(2) {
        1 => Update::Last,
        2 => Update::Other,
        _ => Update::Keep,
    }
}

impl Probs {
    /// Reads the changes to the tokens' probabilities (13.4).
    fn update_coefs<B: Bits>(&mut self, bits: &mut B) {
        let all = self.coef.as_flattened_mut().as_flattened_mut();
        let update = COEF_UPDATE_PROBS.as_flattened().as_flattened();
        let pairs = all.as_flattened_mut().iter_mut().zip(update.as_flattened());
        for (prob, &kept) in pairs {
            if bits.read(kept) {
                *prob = bits.literal(8) as u8;
            }
        }
    }

    /// Reads the changes to the modes' probabilities (9.10) and the motion vectors' (17.2).
    fn update_modes<B: Bits>(&mut self, bits: &mut B) {
        if bits.flag() {
            self.y = std::array::from_fn(|_| bits.literal(8) as u8);
        }
        if bits.flag() {
            self.uv = std::array::from_fn(|_| bits.literal(8) as u8);
        }
        let update = MV_UPDATE_PROBS.as_flattened();
        for (prob, &kept) in self.mv.as_flattened_mut().iter_mut().zip(update) {
            if bits.read(kept) {
                *prob = (bits.literal(7) as u8 * 2).max(1);
            }
        }
    }
}

impl Header {
    /// Reads the header of a frame, a key frame or not, of `version`, leaving in `state` what holds
    /// for the frames after it.
    pub(crate) fn read<B: Bits>(bits: &mut B, key: bool, version: u8, state: &mut State) -> Self {
        if key {
            *state = State::default();
            // The colour space, and whether samples need holding to 0 to 255: they are held anyway,
            // which changes nothing where they don't.
            bits.literal(2);
        }
        let segment_probs = state.adjust.segments(bits);
        let filter = Filter {
            simple: bits.flag(),
            level: bits.literal(6) as u8,
            sharpness: bits.literal(3) as u8,
        };
        state.adjust.filter(bits);
        let partitions = 1 << bits.literal(2);
        let index = bits.literal(7) as i32;
        let deltas = std::array::from_fn(|_| optional(bits, |b| b.signed(4)).unwrap_or(0));
        let quantizers = [0, 1, 2, 3].map(|s| steps(state.adjust.quantizer(index, s), deltas));
        let (mut golden, mut altref) = (Update::This, Update::This);
        if !key {
            let [new_golden, new_altref] = [bits.flag(), bits.flag()];
            if !new_golden {
                golden = copied(bits);
            }
            if !new_altref {
                altref = copied(bits);
            }
            state.sign_bias = [false, false, bits.flag(), bits.flag()];
        }
        let keep = bits.flag();
        // Changes that are for this frame alone are made to a copy.
        let before = (!keep).then(|| state.probs.clone());
        let refresh_last = key || bits.flag();
        state.probs.update_coefs(bits);
        let coded_prob = bits.flag().then(|| bits.literal(8) as u8);
        let [mut intra_prob, mut last_prob, mut golden_prob] = [0; 3];
        if !key {
            intra_prob = bits.literal(8) as u8;
            last_prob = bits.literal(8) as u8;
            golden_prob = bits.literal(8) as u8;
            state.probs.update_modes(bits);
        }
        let probs = match before {
            Some(before) => std::mem::replace(&mut state.probs, before),
            None => state.probs.clone(),
        };
        Self {
            key,
            version,
            probs,
            adjust: state.adjust.clone(),
            sign_bias: state.sign_bias,
            segment_probs,
            filter,
            partitions,
            steps: quantizers,
            golden,
            altref,
            refresh_last,
            coded_prob,
            intra_prob,
            last_prob,
            golden_prob,
        }
    }
}

#[cfg(test)]
mod tests;
