//! The end of an H.264 or VP9 group of pictures that a window measures nothing in: from the frame
//! after the last one measured before an IDR picture (or before the stream's end) up to that
//! picture, every frame is left out, reference frames too, when the stream is decoded on the
//! processor. Nothing measured can be decoded from them: an IDR picture marks every picture
//! before it unused for reference (ITU-T H.264, 8.2.5.1) and, where it doesn't set
//! `no_output_of_prior_pics_flag`, puts out the pictures still waiting before itself (C.4.4),
//! whether the frames left out were decoded or not.
//!
//! Frames are left out only where that is certain from what was read ahead: the frames up to
//! the IDR picture are all read, none is measured, and each holds only slices of non-IDR frame
//! pictures (frames or MBAFF frames) and units the decoder passes over. A field picture pairs
//! with the picture before or after it, a parameter set or data partition changes what the
//! decoder does next, and a frame shown before the first keyframe fed takes its time as a
//! leading picture does; any of them, or a picture whose header doesn't read, keeps the
//! frames around it decoded. An I picture that isn't IDR (an open GOP's keyframe, a recovery
//! point) is no end, as later pictures may predict across it: its slices are those of a
//! non-IDR frame, so it is left out like any other frame between the last one measured and a
//! later IDR picture, and kept, with the frames before it, where something after it up to the
//! IDR picture may be measured.
//!
//! A VP9 key frame ends a group as an IDR picture does: it is stored in every reference slot and
//! resets the probabilities, segmentation and loop filter deltas a frame takes from those before
//! it (VP9 bitstream specification, 7.2 and 8.2), and no picture waits to be put out past it. The
//! frames left out before it are chunks that show one frame each and whose headers read.

use pieria_core::Limits;
use pieria_headers::h264::{
    Pps, RefPicMarking, Sps, parse_picture, parse_sequence, parse_slice_header, picture_ids,
    slice_pps_id,
};
use pieria_headers::vp9::{Frame, Stream, frames};

/// NAL unit types (table 7-1).
const NON_IDR: u8 = 1;
const PARTITION_A: u8 = 2;
const PARTITION_C: u8 = 4;
const IDR: u8 = 5;
const SPS: u8 = 7;
const PPS: u8 = 8;

/// How many of a slice's first bytes its header is read from: past them a header is too long
/// to be read, and the frame is kept.
const HEADER_BYTES: usize = 1024;

/// What a frame is, for leaving out the end of a group of pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    /// An IDR picture that puts out the pictures waiting before it, or a VP9 key frame: nothing
    /// after it is decoded from a frame before it.
    Idr,
    /// Slices of non-IDR frame pictures and units the decoder passes over, or a VP9 chunk that
    /// shows one frame: frames that may be left out together, up to an IDR picture.
    Plain,
    /// A field picture, which pairs with the picture before or after it.
    Field,
    /// Anything else: parameter sets, data partitions, an IDR picture that drops the pictures
    /// waiting, slices whose headers don't read, or a VP9 chunk that doesn't read or doesn't
    /// show one frame.
    Other,
}

/// A parameter set as the stream last sent it, and what it says.
type Kept<T> = Option<(Vec<u8>, T)>;

/// The parameter sets sent so far, kept as `pieria-h264`'s decoder keeps them: a picture
/// parameter set read with the sequence parameter set it names, and read again when that one
/// changes.
#[derive(Debug)]
pub(crate) struct Sets {
    limits: Limits,
    sequences: Vec<Kept<Sps>>,
    pictures: Vec<Kept<Pps>>,
}

impl Sets {
    /// None sent yet; sets are read within `limits`.
    pub(crate) fn new(limits: &Limits) -> Self {
        Self {
            limits: *limits,
            sequences: vec![None; 32],
            pictures: vec![None; 256],
        }
    }

