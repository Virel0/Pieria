//! `pieria transcode`'s encoding thread: pictures from the decoder, a segment at a time, through
//! a [`VideoEncoder`], each segment's pictures written with the audio frames shown before the
//! next segment's first picture.
//!
//! A segment is one call of the encoder (more where it holds more pictures than one call
//! takes), so it starts with an IDR picture. The encoder opens on the first picture, whose
//! size and bit depth it takes. The segments are written on a thread of their own
//! ([`writing`]), so that the encoder doesn't stand still meanwhile.
//!
//! The processor's encoder isn't a [`VideoEncoder`]: it is one encoder for the whole run, cut
//! where the segments start ([`processor`]).

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::thread;

use pieria_core::{Error, Limits};
use pieria_gpu::Gpu;
use pieria_h264enc::{Chroma, Shared};
use pieria_vaapi::Picture;

use super::audio::Queue;
use super::encoders::{self, Choice, Room, Shape, VideoCodec, VideoEncoder, Wanted};
use super::output::Output;
use super::placement::{self, DecodedOn, Encodes, Placement, Seen, Shader};
use crate::cut::Cut;
use crate::gpu_decode::hosted::NVIDIA;
use crate::{Failure, failure};
use give::give;
use writing::{Part, Writing};

/// A decoded picture on its way to the encoder.
#[derive(Debug)]
pub(crate) struct Decoded {
    /// NV12 or P010, without padding; empty where the picture is `lent` or `shared`.
    pub(crate) data: Vec<u8>,
    /// How Cb and Cr lie in it: in pairs but for an encoder on the processor.
    pub(crate) chroma: Chroma,
    /// The picture where its decoder on the processor has it, for an encoder there; `data` is empty
    /// then.
    pub(crate) shared: Option<Arc<dyn Shared>>,
    /// The picture still in the decoder's surface on the GPU, where the decoder lends them.
    pub(crate) lent: Option<Picture>,
    pub(crate) size: [u32; 2],
    /// 8 or 10.
    pub(crate) depth: u8,
    /// When it's shown, in nanoseconds on the file's timeline.
    pub(crate) ns: i64,
    /// The segment it falls in.
    pub(crate) segment: usize,
}

/// What the decoding side hands over: a picture, or the end of the stream. A channel that
/// closes without the end means decoding stopped part way: nothing more is written, so no
/// segment cut short is ever put in place or listed.
#[derive(Debug)]
pub(crate) enum Fed {
    Picture(Decoded),
    End,
}

/// The next picture `receive` brings: none at the end of the stream, and a failure where the
/// decoding side stopped without saying it was done.
fn take(receive: &Receiver<Fed>) -> Result<Option<Decoded>, Failure> {
    match receive.recv() {
        Ok(Fed::Picture(p)) => Ok(Some(p)),
        Ok(Fed::End) => Ok(None),
        Err(_) => Err(Failure::new(
            5,
            "decoding stopped before the end of the stream",
        )),
    }
}

/// What encoding came to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Encoded {
    pub(crate) api: &'static str,
    pub(crate) device: String,
    pub(crate) size: [u32; 2],
    pub(crate) depth: u8,
    pub(crate) segments: u64,
    pub(crate) pictures: u64,
    pub(crate) video_bytes: u64,
    pub(crate) audio_frames: u64,
}

/// What the encoding thread works with.
pub(crate) struct Encoding<'a> {
    pub(crate) wanted: Wanted,
    pub(crate) frame_rate: [u32; 2],
    pub(crate) gop: u32,
    /// The pictures' colour, as the container describes it.
    pub(crate) colour: Option<([u8; 3], bool)>,
    /// The pixels' shape, width to height, unless square or unsaid.
    pub(crate) aspect: Option<[u16; 2]>,
    /// The last segment's number, which the run must reach: a host waits for every segment of
    /// a list it gave; none for a whole file.
    pub(crate) last: Option<usize>,
    /// Where the source is noted as cut short, before its pictures end: the last segment isn't
    /// reached then.
    pub(crate) cut: Option<&'a Cut>,
    /// Where the segments go.
    pub(crate) output: Box<dyn Output + 'a>,
    pub(crate) audio: Option<Queue>,
    /// With `--encoder auto` and the stream decoded on the processor, the encoder settled
    /// before decoding started ([`after_processor`]); none otherwise.
    pub(crate) settled: Option<Placement>,
    /// The size and bit depth the pictures should have, by the options and the file.
    pub(crate) expected: ([u32; 2], u8),
}

