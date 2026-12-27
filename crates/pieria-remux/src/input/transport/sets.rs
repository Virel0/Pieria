//! The parameter sets a transport stream's H.264 or HEVC pictures are decoded with, which come
//! among them: the ones in force, for a keyframe sent without them and for fMP4's configuration
//! record.

use pieria_core::{Error, Limits};
use pieria_headers::{config, h264, hevc};

use super::{H264, HEVC, unsupported};

/// How a stream's pictures are coded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Coding {
    H264,
    Hevc,
}

/// What [`Sets::take`] made of a NAL unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Taken {
    /// It isn't a parameter set.
    Other,
    /// A set already in force.
    Known,
    /// A set that wasn't, or differs from the one it replaces.
    New,
}

impl Coding {
    /// Of a stream of transport stream type `kind`.
    pub(super) fn of(kind: u8) -> Result<Self, Error> {
        match kind {
            H264 => Ok(Self::H264),
            HEVC => Ok(Self::Hevc),
            _ => Err(unsupported(
                "copying video other than H.264 or HEVC from a transport stream",
            )),
        }
    }

    /// Which kind of parameter set `unit` is: 0 a video, 1 a sequence, 2 a picture parameter set.
    /// Those of HEVC's layers above the base one don't count.
    fn set(self, unit: &[u8]) -> Option<usize> {
        let (&first, &second) = (unit.first()?, unit.get(1)?);
        match self {
            Self::H264 => match first & 0x1F {
                7 => Some(1),
                8 => Some(2),
                _ => None,
            },
            Self::Hevc if first & 1 == 0 && second >> 3 == 0 => {
                let place = usize::from(first >> 1).checked_sub(32)?;
                (place < 3).then_some(place)
            }
            Self::Hevc => None,
        }
    }

    /// Whether `unit` is the first slice of a picture (H.264's `first_mb_in_slice` 0, HEVC's
    /// `first_slice_segment_in_pic_flag`), of the base layer in HEVC.
    pub(super) fn starts_picture(self, unit: &[u8]) -> bool {
        let top_bit = |at: usize| unit.get(at).is_some_and(|b| b & 0x80 != 0);
        match (self, unit) {
            (Self::H264, [first, ..]) => matches!(first & 0x1F, 1 | 2 | 5) && top_bit(1),
            (Self::Hevc, [first, second, ..]) => {
                first >> 1 < 32 && first & 1 == 0 && second >> 3 == 0 && top_bit(2)
            }
            _ => false,
        }
    }
}

/// A stream's parameter sets in force: the last sent of each kind and number.
#[derive(Debug, Clone)]
pub(super) struct Sets {
    pub(super) coding: Coding,
    kinds: [Vec<(u8, Vec<u8>)>; 3],
}

impl Sets {
    pub(super) fn new(coding: Coding) -> Self {
        Self {
            coding,
            kinds: [Vec::new(), Vec::new(), Vec::new()],
        }
    }

    /// Takes `unit` in if it's a parameter set. One that doesn't read is left out.
    pub(super) fn take(&mut self, unit: &[u8], limits: &Limits) -> Taken {
        let kind = self.coding.set(unit);
        let Some((kind, held)) = kind.and_then(|k| Some((k, self.kinds.get_mut(k)?))) else {
            return Taken::Other;
        };
        if held.iter().any(|(_, set)| set == unit) {
            return Taken::Known;
        }
        let number = match (self.coding, kind) {
            (Coding::H264, 1) => h264::parse_sequence(unit, limits).map(|s| s.seq_parameter_set_id),
            (Coding::H264, _) => h264::picture_ids(unit).map(|ids| ids.0),
            (Coding::Hevc, 0) => hevc::video_id(unit),
            (Coding::Hevc, 1) => hevc::sequence_id(unit),
            (Coding::Hevc, _) => hevc::picture_ids(unit).map(|ids| ids.0),
        };
        // Longer than a record can hold is no set an encoder makes.
        if let Some(number) = number.ok().filter(|_| u16::try_from(unit.len()).is_ok()) {
            match held.iter_mut().find(|(n, _)| *n == number) {
                Some((_, set)) => *set = unit.to_vec(),
                None => held.push((number, unit.to_vec())),
            }
        }
        Taken::New
    }

    /// Whether `unit` is a parameter set.
    pub(super) fn is_set(&self, unit: &[u8]) -> bool {
        self.coding.set(unit).is_some()
    }

    /// Whether there's a set of each kind the coding has.
    pub(super) fn complete(&self) -> bool {
        let [video, sequence, picture] = &self.kinds;
        let named = self.coding == Coding::H264 || !video.is_empty();
        named && !sequence.is_empty() && !picture.is_empty()
    }

    /// Whether `units` have one of each kind among them.
    pub(super) fn all_in(&self, units: &[&[u8]]) -> bool {
        let first = usize::from(self.coding == Coding::H264);
        (first..3).all(|kind| units.iter().any(|u| self.coding.set(u) == Some(kind)))
    }

    /// The sets, each after a start code.
    pub(super) fn annex_b(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for (_, set) in self.kinds.iter().flatten() {
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(set);
        }
        out
    }

    /// The configuration record that holds the sets, for samples of 4-byte lengths.
    pub(super) fn record(&self, limits: &Limits) -> Result<Vec<u8>, Error> {
        let [video, sequence, picture] = [0, 1, 2].map(|kind| {
            let held = self.kinds.get(kind).map_or(&[][..], Vec::as_slice);
            held.iter().map(|(_, s)| s.as_slice()).collect::<Vec<_>>()
        });
        match self.coding {
            Coding::H264 => config::write_avc_config_of(&sequence, &picture),
            Coding::Hevc => config::write_hevc_config_of([&video, &sequence, &picture], limits),
        }
    }

    /// Whether `units` hold one picture at most, or the two fields of one frame.
    pub(super) fn one_picture(&self, units: &[&[u8]], limits: &Limits) -> bool {
        let mut starts = units.iter().filter(|u| self.coding.starts_picture(u));
        match (starts.next(), starts.next(), starts.next()) {
            (_, None, _) => true,
            (Some(a), Some(b), None) if self.coding == Coding::H264 => {
                let field = |slice: &[u8]| -> Option<(u32, bool)> {
                    let id = h264::slice_pps_id(slice).ok()?;
                    let find = |kind: usize, id: u8| {
                        let held = self.kinds.get(kind)?;
                        held.iter().find(|(n, _)| *n == id).map(|(_, s)| s)
                    };
                    let pps = find(2, id)?;
                    let sps = find(1, h264::picture_ids(pps).ok()?.1)?;
                    let sps = h264::parse_sequence(sps, limits).ok()?;
                    let pps = h264::parse_picture(pps, &sps, limits).ok()?;
                    let s = h264::parse_slice_header(slice, &sps, &pps, limits).ok()?;
                    s.field_pic.then_some((s.frame_num, s.bottom_field))
                };
                match (field(a), field(b)) {
                    (Some((n, top)), Some((m, bottom))) => n == m && top != bottom,
                    _ => false,
                }
            }
            _ => false,
        }
    }
}
