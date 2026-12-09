//! Parametric stereo in the decoder: a mono core's SBR output made into two channels, frame by
//! frame, as `docs/observations/aac-ps-decode.md` measured ffmpeg doing it. Each frame's data is
//! read; a frame read mixes, one the reader refuses passes the mono signal to both channels, and
//! a frame whose SBR data has none plays the last frame's values again.

use crate::ps::Reader;
use crate::ps::hybrid::{MAX_SPLIT, REACH};
use crate::ps::mix::{Slots, Stereo};
use crate::sbr::qmf::{Complex, LOW, SLOTS, SUBBANDS, Synthesis};

/// What a frame's SBR data gave parametric stereo.
#[derive(Debug, Clone, Copy)]
pub enum Data<'a> {
    /// Its data: the bytes holding it, its first bit after the extension ID, and the bits its
    /// SBR extension gives it.
    Coded {
        /// The SBR data's bytes.
        bytes: &'a [u8],
        /// The first bit of parametric stereo's data.
        start: usize,
        /// The bits its extension gives it.
        len: usize,
    },
    /// None: no SBR data, or SBR data without parametric stereo's.
    Missing,
}

/// Two channels from a mono SBR decode: the reader, the mixing, and the right channel's
/// synthesis bank once the channels differ.
#[derive(Debug, Clone)]
pub struct Channels {
    reader: Reader,
    stereo: Stereo,
    /// The right channel's bank: None while both channels have been the same, when it would
    /// hold what the left one holds.
    right: Option<Synthesis>,
    left_slots: Box<Slots>,
    right_slots: Box<Slots>,
}

impl Default for Channels {
    fn default() -> Self {
        Self {
            reader: Reader::new(),
            stereo: Stereo::new(),
            right: None,
            left_slots: Box::new([[Complex::default(); SUBBANDS]; SLOTS]),
            right_slots: Box::new([[Complex::default(); SUBBANDS]; SLOTS]),
        }
    }
}

impl Channels {
    /// Before the first frame.
    pub fn new() -> Self {
        Self::default()
    }

    /// Makes one frame's two channels: `mono` the SBR output's slots, `low` the core's
    /// subbands for this frame's slots and the next frame's first, `left` the mono decode's
    /// synthesis bank, which becomes the left channel's; `out` the left channel's samples,
    /// then the right's.
    pub fn frame(
        &mut self,
        data: Data<'_>,
        mono: &Slots,
        low: &[[Complex; LOW]],
        top: usize,
        left: &mut Synthesis,
        out: &mut [f32],
    ) {
        self.frame_on::<false>(data, mono, low, top, left, out);
    }

    /// [`Channels::frame`] inlined into its caller; where `WIDE`, a caller compiled for AVX2
    /// (`crate::simd`), the loops it keeps out of line take AVX2 too.
    #[inline(always)]
    pub(crate) fn frame_on<const WIDE: bool>(
        &mut self,
        data: Data<'_>,
        mono: &Slots,
        low: &[[Complex; LOW]],
        top: usize,
        left: &mut Synthesis,
        out: &mut [f32],
    ) {
        let mut lookahead = [[Complex::default(); MAX_SPLIT]; REACH];
        for (to, from) in lookahead.iter_mut().zip(low.iter().skip(SLOTS)) {
            if let Some(from) = from.first_chunk::<MAX_SPLIT>() {
                *to = *from;
            }
        }
        let (ls, rs) = (&mut *self.left_slots, &mut *self.right_slots);
        let mixed = match data {
            Data::Coded { bytes, start, len } => match self.reader.read(bytes, start, len) {
                Ok(frame) => {
                    self.stereo
                        .frame_on::<WIDE>(&frame, mono, &lookahead, ls, rs);
                    true
                }
                Err(_) => {
                    self.stereo.refused(self.reader.refusal());
                    false
                }
            },
            Data::Missing => self.stereo.repeat_on::<WIDE>(mono, &lookahead, ls, rs),
        };
        let (l_out, r_out) = out.split_at_mut(out.len() / 2);
        if !mixed {
            left.frame_on::<WIDE>(mono, l_out);
            match &mut self.right {
                Some(right) => right.frame_on::<WIDE>(mono, r_out),
                None => r_out.copy_from_slice(l_out),
            }
            return;
        }
        for slot in ls.iter_mut().chain(rs.iter_mut()) {
            for x in slot.iter_mut().skip(top) {
                *x = Complex::default();
            }
        }
        let right = self.right.get_or_insert_with(|| left.clone());
        left.frame_on::<WIDE>(ls, l_out);
        right.frame_on::<WIDE>(rs, r_out);
    }
}
