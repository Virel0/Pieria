//! A DTS stream's frames: the core, or a DTS-HD substream's lossless audio where it has some.

use pieria_core::Error;
use pieria_pcm::Audio;

use super::Sent;
use crate::sink::Sink;

/// A DTS stream's decoders, and the speakers of the channels last decoded.
#[derive(Default)]
pub(crate) struct DtsFrames {
    /// Wrapper trim counts every coded frame. A gap would shift the whole presentation.
    pub(super) exact: bool,
    core: pieria_dts::Decoder,
    /// The core in the fixed-point arithmetic lossless channels over it were coded against.
    fixed: pieria_dts::FixedDecoder,
    /// Whether a frame of the stream had lossless audio.
    lossless_seen: bool,
    /// Whether a core frame was decoded for lossless audio.
    core_seen: bool,
    /// Where the frame about to be decoded starts, as the caller knows it, and where the next
    /// frame should start after the last one decoded, give or take the second value.
    pub(super) place: Option<Place>,
    next: Option<(Place, u64)>,
    /// How long the last lossless frame without a core lasted: its samples and their rate. Such
    /// a stream has no core header to say where its next frame starts.
    lasted: Option<(u32, u32)>,
    /// Where the substream of the last core frame decoded starts in a raw stream: stepped onto
    /// after the frame fails, it isn't lossless audio without its core.
    substream: Option<Place>,
    lossless: pieria_dts::Lossless,
    buffer: pieria_dts::LosslessBuffer,
    /// The speakers of the channels the core decoder gave last, in order.
    order: Vec<u32>,
    /// The lossless asset's `bOne2OneMapChannels2Speakers`, as the last static fields said.
    one_to_one: Option<bool>,
    /// The lossless channels' speaker bits, and their speakers in order.
    speakers: (u32, Vec<u32>),
    /// Whether the last frame's lossless audio was refused after its headers' CRCs passed, or a
    /// DTS Express frame was incomplete: a form this decoder doesn't decode, which ends the
    /// stream rather than leave a gap.
    pub(super) refused: bool,
}

impl super::Frames {
    /// Only an indexed start may drop a continuation before the first
    /// available synchronization point. A full stream must start cleanly.
    pub(crate) fn seek_dts(&mut self, indexed: bool) {
        if indexed && let Self::Dts(frames) = self {
            frames.buffer = pieria_dts::LosslessBuffer::after_seek();
        }
    }

    /// [`place`](Self::place) by a container's clock of `per_second` ticks a second, where it
    /// tells half a frame (5 ms) apart, so that its rounding is never taken for a lost frame.
    pub(crate) fn place_at_time(&mut self, ticks: u64, per_second: u32) {
        if per_second >= 600 {
            let ns = u128::from(ticks) * 1_000_000_000 / u128::from(per_second);
            self.place(Place::Time(u64::try_from(ns).unwrap_or(u64::MAX)));
        }
    }
}

impl DtsFrames {
    pub(super) fn carrier() -> Self {
        Self {
            exact: true,
            ..Self::default()
        }
    }
}

/// Where a frame starts: a byte of a raw stream, or a container's timestamp in nanoseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    Byte(u64),
    Time(u64),
}

/// Whether a frame starting at `at` comes after one that was missed, by where the one after the
/// last decoded should have started.
fn gap(at: Option<Place>, next: Option<(Place, u64)>) -> bool {
    match (at, next) {
        (Some(Place::Byte(at)), Some((Place::Byte(next), _))) => at != next,
        (Some(Place::Time(at)), Some((Place::Time(next), within))) => at > next + within,
        _ => false,
    }
}

/// Where the frame after one starting at `at` should start, give or take: `size` bytes on in a
/// raw stream, where the frame's checked headers give it; half its duration either way in a
/// container's timestamps, `samples` at `rate`.
fn after(at: Option<Place>, size: Option<usize>, samples: u32, rate: u32) -> Option<(Place, u64)> {
    match at? {
        Place::Byte(at) => Some((Place::Byte(at + size? as u64), 0)),
        Place::Time(at) => {
            let ns = u64::from(samples) * 1_000_000_000 / u64::from(rate.max(1));
            Some((Place::Time(at + ns), ns / 2))
        }
    }
}

/// [`after`] for a frame of `size` bytes without a core, once one was decoded that `lasted` so
/// many samples at a rate.
fn follow(at: Option<Place>, size: usize, lasted: Option<(u32, u32)>) -> Option<(Place, u64)> {
    lasted.and_then(|(samples, rate)| after(at, Some(size), samples, rate))
}

/// Keeps the speakers `mask`'s bits stand for, in order, worked out again when they change.
fn order(speakers: &mut (u32, Vec<u32>), mask: u32) {
    if speakers.0 != mask || speakers.1.is_empty() {
        let bits = (0..32).map(|b| 1u32 << b);
        *speakers = (mask, bits.filter(|b| mask & b != 0).collect());
    }
}

