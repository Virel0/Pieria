//! What a GPU's encoder leaves unsaid of its pictures' samples, put into its output: their colours,
//! range and chroma's place in the sequence parameter sets, and with H.265 the light of HDR10 in
//! SEI messages at each key picture, as the processor's encoders say them themselves. It is done
//! here for every encoder alike, so that no driver is asked for any of it.

use pieria_core::{Error, Limits};
use pieria_h264enc::Signal;
use pieria_headers::nal::{annex_b, rbsp};
use pieria_headers::{SignalPlace, h264, hevc};
use pieria_hevcenc::Described;

use super::VideoCodec;

/// The flags that end `vui_parameters( )` after chroma's place, all 0 where nothing else is given:
/// H.264's (E.1.1) from `timing_info_present_flag` to `bitstream_restriction_flag`, and H.265's
/// (E.2.1) from `neutral_chroma_indication_flag` to `bitstream_restriction_flag`.
const H264_FLAGS: u32 = 5;
const H265_FLAGS: u32 = 6;

/// What the encoder's output is to say besides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Saying {
    signal: Signal,
    /// SEI messages for each key picture, each in a NAL unit after a start code.
    messages: Vec<u8>,
}

impl Saying {
    /// What a stream of `codec` is to say of pictures that are `described`: none where there is
    /// nothing to say, or for AV1, whose encoder's output stays as it is.
    pub(crate) fn of(codec: VideoCodec, described: &Described) -> Option<Self> {
        let signal = Signal {
            colour: described.colour,
            full_range: described.full_range,
            siting: described.siting,
        };
        let mut messages = Vec::new();
        match codec {
            VideoCodec::H264 => {}
            VideoCodec::H265 => described.messages(&mut messages),
            VideoCodec::Av1 => return None,
        }
        let anything = signal != Signal::default() || !messages.is_empty();
        (anything && signal.fits()).then_some(Self { signal, messages })
    }

    /// The sequence parameter set `nal` with the signal in it. None where it doesn't read, which
    /// is then written as the encoder made it.
    pub(super) fn sequence(&self, codec: VideoCodec, nal: &[u8]) -> Option<Vec<u8>> {
        type Find = fn(&[u8], &Limits) -> Result<SignalPlace, Error>;
        let (header, find, flags): (_, Find, _) = match codec {
            VideoCodec::H264 => (1, h264::signal_place, H264_FLAGS),
            VideoCodec::H265 => (2, hevc::signal_place, H265_FLAGS),
            VideoCodec::Av1 => return None,
        };
        let place = find(nal, &Limits::default()).ok()?;
        let (header, payload) = nal.split_at_checked(header)?;
        let place = (place.present, place.fields);
        Some(self.signal.put((header, &rbsp(payload)), place, flags))
    }

    /// The NAL units a key picture has before its slices.
    pub(super) fn messages(&self) -> Vec<&[u8]> {
        annex_b(&self.messages)
    }
}

#[cfg(test)]
mod tests;
