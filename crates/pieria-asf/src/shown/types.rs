//! When pictures are shown by their types: MPEG-1's, MPEG-2's, MPEG-4 Part 2's and VC-1's.

use pieria_avi::BitmapInfo;
use pieria_headers::vc1::{self, Coding, Profile, StructC};
use pieria_headers::{mpeg2, mpeg4, nal};

/// How much of a VC-1 picture is read for its type.
const PICTURE_START: usize = 8;

/// The state of a stream whose pictures' types tell when they're shown.
#[derive(Debug)]
pub(super) struct Types {
    codec: Typed,
    /// Whether every picture but B-pictures is shown when the next one is decoded: where the
    /// stream says it may hold B-pictures, and from the first one on in any case.
    delayed: bool,
    /// Whether the stream's first picture is shown when it's decoded all the same, as MPEG-1's
    /// and MPEG-2's is.
    first_at_once: bool,
    /// The last picture that isn't a B-picture, not yet timed, and whether one followed it.
    last: Option<(usize, bool)>,
}

/// How a picture's type is read.
#[derive(Debug, Clone, Copy)]
pub(super) enum Typed {
    Mpeg2,
    Mpeg4,
    Vc1(Coding),
}

impl Types {
    pub(super) fn new(codec: Typed, delayed: bool, first_at_once: bool) -> Self {
        Self {
            codec,
            delayed,
            first_at_once,
            last: None,
        }
    }

    /// Takes frame number `place`, and gives the frames whose times are now known, each with the
    /// number of the frame at whose time it's shown.
    pub(super) fn push(&mut self, place: usize, data: &[u8]) -> Vec<(usize, usize)> {
        if self.codec.is_b(data) {
            self.delayed = true;
            if let Some((_, followed)) = &mut self.last {
                *followed = true;
            }
            return vec![(place, place)];
        }
        let known = self.finish(place);
        self.last = Some((place, false));
        known.into_iter().collect()
    }

    /// The last picture that isn't a B-picture, now that the next one is known to be frame `next`.
    pub(super) fn finish(&mut self, next: usize) -> Option<(usize, usize)> {
        let (place, followed) = self.last.take()?;
        let at_once = std::mem::take(&mut self.first_at_once);
        let late = (followed || self.delayed) && !at_once;
        Some((place, if late { next } else { place }))
    }
}

impl Typed {
    /// Whether the frame `data` is a B-picture. One whose header doesn't read isn't.
    pub(super) fn is_b(self, data: &[u8]) -> bool {
        match self {
            Self::Mpeg2 => mpeg2::starts_b_picture(data),
            Self::Mpeg4 => {
                let first = mpeg4::pictures(data).next();
                first.is_some_and(|(_, kind)| kind == mpeg4::PictureType::B)
            }
            Self::Vc1(coding) => {
                let picture = match coding.profile {
                    Profile::Advanced => advanced_picture(data),
                    _ => data.get(..PICTURE_START).unwrap_or(data).to_vec(),
                };
                vc1::is_shown_early(&picture, &coding).unwrap_or(false)
            }
        }
    }
}

/// The first bytes of the Advanced profile picture in `data`: after its start code, or, where the
/// frame doesn't begin with one, the frame's own.
pub(super) fn advanced_picture(data: &[u8]) -> Vec<u8> {
    let at = if data.starts_with(&[0, 0, 1]) {
        let code = [0, 0, 1, vc1::FRAME];
        let found = data.windows(code.len()).position(|w| w == code);
        found.map_or(data.len(), |at| at + code.len())
    } else {
        0
    };
    let start = data.get(at..).unwrap_or_default();
    nal::rbsp(start.get(..PICTURE_START).unwrap_or(start))
}

/// What tells when a VC-1 stream's pictures are shown, of the Advanced profile or not, whose setup
/// data and first keyframe are `setup`; none where they're shown as they're decoded.
pub(super) fn vc1(advanced: bool, format: &BitmapInfo, setup: &[u8]) -> Option<Types> {
    if advanced {
        let stream = vc1::find_stream(setup).ok().flatten();
        let coding = Coding {
            profile: Profile::Advanced,
            interlace: stream.is_some_and(|s| s.sequence.interlace),
            ..Coding::default()
        };
        return Some(Types::new(Typed::Vc1(coding), true, false));
    }
    match vc1::parse_struct_c(&format.extra) {
        Ok(StructC::SimpleMain(m)) if m.max_b_frames > 0 => {
            let coding = Coding::simple_main(&m, 0, 0);
            Some(Types::new(Typed::Vc1(coding), true, false))
        }
        _ => None,
    }
}
