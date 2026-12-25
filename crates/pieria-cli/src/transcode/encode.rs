//! `pieria transcode`'s encoding thread: pictures from the decoder, a segment at a time, through
//! a [`VideoEncoder`], each segment's pictures written with the audio frames shown before the
//! next segment's first picture.
//!
//! A segment is one call of the encoder (more where it holds more pictures than one call
//! takes), so it starts with an IDR picture. The encoder opens on the first picture, whose
//! size and bit depth it takes.

use std::sync::mpsc::{Receiver, Sender};

use pieria_core::Limits;
use pieria_gpu::Gpu;
use pieria_vaapi::Picture;

use super::audio::Queue;
use super::encoders::{self, Choice, Room, Shape, VideoCodec, VideoEncoder, Wanted};
use super::hls::{Picture as Shown, Segment, VideoSetup};
use super::output::Output;
use super::placement::{self, DecodedOn, Encodes, Placement, Seen, Shader};
use super::units::{self, ParameterSets};
use crate::gpu_decode::hosted::NVIDIA;
use crate::{Failure, failure};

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
    let mut held = Some(first);
    let mut number = None;
    // Whether the last part written ended its segment.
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
        let next_ns = held.as_ref().map(|p| p.ns);
        writing.write(n, done.bytes, done.times, (next_ns, ended))?;
    }
    if writing.last.is_some_and(|last| number != Some(last)) {
        return Err(missing());
    }
    writing.finish()
}

/// The segments being written, and what's been written so far.
struct Writing<'a> {
    output: Box<dyn Output + 'a>,
    audio: Option<Queue>,
    codec: encoders::VideoCodec,
    last: Option<usize>,
    frame_ns: i64,
    sets: ParameterSets,
    done: Encoded,
}

impl<'a> Writing<'a> {
    /// Sets the segments up for `encoder`'s pictures of `shape`, waiting for the audio's setup.
    fn start(
        encoding: Encoding<'a>,
        encoder: &dyn VideoEncoder,
        shape: &Shape,
    ) -> Result<Self, Failure> {
        let Encoding {
            wanted,
            frame_rate,
            colour,
            last,
            mut output,
            mut audio,
            ..
        } = encoding;
        let audio_setup = audio.as_mut().map(Queue::setup).transpose()?;
        let video = VideoSetup {
            codec: wanted.codec,
            size: shape.size,
            colour,
            aspect: shape.aspect,
        };
        output.set_streams(video, audio_setup);
        Ok(Self {
            output,
            audio,
            codec: wanted.codec,
            last,
            frame_ns: frame_ns(frame_rate),
            sets: ParameterSets::default(),
            done: Encoded {
                api: encoder.api(),
                device: encoder.device(),
                size: shape.size,
                depth: shape.depth,
                ..Encoded::default()
            },
        })
    }

    /// Writes a part of segment `n`: the encoder's output `bytes`, its pictures shown at
    /// `times`, with the audio shown before `next_ns`, the next picture's time (or all that's
    /// left, without one); `ends` when the segment ends with it.
    fn write(
        &mut self,
        n: usize,
        bytes: Vec<u8>,
        times: Vec<i64>,
        (next_ns, ends): (Option<i64>, bool),
    ) -> Result<(), Failure> {
        let samples = units::samples(self.codec, &bytes, &mut self.sets).map_err(failure)?;
        // The samples are copies: a segment isn't held in memory twice while it's written.
        drop(bytes);
        if samples.len() != times.len() {
            return Err(Failure::new(
                5,
                "the encoder put out other pictures than it took",
            ));
        }
        let frames = match &mut self.audio {
            Some(queue) => queue.until(next_ns)?,
            None => Vec::new(),
        };
        let pictures: Vec<Shown> = times
            .into_iter()
            .zip(samples)
            .map(|(ns, sample)| Shown { ns, sample })
            .collect();
        let last_ns = pictures.last().map_or(0, |p| p.ns);
        let segment = Segment {
            number: n,
            pictures: &pictures,
            end_ns: next_ns.unwrap_or(last_ns.saturating_add(self.frame_ns)),
            audio: &frames,
            ends,
        };
        self.output.write(&segment, &self.sets)?;
        let done = &mut self.done;
        done.segments += u64::from(ends);
        done.pictures += pictures.len() as u64;
        done.video_bytes += pictures
            .iter()
            .map(|p| p.sample.data.len() as u64)
            .sum::<u64>();
        done.audio_frames += frames.len() as u64;
        Ok(())
    }

    fn finish(self) -> Result<Encoded, Failure> {
        self.output.finish()?;
        Ok(self.done)
    }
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
            give(&mut p, room)?;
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

/// Puts `p` in `room`: a picture lent goes on as it is where the encoder takes such, and
/// elsewhere is read into host memory first.
fn give(p: &mut Decoded, room: Room<'_>) -> std::io::Result<()> {
    if let Some(mut picture) = p.lent.take() {
        if let Room::Lent(_, to) = room {
            *to = Some(picture);
            return Ok(());
        }
        (picture.read(&Limits::default(), &mut p.data))
            .map_err(|e| std::io::Error::other(e.to_string()))?;
    }
    let bytes = match &room {
        Room::Fixed(picture) => picture.len(),
        Room::Buffer(picture) | Room::Lent(picture, _) => picture.len(),
    };
    if p.data.len() != bytes {
        return Err(std::io::Error::other(OTHER_SHAPE));
    }
    match room {
        Room::Fixed(picture) => picture.copy_from_slice(&p.data),
        Room::Buffer(picture) | Room::Lent(picture, _) => std::mem::swap(picture, &mut p.data),
    }
    Ok(())
}

/// A frame's duration at `frame_rate`, in nanoseconds.
fn frame_ns([num, den]: [u32; 2]) -> i64 {
    i64::from(den) * 1_000_000_000 / i64::from(num.max(1))
}

fn missing() -> Failure {
    Failure::new(5, "a segment that no picture falls in")
}

#[cfg(test)]
mod tests;
