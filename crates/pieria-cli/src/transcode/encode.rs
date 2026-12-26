//! `pieria transcode`'s encoding thread: pictures from the decoder, a segment at a time, through
//! a [`VideoEncoder`], each segment's pictures written with the audio frames shown before the
//! next segment's first picture.
//!
//! A segment is one call of the encoder (more where it holds more pictures than one call
//! takes), so it starts with an IDR picture. The encoder opens on the first picture, whose
//! size and bit depth it takes. The segments are written on a thread of their own
//! ([`writing`]), so that the encoder doesn't stand still meanwhile.

use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::thread;

use pieria_core::{Error, Limits};
use pieria_gpu::Gpu;
use pieria_vaapi::Picture;

use super::audio::Queue;
use super::encoders::{self, Choice, Room, Shape, VideoCodec, VideoEncoder, Wanted};
use super::output::Output;
use super::placement::{self, DecodedOn, Encodes, Placement, Seen, Shader};
use crate::gpu_decode::hosted::NVIDIA;
use crate::{Failure, failure};
use give::give;
use writing::{Part, Writing};

/// A decoded picture on its way to the encoder.
#[derive(Debug)]
pub(crate) struct Decoded {
    /// NV12 or P010, without padding; empty where the picture is `lent`.
    pub(crate) data: Vec<u8>,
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
    /// Where the segments go.
    pub(crate) output: Box<dyn Output + 'a>,
    pub(crate) audio: Option<Queue>,
    /// With `--encoder auto` and the stream decoded on the processor, the encoder settled
    /// before decoding started ([`after_processor`]); none otherwise.
    pub(crate) settled: Option<Placement>,
}

/// Encodes the pictures `receive` brings, giving their buffers back on `back`, into `encoding`'s
/// segments; with `--encoder auto`, on the GPU `decoded_on` says decoded them.
pub(crate) fn run(
    encoding: Encoding<'_>,
    (receive, decoded_on): (&Receiver<Fed>, &Receiver<DecodedOn>),
    back: &Sender<Vec<u8>>,
) -> Result<Encoded, Failure> {
    let first = take(receive)?
        .ok_or_else(|| Failure::new(5, "no picture falls in the segments asked for"))?;
    let shape = Shape {
        size: first.size,
        depth: first.depth,
        frame_rate: encoding.frame_rate,
        gop: encoding.gop,
        aspect: encoding.aspect,
    };
    let placements = match (encoding.settled, encoding.wanted.choice) {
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
    };
    let mut gpu: Option<Gpu> = None;
    let lent = first.lent.as_ref();
    let mut encoder = encoders::open(&mut gpu, &encoding.wanted, (&shape, lent), &placements)?;
    encode_all(encoder.as_mut(), (first, &shape), encoding, receive, back)
}

/// With `--encoder auto`, the encoder for a stream to be decoded on the processor, settled
/// before decoding starts (`placement`'s rules): the first GPU that lists encoding of the codec
/// at `shape`'s depth, or the one `--device` numbers, whose encoder opens for `shape`; none is
/// status 4. Vulkan Video encodes H.264 at 8 bits here, and VA-API H.264 (its High profile) and
/// H.265 (Main and Main 10), as [`encoders::open`] opens them.
pub(crate) fn after_processor(wanted: &Wanted, shape: &Shape) -> Result<Placement, Failure> {
    let limits = Limits::default();
    let devices = pieria_gpu::capabilities(&limits).devices;
    let operation = (wanted.codec == VideoCodec::H264 && shape.depth == 8).then_some("encode-h264");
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
        nodes: nodes_encoding(wanted.codec, shape.depth, &nodes),
    };
    let candidates = placement::after_processor(wanted.device, &vulkan, &nodes, &encodes)?;
    let mut gpu: Option<Gpu> = None;
    placement::first_taken(&candidates, &mut |p| {
        encoders::open(&mut gpu, wanted, (shape, None), &[p]).map(|_| ())
    })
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
    let mut writing = Writing::start(encoding, encoder, shape)?;
    if let Some(queue) = &mut writing.audio {
        queue.start(first.ns)?;
    }
    let last = writing.last;
    thread::scope(|scope| {
        // Nothing waits between the two: one part is written while the next is encoded, so what's
        // held in memory is two parts at most.
        let (parts, written) = mpsc::sync_channel::<Part>(0);
        let writer = thread::Builder::new()
            .spawn_scoped(scope, move || {
                for part in written {
                    writing.write(part)?;
                }
                Ok(writing)
            })
            .map_err(|_| failure(Error::Thread))?;
        let encoded = encode_parts(encoder, (first, shape), last, (receive, back), &parts);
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
    last: Option<usize>,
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
    if last.is_some_and(|last| number != Some(last)) {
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

mod give;
#[cfg(test)]
mod tests;
mod writing;