/// Encodes the pictures `receive` brings, giving their buffers back on `back`, into `encoding`'s
/// segments, `described` in H.265's; with `--encoder auto`, on the GPU `decoded_on` says decoded.
pub(crate) fn run(
    (encoding, described): (Encoding<'_>, super::Described),
    (receive, decoded_on): (&Receiver<Fed>, &Receiver<DecodedOn>),
    back: &Sender<Vec<u8>>,
) -> Result<Encoded, Failure> {
    let early = early::opened(&encoding);
    let first = take(receive)?
        .ok_or_else(|| Failure::new(5, "no picture falls in the segments asked for"))?;
    let shape = encoding.shape((first.size, first.depth));
    if let Some((_, mut encoder)) = early.filter(|(opened, _)| *opened == shape) {
        return encode_all(encoder.as_mut(), (first, &shape), encoding, receive, back);
    }
    let placements = placements(&encoding, decoded_on);
    if matches!(placements.as_deref(), Ok([Placement::Processor])) {
        return processor::encode_all((first, (&shape, described)), encoding, receive, back);
    }
    let tried = placements.as_deref().unwrap_or_default().to_vec();
    let mut gpu: Option<Gpu> = None;
    let (wanted, lent) = (encoding.wanted, first.lent.as_ref());
    let opened = placements.and_then(|p| encoders::open(&mut gpu, &wanted, (&shape, lent), &p));
    let mut encoder = match opened {
        Ok(encoder) => encoder,
        // No GPU here has an encoder, or only the one that decoded, whose refuses the settings.
        Err(f)
            if f.code == 4
                && encoding.settled.is_none()
                && processor::stands_in(&wanted, &shape)
                && !placement::elsewhere(&tried, &listed(&wanted, shape.depth).2) =>
        {
            processor::check(&wanted, &shape)?;
            return processor::encode_all((first, (&shape, described)), encoding, receive, back);
        }
        Err(f) => return Err(f),
    };
    encode_all(encoder.as_mut(), (first, &shape), encoding, receive, back)
}

/// The encoders to try: the one settled before decoding, the one named, or with `--encoder auto`
/// those of the GPU `decoded_on` says decoded.
fn placements(
    encoding: &Encoding<'_>,
    decoded_on: &Receiver<DecodedOn>,
) -> Result<Vec<Placement>, Failure> {
    Ok(match (encoding.settled, encoding.wanted.choice) {
        (Some(settled), _) => vec![settled],
        (None, Choice::Auto) => {
            let on = decoded_on
                .recv()
                .map_err(|_| Failure::new(5, "decoding stopped before the end of the stream"))?;
            let limits = Limits::default();
            let vulkan: Vec<Seen> = pieria_gpu::capabilities(&limits)
                .devices
                .into_iter()
                .map(|d| Seen {
                    name: d.name,
                    pci_bus: d.pci_bus,
                })
                .collect();
            let nodes = nodes();
            placement::placements(&encoding.wanted, &on, &vulkan, &nodes)?
        }
        (None, _) => placement::placements(&encoding.wanted, &DecodedOn::default(), &[], &[])?,
    })
}

/// With `--encoder auto`, the encoder for a stream to be decoded on the processor, settled
/// before decoding starts (`placement`'s rules): the first GPU that lists encoding of the codec
/// at `shape`'s depth, or the one `--device` numbers, whose encoder opens for `shape`; none is
/// status 4. Vulkan Video encodes H.264 at 8 bits here, and VA-API H.264 (its High profile) and
/// H.265 (Main and Main 10), as [`encoders::open`] opens them. Where no GPU takes it, what the
/// processor encodes goes there ([`processor::stands_in`]).
pub(crate) fn after_processor(wanted: &Wanted, shape: &Shape) -> Result<Placement, Failure> {
    let (vulkan, nodes, encodes) = listed(wanted, shape.depth);
    let mut gpu: Option<Gpu> = None;
    let taken = placement::after_processor(wanted.device, &vulkan, &nodes, &encodes).and_then(
        |candidates| {
            placement::first_taken(&candidates, &mut |p| {
                encoders::open(&mut gpu, wanted, (shape, None), &[p]).map(|_| ())
            })
        },
    );
    match taken {
        Err(f) if f.code == 4 && processor::stands_in(wanted, shape) => {
            processor::check(wanted, shape).map(|()| Placement::Processor)
        }
        taken => taken,
    }
}

/// Vulkan's devices, the render nodes, and which of them list encoding of the codec `wanted` at
/// `depth` bits.
fn listed(wanted: &Wanted, depth: u8) -> (Vec<Seen>, Vec<Seen>, Encodes) {
    let devices = pieria_gpu::capabilities(&Limits::default()).devices;
    let operation = (wanted.codec == VideoCodec::H264 && depth == 8).then_some("encode-h264");
    let vulkan_encodes = devices.iter().map(|d| {
        let listed = |op| {
            d.video
                .iter()
                .any(|o| o.operation == op && o.extension && !o.profiles.is_empty())
        };
        d.kind != "cpu" && operation.is_some_and(listed)
    });
    let encodes_vulkan = vulkan_encodes.collect();
    let vulkan: Vec<Seen> = devices
        .into_iter()
        .map(|d| Seen {
            name: d.name,
            pci_bus: d.pci_bus,
        })
        .collect();
    let nodes = nodes();
    let encodes = Encodes {
        vulkan: encodes_vulkan,
        nodes: nodes_encoding(wanted.codec, depth, &nodes),
    };
    (vulkan, nodes, encodes)
}

/// The render nodes, in VA-API's numbering.
fn nodes() -> Vec<Seen> {
    let nodes = pieria_vaapi::render_nodes().into_iter();
    nodes
        .map(|n| Seen {
            name: n.name,
            pci_bus: n.pci_bus,
        })
        .collect()
}

/// The Vulkan device to process pictures decoded on the processor on ([`placement::processing`]),
/// by its number in `pieria gpu`'s order: beside the encoder `settled` before decoding, or else
/// the one `wanted` names.
pub(crate) fn processed_beside(
    settled: Option<Placement>,
    wanted: &Wanted,
) -> Result<usize, Failure> {
    let named = || placement::placements(wanted, &DecodedOn::default(), &[], &[]);
    let encoder = match settled {
        Some(p) => p,
        None => (named()?.into_iter().next())
            .ok_or_else(|| Failure::new(4, placement::NO_GPU_ENCODER))?,
    };
    let devices = pieria_gpu::capabilities(&Limits::default()).devices;
    let vulkan: Vec<Shader> = devices
        .into_iter()
        .map(|d| Shader {
            nvidia: d.vendor_id == NVIDIA,
            gpu: d.kind != "cpu",
            seen: Seen {
                name: d.name,
                pci_bus: d.pci_bus,
            },
        })
        .collect();
    placement::processing(encoder, &vulkan, &nodes())
}

/// Whether each of `nodes` has a VA-API driver that started and lists encoding of `codec` at
/// `depth`, for the profile the encoder asks for.
fn nodes_encoding(codec: VideoCodec, depth: u8, nodes: &[Seen]) -> Vec<bool> {
    let profile = match (codec, depth) {
        (VideoCodec::H264, 8) => "h264-high",
        (VideoCodec::H265, 8) => "hevc-main",
        (VideoCodec::H265, 10) => "hevc-main-10",
        _ => return vec![false; nodes.len()],
    };
    let drivers = match nodes.is_empty() {
        true => Vec::new(),
        false => pieria_vaapi::capabilities().devices,
    };
    nodes
        .iter()
        .map(|n| {
            drivers.iter().any(|d| {
                d.node == n.name
                    && d.status == pieria_vaapi::DeviceStatus::Available
                    && d.profiles.iter().any(|p| {
                        p.profile == profile
                            && p.entrypoints.iter().any(|e| e.starts_with("encode"))
                    })
            })
        })
        .collect()
}

/// Encodes `first` and the pictures after it with `encoder`, opened for `shape`.
fn encode_all(
    encoder: &mut dyn VideoEncoder,
    (first, shape): (Decoded, &Shape),
    encoding: Encoding<'_>,
    receive: &Receiver<Fed>,
    back: &Sender<Vec<u8>>,
) -> Result<Encoded, Failure> {
    let by = (encoder.api(), encoder.device());
    let writing = Writing::new(encoding, by, (shape, 0));
    written(writing, first.ns, |last, parts| {
        encode_parts(encoder, (first, shape), last, (receive, back), parts)
    })
}

/// The last segment's number, where the run must reach one.
#[derive(Clone, Copy)]
struct Last<'a> {
    number: Option<usize>,
    /// Where the source is noted as cut short.
    cut: Option<&'a Cut>,
}