    /// Takes `unit` if it is a sequence or picture parameter set.
    pub(crate) fn take(&mut self, unit: &[u8]) {
        match unit.first().map(|h| h & 0x1F) {
            Some(SPS) => self.sequence(unit),
            Some(PPS) => self.picture(unit),
            _ => {}
        }
    }

    fn sequence(&mut self, unit: &[u8]) {
        let Ok(sps) = parse_sequence(unit, &self.limits) else {
            return;
        };
        let id = sps.seq_parameter_set_id;
        let Some(entry) = self.sequences.get_mut(usize::from(id)) else {
            return;
        };
        if entry.as_ref().is_some_and(|(nal, _)| nal == unit) {
            return;
        }
        for kept in &mut self.pictures {
            if let Some((nal, pps)) = kept.as_ref()
                && pps.seq_parameter_set_id == id
            {
                *kept = parse_picture(nal, &sps, &self.limits)
                    .ok()
                    .map(|pps| (nal.clone(), pps));
            }
        }
        *entry = Some((unit.to_vec(), sps));
    }

    fn picture(&mut self, unit: &[u8]) {
        let Ok((id, sps_id)) = picture_ids(unit) else {
            return;
        };
        let Some(Some((_, sps))) = self.sequences.get(usize::from(sps_id)) else {
            return;
        };
        let Ok(pps) = parse_picture(unit, sps, &self.limits) else {
            return;
        };
        if let Some(entry) = self.pictures.get_mut(usize::from(id))
            && entry.as_ref().is_none_or(|(nal, _)| nal != unit)
        {
            *entry = Some((unit.to_vec(), pps));
        }
    }

    /// The parameter sets slice `unit` names.
    fn of(&self, unit: &[u8]) -> Option<(&Sps, &Pps)> {
        let pps_id = slice_pps_id(unit).ok()?;
        let (_, pps) = self.pictures.get(usize::from(pps_id))?.as_ref()?;
        let (_, sps) = self
            .sequences
            .get(usize::from(pps.seq_parameter_set_id))?
            .as_ref()?;
        Some((sps, pps))
    }

    /// Whether slice `unit` is of a field picture; none where its header doesn't read.
    fn field(&self, unit: &[u8]) -> Option<bool> {
        let (sps, pps) = self.of(unit)?;
        if sps.frame_mbs_only {
            return Some(false);
        }
        let head = unit.get(..HEADER_BYTES).unwrap_or(unit);
        Some(
            parse_slice_header(head, sps, pps, &self.limits)
                .ok()?
                .field_pic,
        )
    }

    /// Whether IDR slice `unit` lets the pictures waiting before it be put out.
    fn puts_out_prior(&self, unit: &[u8]) -> bool {
        let Some((sps, pps)) = self.of(unit) else {
            return false;
        };
        let head = unit.get(..HEADER_BYTES).unwrap_or(unit);
        parse_slice_header(head, sps, pps, &self.limits).is_ok_and(|s| {
            matches!(
                s.dec_ref_pic_marking,
                Some(RefPicMarking::Idr {
                    no_output_of_prior_pics: false,
                    ..
                })
            )
        })
    }

    /// Takes the parameter sets among a frame's `units`, in order, and says what the frame is.
    pub(crate) fn classify(&mut self, units: &[&[u8]]) -> Class {
        let (mut idr, mut field, mut slices, mut other) = (None, None, 0, false);
        for unit in units {
            let Some(&header) = unit.first() else {
                continue;
            };
            if header & 0x80 != 0 {
                other = true;
                continue;
            }
            match header & 0x1F {
                SPS | PPS => {
                    self.take(unit);
                    other = true;
                }
                PARTITION_A..=PARTITION_C => other = true,
                IDR if idr.is_none() => idr = Some(self.puts_out_prior(unit)),
                NON_IDR => {
                    slices += 1;
                    field = field.or_else(|| Some(self.field(unit)));
                }
                _ => {}
            }
        }
        match (idr, field) {
            (Some(true), _) => Class::Idr,
            (Some(false), _) => Class::Other,
            _ if other || slices == 0 => Class::Other,
            (None, Some(Some(true))) => Class::Field,
            (None, Some(Some(false))) => Class::Plain,
            _ => Class::Other,
        }
    }
}