/// Decodes a DTS frame: its DTS-HD substream's lossless audio, where it has some, as the
/// integers ffmpeg gives, else the core alone. Lossless channels coded over the core take it as
/// `pieria_dts::FixedDecoder` decodes it, with its XCH, XXCH and XBR extensions, at 96 kHz under
/// lossless audio at 96 kHz. The core's XBR, XCH, XXCH and X96 extensions are decoded with it; a
/// frame with others but lossless audio (LBR beside a core) is refused, as ffmpeg decodes it to
/// other audio, and so is a DTS Express frame `pieria_dts` marks incomplete;
/// so is lossless audio this decoder doesn't decode (`pieria_dts::Lossless`), and lossless
/// channels over a core the fixed-point decoder doesn't decode, or whose XXCH layout ffmpeg's
/// decoder doesn't decode (`pieria_dts::FixedFrame::complete`).
pub(super) fn dts(
    frames: &mut DtsFrames,
    data: &[u8],
    sink: &mut Sink<'_, '_>,
) -> Result<Sent, Error> {
    frames.refused = false;
    let at = frames.place.take();
    if gap(at, frames.next) {
        frames.buffer.missed();
    }
    let found = frames.buffer.push(data);
    // Once the stream has shown lossless audio, its core is decoded in fixed point in every
    // frame that has one, lossless data damaged or not, as the core's prediction and filter
    // banks carry on from frame to frame.
    frames.lossless_seen |= matches!(found, Ok(Some(_)));
    let sync = data.first_chunk::<4>().map(|s| u32::from_be_bytes(*s));
    let has_core = sync == Some(pieria_headers::dts::CORE_SYNC);
    // Lossless audio without the core it lies over is damage: its core frame is missing, and the
    // core's state lost a frame, unless it's the substream of the last core frame decoded,
    // stepped onto after that frame failed. A core frame after a gap lost one too.
    let without_core = frames.core_seen && !has_core && matches!(found, Ok(Some(_)));
    let own = at.is_some() && at == frames.substream;
    if (without_core && !own) || (frames.core_seen && has_core && gap(at, frames.next)) {
        frames.fixed.missed();
    }
    if without_core {
        return Err(Error::Invalid {
            at: 0,
            what: "DTS-HD lossless audio without the core frame it lies over",
        });
    }
    // A frame laced into a container's block after its first has no timestamp of its own: it
    // starts where the one before it should have ended.
    let laced = frames.next.map(|(next, _)| next);
    let from = at.or(laced.filter(|n| matches!(n, Place::Time(_))));
    let fixed = (frames.lossless_seen && has_core).then(|| {
        frames.core_seen = true;
        // The frame's size only where the substream's CRCs vouch for it.
        let size = found.as_ref().ok().and_then(Option::as_ref).map(|f| f.size);
        let core = pieria_headers::dts::parse_core(data).ok();
        frames.next = core.and_then(|c| after(from, size, c.samples, c.sample_rate));
        frames.substream = match (at, core) {
            (Some(Place::Byte(at)), Some(c)) => Some(Place::Byte(at + c.size as u64)),
            _ => None,
        };
        frames.fixed.decode(data)
    });
    let found = match found {
        Err(e @ Error::Unsupported { .. }) => {
            frames.refused = true;
            return Err(e);
        }
        found => found?,
    };
    if let Some(found) = found {
        frames.one_to_one = found.one_to_one.or(frames.one_to_one);
        // A core the fixed-point decoder doesn't decode is left out, so that lossless audio
        // needing it is refused; so is one whose XXCH layout ffmpeg's decoder doesn't decode.
        let core = match fixed {
            Some(Ok(f)) if f.complete => Some(pieria_dts::Core {
                mask: f.speakers,
                len: f.len,
                samples: f.samples,
            }),
            Some(Ok(_) | Err(Error::Unsupported { .. })) | None => None,
            Some(Err(e)) => return Err(e),
        };
        // Prime core history while the first frame after a seek or a loss is still
        // arriving. The container places the first complete block.
        let Some(xll) = found.xll else {
            if !has_core {
                frames.next = follow(from, found.size, frames.lasted);
            }
            return Ok(Ok((std::ops::ControlFlow::Continue(()), found.size)));
        };
        let decoded = match frames.one_to_one {
            Some(one_to_one) => frames.lossless.decode(xll, one_to_one, core),
            None => Err(Error::Unsupported {
                at: 0,
                what: "DTS-HD lossless audio before the substream's static fields",
            }),
        };
        let frame = match decoded {
            Err(e @ Error::Unsupported { .. }) => {
                frames.refused = true;
                return Err(e);
            }
            frame => frame?,
        };
        if !has_core {
            frames.lasted = Some((frame.audio.len as u32, frame.audio.sample_rate));
            frames.next = follow(from, found.size, frames.lasted);
        }
        order(&mut frames.speakers, frame.speakers);
        return Ok(sink
            .send(&Audio::Int(frame.audio), &frames.speakers.1)
            .map(|flow| (flow, found.size)));
    }
    lossy(frames, data, has_core, sink)
}

fn lossy(
    frames: &mut DtsFrames,
    data: &[u8],
    has_core: bool,
    sink: &mut Sink<'_, '_>,
) -> Result<Sent, Error> {
    if frames.exact && frames.lossless_seen {
        return Err(Error::Invalid {
            at: 0,
            what: "a DTS-HD lossless frame without its lossless data",
        });
    }
    let (frame, used) = frames.core.decode(data)?;
    // ffmpeg decodes what the decoder steps over too, to more channels, more resolution or
    // lossless audio, so the rest alone wouldn't be the same audio.
    if !frame.complete {
        // A DTS Express frame not taken as within the audibility bound of ffmpeg's decoder ends
        // a raw stream too, rather than leave a gap: its frame chunk's checksum passed.
        frames.refused = !has_core;
        return Err(Error::Unsupported {
            at: 0,
            what: "DTS with extensions to its core Pieria doesn't decode",
        });
    }
    if frames.order != frame.speakers {
        frames.order = frame.speakers.to_vec();
    }
    if frame.damaged && frames.exact {
        return Err(Error::Invalid {
            at: 0,
            what: "damaged extensions in a DTS presentation",
        });
    }
    if frame.damaged {
        sink.damaged();
    }
    Ok(sink
        .send(&Audio::Float(frame.audio), &frames.order)
        .map(|flow| (flow, used)))
}
