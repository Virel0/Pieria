//! What a VP9 stream signals of its colour, for the picture shader: each frame's colour
//! configuration (VP9 Bitstream & Decoding Process Specification v0.7, 6.2 and 7.2.2), coded in
//! key frames and intra-only frames and carried to the inter frames after them, and from the
//! container what VP9's headers leave out ([`Container`]): the primaries and transfer, the matrix
//! where `color_space` is unknown or, for BT.2020, whether its luminance is constant, and the
//! HDR light that tone mapping takes.

use pieria_gpu::decode::Codec;
use pieria_gpu::picture::Light;
use pieria_headers::Colour as Described;
use pieria_headers::hdr::{self, HdrLight};
use pieria_headers::vp9::{self, ColorConfig, Frame};
use pieria_remux::File;

use super::Stream;

/// A VP9 stream's colour as its frames go by: `pieria-headers`' reading of the stream, which
/// keeps the colour configuration in force as the decoder's own reading does, and the
/// container's colour description, if it has one.
#[derive(Debug, Clone, Default)]
pub(crate) struct Vp9Colour {
    headers: vp9::Stream,
    /// The container's primaries, transfer and matrix, as H.273 numbers them.
    container: Option<[u8; 3]>,
}

impl Vp9Colour {
    /// A stream at its start, in a container whose colour description is `container`.
    pub(crate) fn new(container: Option<&pieria_probe::Colour>) -> Self {
        Self {
            headers: vp9::Stream::new(),
            container: container.map(|c| [c.primaries, c.transfer, c.matrix]),
        }
    }

    /// Takes in `chunk`, a frame or a superframe, telling `stream` the colour and height of each
    /// frame decoded from it. A frame that doesn't read is passed over, as the decoder says
    /// what's wrong with it; like the decoder's reading, this one then waits for a key frame.
    pub(crate) fn see(&mut self, chunk: &[u8], stream: &mut Stream) {
        let Ok(frames) = vp9::frames(chunk) else {
            self.headers.lose();
            return;
        };
        for data in frames {
            if let Ok(Some(Frame::Decode { header, .. })) = self.headers.frame(data) {
                let [_, height] = header.size;
                stream.sequence(Some(self.colour(&header.color)), 0, height);
            }
        }
    }

    /// The colour of frames of configuration `c`: its matrix and range, the container's
    /// primaries and transfer ([`ColorConfig::colour`]).
    fn colour(&self, c: &ColorConfig) -> Described {
        c.colour(self.container)
    }
}

/// What a decoder is told beside a video stream. For VP9, what its container says beside its
/// frames, which they leave out ([`Container::of`]): its own colour description (Matroska's
/// `Colour`, MP4's `colr` or `vpcC`), its bit depth (Matroska's `BitsPerChannel`), and its HDR
/// light, as H.265's SEI messages give theirs, from Matroska's `Colour` or MP4's `mdcv` and
/// `clli` (or `SmDm` and `CoLL`): the mastering display's `LuminanceMax` and `LuminanceMin`
/// (`MasteringMetadata`) and `MaxCLL`. `MaxFALL` isn't taken, as tone mapping takes no
/// stream's. For VC-1, the colour the probe reads from its sequence header
/// ([`Container::described`]).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Container {
    pub(crate) colour: Option<pieria_probe::Colour>,
    pub(crate) bit_depth: Option<u8>,
    pub(crate) light: Light,
}

impl Container {
    /// What a decoder of `codec` is told beside `stream`, a video stream of `file`: for VP9
    /// what the container says ([`Container::of`]), for the others the colour the probe gives,
    /// which only VC-1 and MPEG-2 take from it.
    pub(crate) fn for_stream(file: &File<'_>, stream: &pieria_probe::Stream, codec: Codec) -> Self {
        if codec == Codec::Vp9 {
            return Self::of(file, stream.id);
        }
        Self::described(stream)
    }

    /// The colour the probe gives `stream`, alone.
    pub(crate) fn described(stream: &pieria_probe::Stream) -> Self {
        Self {
            colour: match &stream.details {
                pieria_probe::Details::Video(v) => v.colour,
                _ => None,
            },
            ..Self::default()
        }
    }

    /// What `file`'s container says of track `id`: Matroska's track number, MP4's track ID.
    pub(crate) fn of(file: &File<'_>, id: u64) -> Self {
        match file {
            File::Matroska(mkv) => mkv
                .tracks
                .iter()
                .find(|t| t.number == id)
                .map_or_else(Self::default, Self::of_track),
            File::Mp4(movie) => movie
                .tracks
                .iter()
                .find(|t| u64::from(t.id) == id)
                .and_then(|t| t.entries.first())
                .map_or_else(Self::default, Self::of_entry),
            File::Avi(..) | File::Asf(_) | File::Ts(_) | File::Ps(_) => Self::default(),
        }
    }

    /// A stream of `codec` at its start ([`Stream::starting`], which takes VC-1's and MPEG-2's colour from
    /// `colour`): for VP9, with the light this container gives, which VP9 has nowhere else;
    /// other codecs' light comes from their own units.
    pub(crate) fn stream(&self, codec: Codec) -> Stream {
        Stream {
            light: if codec == Codec::Vp9 {
                self.light
            } else {
                Light::default()
            },
            ..Stream::starting(codec, self.colour.as_ref())
        }
    }

    /// What an MP4 track's sample description says: its colour, and its light from the first
    /// mastering display (`mdcv` or `SmDm`) and content light level (`clli` or `CoLL`) that read,
    /// taken as an SEI message's are. Its bit depth is left to the frames, which have it.
    fn of_entry(e: &pieria_mp4::Entry) -> Self {
        let mut said = HdrLight::default();
        for atom in &e.extra {
            let l = hdr::mp4_light(atom.kind.bytes(), &atom.data);
            said.mastering = said.mastering.or(l.mastering);
            said.content = said.content.or(l.content);
        }
        let mut stream = Stream::default();
        stream.light(said);
        Self {
            colour: pieria_probe::entry_colour(e),
            bit_depth: None,
            light: stream.light,
        }
    }

    /// What a Matroska track's `Video` element says. A `MaxCLL` of 0 says nothing (CTA-861.3),
    /// and the mastering display's values RFC 9559 doesn't allow are dropped as it is read.
    fn of_track(t: &pieria_mkv::Track) -> Self {
        let described = t.video.as_ref().and_then(|v| v.colour.as_ref());
        let mastering = described.and_then(|c| c.mastering.as_ref());
        Self {
            colour: pieria_probe::track_colour(t),
            bit_depth: described
                .and_then(|c| u8::try_from(c.bits_per_channel).ok())
                .filter(|&b| b > 0),
            light: Light {
                mastering_peak: mastering.and_then(|m| m.luminance_max),
                mastering_black: mastering.and_then(|m| m.luminance_min),
                max_cll: described
                    .and_then(|c| c.max_cll)
                    .and_then(|v| u32::try_from(v).ok())
                    .filter(|&v| v > 0)
                    .map(f64::from),
            },
        }
    }
}

#[cfg(test)]
mod tests;
