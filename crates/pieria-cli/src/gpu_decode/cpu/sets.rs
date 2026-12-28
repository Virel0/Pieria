//! The parameter sets an H.264 or H.265 stream sends before its first picture, which the
//! processor's decoders are described by ([`Sets`]).

use pieria_core::Limits;
use pieria_gpu::decode::{Format, h264_format, hevc_format};
use pieria_headers::h264::{self, parse_sequence, picture_ids, slice_pps_id};
use pieria_headers::hevc as h265;

/// What a stream's parameter sets say that its format needs, until its first picture: each
/// sequence parameter set, by ID, and the ID of the one each picture parameter set names.
pub(crate) struct Sets<S> {
    sequences: Vec<Option<S>>,
    pictures: Vec<Option<u8>>,
}

impl<S> Sets<S> {
    /// None sent yet, of as many as the codec has IDs for.
    pub(super) fn new(sequences: usize, pictures: usize) -> Self {
        Self {
            sequences: std::iter::repeat_with(|| None).take(sequences).collect(),
            pictures: vec![None; pictures],
        }
    }

    fn keep_sequence(&mut self, id: u8, sps: S) {
        if let Some(at) = self.sequences.get_mut(usize::from(id)) {
            *at = Some(sps);
        }
    }

    fn keep_picture(&mut self, (id, sequence): (u8, u8)) {
        if let Some(at) = self.pictures.get_mut(usize::from(id)) {
            *at = Some(sequence);
        }
    }

    /// The sequence a slice naming picture parameter set `id` is in.
    fn sequence(&self, id: u8) -> Option<&S> {
        let sequence = (*self.pictures.get(usize::from(id))?)?;
        self.sequences.get(usize::from(sequence))?.as_ref()
    }
}

impl Sets<h264::Sps> {
    /// Takes the next H.264 unit: the format of the sequence it is in, if it is a slice.
    pub(super) fn h264(&mut self, nal: &[u8], limits: &Limits) -> Option<Format> {
        match nal.first().filter(|&&h| h & 0x80 == 0)? & 0x1F {
            7 => {
                let sps = parse_sequence(nal, limits).ok()?;
                self.keep_sequence(sps.seq_parameter_set_id, sps);
            }
            8 => self.keep_picture(picture_ids(nal).ok()?),
            1 | 5 => return Some(h264_format(self.sequence(slice_pps_id(nal).ok()?)?)),
            _ => {}
        }
        None
    }
}

impl Sets<h265::Sps> {
    /// Takes the next H.265 unit: the format of the sequence it is in, if it is the first slice
    /// segment of a picture of the base layer.
    pub(super) fn h265(&mut self, nal: &[u8], limits: &Limits) -> Option<Format> {
        let header = h265::nal_header(nal).ok()?;
        match header.nal_unit_type {
            h265::NalHeader::SPS => {
                let sps = h265::parse_sequence(nal, limits).ok()?;
                self.keep_sequence(sps.sps_seq_parameter_set_id, sps);
            }
            h265::NalHeader::PPS => self.keep_picture(h265::picture_ids(nal).ok()?),
            // first_slice_segment_in_pic_flag, the payload's first bit.
            _ if header.is_slice() && nal.get(2).is_some_and(|b| b & 0x80 != 0) => {
                return Some(hevc_format(self.sequence(h265::slice_pps_id(nal).ok()?)?));
            }
            _ => {}
        }
        None
    }
}