/// What VP9 chunk `data`, the next in decoding order after those `stream` read, is.
fn vp9_class(stream: &mut Stream, data: &[u8]) -> Class {
    let Ok(coded) = frames(data) else {
        stream.lose();
        return Class::Other;
    };
    let (mut key, mut shown) = (false, 0);
    for (n, frame) in coded.into_iter().enumerate() {
        match stream.frame(frame) {
            Ok(Some(Frame::Decode { header, .. })) => {
                key |= n == 0 && header.key_frame;
                shown += u32::from(header.show_frame);
            }
            Ok(Some(Frame::Show { .. })) => shown += 1,
            Ok(None) | Err(_) => return Class::Other,
        }
    }
    match (shown, key) {
        (1, true) => Class::Idr,
        (1, false) => Class::Plain,
        _ => Class::Other,
    }
}

/// What tells a stream's frames apart: its headers so far.
#[derive(Debug)]
enum Headers {
    H264(Sets),
    Vp9(Box<Stream>),
}

/// Leaving out the end of each group of pictures, as frames go to the decoder in decoding
/// order.
#[derive(Debug)]
pub(crate) struct Tail {
    headers: Headers,
    /// Whether frames are being left out up to the next IDR picture (or the end).
    run: bool,
    /// What the last frame that went by was.
    last: Class,
}

impl Tail {
    /// An H.264 stream's start, its configuration's parameter sets `config` taken.
    pub(crate) fn new(limits: &Limits, config: &[Vec<u8>]) -> Self {
        let mut sets = Sets::new(limits);
        for unit in config {
            sets.take(unit);
        }
        Self::with(Headers::H264(sets))
    }

    /// A VP9 stream's start.
    pub(crate) fn vp9() -> Self {
        Self::with(Headers::Vp9(Box::default()))
    }

    fn with(headers: Headers) -> Self {
        Self {
            headers,
            run: false,
            last: Class::Other,
        }
    }

    /// What the next frame read, of `units` (one chunk, for VP9), is. Every frame must be shown
    /// to it, in decoding order.
    pub(crate) fn classify(&mut self, units: &[&[u8]]) -> Class {
        match (&mut self.headers, units) {
            (Headers::H264(sets), _) => sets.classify(units),
            (Headers::Vp9(stream), [chunk]) => vp9_class(stream, chunk),
            (Headers::Vp9(stream), _) => {
                stream.lose();
                Class::Other
            }
        }
    }

    /// Says whether the next frame in decoding order, shown at `t` and of class `class`, is
    /// left out as the end of its group of pictures. `ahead` gives the frames read after it,
    /// in decoding order; `end` says whether they are the last; `measured` says whether a
    /// frame shown at a time may be measured; `first_key` is the time of the first keyframe
    /// fed. Every frame must be shown to it, those left out otherwise too.
    pub(crate) fn leaves_out(
        &mut self,
        (t, class): (i64, Class),
        mut ahead: impl Iterator<Item = (i64, Class)>,
        (end, first_key): (bool, Option<i64>),
        measured: impl Fn(i64) -> bool,
    ) -> bool {
        let last = std::mem::replace(&mut self.last, class);
        if self.run {
            self.run = class != Class::Idr;
            return self.run;
        }
        let Some(key) = first_key else {
            return false;
        };
        let unmeasured = |t: i64, class: Class| class == Class::Plain && t >= key && !measured(t);
        if last == Class::Field || !unmeasured(t, class) {
            return false;
        }
        self.run = ahead
            .find_map(|(t, class)| match class {
                Class::Idr => Some(true),
                _ if unmeasured(t, class) => None,
                _ => Some(false),
            })
            .unwrap_or(end);
        self.run
    }
}

#[cfg(test)]
mod tests;
