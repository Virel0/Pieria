//! [`Engine`]: the decoders on the processor that [`super::CpuDecoder`] wraps, one for each
//! codec, each made from the decoder its crate's threaded entry point hands over.

use pieria_gpu::decode::{PPS_IDS, SPS_IDS, hevc};
use pieria_headers::h264;
use pieria_headers::hevc as h265;

use super::av1::Av1;
use super::mpeg2::Mpeg2;
use super::mpeg4::Mpeg4;
use super::sets::Sets;
use super::vc1::Vc1;
use super::vp8::Vp8;
use super::vp9::Vp9;

/// One of Pieria's decoders on the processor, with what its stream has said of its format.
pub(crate) enum Engine<'a> {
    H264(&'a mut pieria_h264::Decoder, Sets<h264::Sps>),
    H265(&'a mut pieria_hevc::Decoder, Sets<h265::Sps>),
    /// Boxed, as its stream's state is large.
    Av1(Box<Av1<'a>>),
    Mpeg2(Box<Mpeg2<'a>>),
    Mpeg4(Box<Mpeg4<'a>>),
    Vp8(Vp8<'a>),
    Vp9(Box<Vp9<'a>>),
    Vc1(Box<Vc1<'a>>),
}

impl<'a> From<&'a mut pieria_vc1::Decoder> for Engine<'a> {
    fn from(decoder: &'a mut pieria_vc1::Decoder) -> Self {
        Self::Vc1(Box::new(Vc1::new(decoder)))
    }
}

impl<'a> From<&'a mut pieria_h264::Decoder> for Engine<'a> {
    fn from(decoder: &'a mut pieria_h264::Decoder) -> Self {
        Self::H264(decoder, Sets::new(SPS_IDS, PPS_IDS))
    }
}

impl<'a> From<&'a mut pieria_hevc::Decoder> for Engine<'a> {
    fn from(decoder: &'a mut pieria_hevc::Decoder) -> Self {
        Self::H265(decoder, Sets::new(hevc::SPS_IDS, hevc::PPS_IDS))
    }
}

impl<'a> From<&'a mut pieria_av1dec::Decoder> for Engine<'a> {
    fn from(decoder: &'a mut pieria_av1dec::Decoder) -> Self {
        Self::Av1(Box::new(Av1::new(decoder)))
    }
}

impl<'a> From<&'a mut pieria_mpeg2::Decoder> for Engine<'a> {
    fn from(decoder: &'a mut pieria_mpeg2::Decoder) -> Self {
        Self::Mpeg2(Box::new(Mpeg2::new(decoder)))
    }
}

impl<'a> From<&'a mut pieria_mpeg4::Decoder> for Engine<'a> {
    fn from(decoder: &'a mut pieria_mpeg4::Decoder) -> Self {
        Self::Mpeg4(Box::new(Mpeg4::new(decoder)))
    }
}

impl<'a> From<&'a mut pieria_vp9::Decoder> for Engine<'a> {
    fn from(decoder: &'a mut pieria_vp9::Decoder) -> Self {
        Self::Vp9(Box::new(Vp9::new(decoder)))
    }
}