impl Last<'_> {
    /// Whether pictures that ended in segment `number` went as far as they must: to the last
    /// one, or to the end of a source cut short.
    fn reached(self, number: Option<usize>) -> bool {
        self.number.is_none_or(|last| number == Some(last))
            || self.cut.is_some_and(|cut| cut.at().is_some())
    }
}

/// Runs `encode` with a thread beside it that writes the parts it hands on, up to the segment
/// numbered, the audio starting at `first_ns`.
fn written(
    mut writing: Writing<'_>,
    first_ns: i64,
    encode: impl FnOnce(Last<'_>, &SyncSender<Part>) -> Result<(), Failure>,
) -> Result<Encoded, Failure> {
    let (last, cut) = (writing.last, writing.cut);
    thread::scope(|scope| {
        // Nothing waits between the two: one part is written while the next is encoded, so what's
        // held in memory is two parts at most.
        let (parts, written) = mpsc::sync_channel::<Part>(0);
        let writer = thread::Builder::new()
            .spawn_scoped(scope, move || {
                // A later run's audio may take a while to come: the first part is encoded meanwhile.
                writing.start(first_ns)?;
                for part in written {
                    writing.write(part)?;
                }
                Ok(writing)
            })
            .map_err(|_| failure(Error::Thread))?;
        let encoded = encode(Last { number: last, cut }, &parts);
        drop(parts);
        // What was encoded last is written now. A part that couldn't be comes before whatever
        // the encoder met after it.
        let writing = writer.join().map_err(|_| failure(Error::Thread))??;
        encoded?;
        writing.finish()
    })
}

/// Encodes `first` and the pictures after it, handing each part to the thread that writes it, up
/// to segment `last`; ends early where that thread has stopped.
fn encode_parts(
    encoder: &mut dyn VideoEncoder,
    (first, shape): (Decoded, &Shape),
    last: Last<'_>,
    (receive, back): (&Receiver<Fed>, &Sender<Vec<u8>>),
    parts: &SyncSender<Part>,
) -> Result<(), Failure> {
    let mut held = Some(first);
    let mut number = None;
    // Whether the last part encoded ended its segment.
    let mut ended = true;
    while let Some(first) = held.take() {
        if ended && number.is_some_and(|n: usize| first.segment != n + 1) {
            return Err(missing());
        }
        let n = first.segment;
        number = Some(n);
        let done = part(encoder, first, receive, back, shape)?;
        held = done.next;
        ended = done.ends;
        let part = Part {
            segment: n,
            bytes: done.bytes,
            times: done.times,
            next_ns: held.as_ref().map(|p| p.ns),
            ends: ended,
        };
        if parts.send(part).is_err() {
            return Ok(());
        }
    }
    if !last.reached(number) {
        return Err(missing());
    }
    Ok(())
}

/// One encoder call's part of a segment.
struct Done {
    /// The encoder's output.
    bytes: Vec<u8>,
    /// Each picture's time.
    times: Vec<i64>,
    /// The next picture, if one came: of this segment, or the next one's first.
    next: Option<Decoded>,
    /// Whether the segment ends with this part.
    ends: bool,
}

/// Encodes `first` and the pictures of its segment after it, as many as one encoder call takes
/// ([`Shape::gop`]): a segment longer than that is written a part at a time, each starting with
/// an IDR picture, so what's held in memory is bounded by the call, not the segment.
fn part(
    encoder: &mut dyn VideoEncoder,
    first: Decoded,
    receive: &Receiver<Fed>,
    back: &Sender<Vec<u8>>,
    shape: &Shape,
) -> Result<Done, Failure> {
    let n = first.segment;
    let mut current = Some(first);
    let mut held = None;
    let mut times = Vec::new();
    let mut bytes = Vec::new();
    let mut stopped = false;
    let mut aborted = None;
    {
        let mut next = |room: Room<'_>| {
            let mut p = match current.take() {
                Some(p) => p,
                None => match take(receive) {
                    Ok(Some(p)) => p,
                    Ok(None) => {
                        stopped = true;
                        return Ok(false);
                    }
                    Err(f) => {
                        aborted = Some(f);
                        return Err(std::io::Error::other("decoding stopped"));
                    }
                },
            };
            if p.segment != n {
                held = Some(p);
                stopped = true;
                return Ok(false);
            }
            if p.size != shape.size || p.depth != shape.depth {
                return Err(std::io::Error::other(OTHER_SHAPE));
            }
            give(&mut p, room, &mut aborted)?;
            times.push(p.ns);
            // The decoding side may be gone; then the buffer is simply freed.
            let _ = back.send(p.data);
            Ok(true)
        };
        let encoded = encoder.segment(&mut next, &mut bytes);
        if let Some(f) = aborted.take() {
            return Err(f);
        }
        encoded?;
        if !stopped {
            // The call took all it takes: the next picture says whether the segment goes on.
            let next = take(receive)?;
            let ends = next.as_ref().is_none_or(|p| p.segment != n);
            return Ok(Done {
                bytes,
                times,
                next,
                ends,
            });
        }
    }
    Ok(Done {
        bytes,
        times,
        next: held,
        ends: true,
    })
}

const OTHER_SHAPE: &str = "a picture of another size or depth";

/// A frame's duration at `frame_rate`, in nanoseconds.
fn frame_ns([num, den]: [u32; 2]) -> i64 {
    i64::from(den) * 1_000_000_000 / i64::from(num.max(1))
}

fn missing() -> Failure {
    Failure::new(5, "a segment that no picture falls in")
}

mod early;
mod give;
pub(crate) mod processor;
#[cfg(test)]
mod tests;
mod writing;
