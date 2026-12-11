//! Decoding H.264, H.265 and AV1 through Vulkan Video: [`Decoder`] runs a stream front end's
//! steps on a GPU, opening a session on the first device that decodes the stream's format once
//! its first picture comes, and handing on each decoded picture as NV12 or P010 in output order.

mod av1;
mod coding;
#[cfg(feature = "dolby-vision-5")]
mod dovi;
mod h264;
mod h265;
mod objects;
mod opening;
mod parameter_sets;
mod probe;
mod process;
mod profile;
mod record;
mod session;
mod status;

use std::collections::VecDeque;
use std::marker::PhantomData;
use std::time::{Duration, Instant};

use ash::vk;
use pieria_core::Limits;

use self::objects::{Mapped, Owned};
#[cfg(test)]
use self::opening::open;
use self::opening::{create_device, open_for};
use self::probe::Candidate;
use self::profile::Profile;
use super::Vulkan;
use crate::decode::{DecodeError, Format, Frame, Stats, Step};
use crate::picture::burn::Overlays;
use crate::picture::{Process, Tiling};

/// Where decoded pictures go: called with each in output order.
pub(crate) type Sink<'a> = dyn FnMut(&Frame<'_>) -> std::io::Result<()> + 'a;

/// A stream's front end, which turns its NAL units (AV1's temporal units) into the steps a
/// decoder takes.
pub(crate) trait FrontEnd {
    /// The codec's picture to decode.
    type Job: Picture;
    /// A front end at a stream's start.
    fn new(limits: &Limits) -> Self;
    /// Takes the next NAL unit or temporal unit, adding the steps it allows.
    fn push(&mut self, nal: &[u8], steps: &mut Vec<Step<Self::Job>>) -> Result<(), DecodeError>;
    /// Ends the stream, adding the steps left.
    fn finish(&mut self, steps: &mut Vec<Step<Self::Job>>);
    /// What the stream held besides its pictures.
    fn stats(&self) -> Stats;
    /// Tags the units pushed from now on.
    fn set_tag(&mut self, tag: Option<u64>);
    /// Keeps the tags of pictures that won't be put out from now on if `keep`, and takes those
    /// kept since the last call; H.265 alone reports them, for Dolby Vision profile 5's RPUs.
    #[cfg(feature = "dolby-vision-5")]
    fn take_unshown(&mut self, _keep: bool) -> Vec<Option<u64>> {
        Vec::new()
    }
}

/// A picture to decode as a session takes it, whatever its codec.
pub(crate) trait Picture {
    /// Its sequence's sizes.
    fn format(&self) -> &Format;
    /// The slot it decodes into.
    fn slot(&self) -> u8;
    /// Its slices, each after a start code.
    fn bitstream(&self) -> &[u8];
    /// Checks what it names against the session (slots, references, slice offsets) before
    /// anything of it reaches the driver.
    fn check(&self, session: &Session) -> Result<(), DecodeError>;
    /// Makes the session parameters hold the parameter sets it is decoded under.
    fn hold_parameter_sets(&self, session: &mut Session) -> Result<(), DecodeError>;
    /// The structures that decode it from `range` bytes of `source`.
    fn recorded(&self, session: &Session, source: vk::Buffer, range: u64) -> coding::Recorded;
}

/// Bitstream buffers, so the next pictures are written while earlier ones decode.
const BITSTREAMS: usize = 4;
/// Buffers decoded pictures are copied out into, so copies run ahead of handing them on.
const READBACKS: usize = 6;
/// Command buffers per queue; each is reused once the GPU is done with it.
const COMMANDS: usize = 8;

/// The queues a decoder uses: one that decodes and one that copies pictures out (the same
/// queue where the device has no other that suits).
#[derive(Clone, Copy)]
struct Queues {
    decode_family: u32,
    decode: vk::Queue,
    copy_family: u32,
    copy: vk::Queue,
}

/// A command buffer, and the count of the timeline semaphore at which its last submission ends.
#[derive(Clone, Copy)]
struct Commands {
    buffer: vk::CommandBuffer,
    done_at: u64,
}

/// A buffer the next pictures' slices are written into.
struct Bitstream {
    mapped: Mapped,
    memory: vk::DeviceMemory,
    done_at: u64,
}

/// A decoded picture being copied out, waiting to be handed on.
#[derive(Clone, Copy)]
struct Pending {
    readback: usize,
    done_at: u64,
    order: i32,
    /// The picture's width and height, after cropping (and processing).
    size: [u32; 2],
    /// Bytes per sample: 1 for NV12, 2 for P010.
    bytes: u64,
    /// The first of its two timestamp queries, where the picture shader's time is measured.
    query: Option<u32>,
}

/// A decoder on one device, with its own logical device, session, parameters and pictures.
pub(crate) struct Session {
    device: ash::Device,
    video: ash::khr::video_queue::Device,
    decode: ash::khr::video_decode_queue::Device,
    /// What was created, in order; destroyed in reverse.
    owned: Vec<Owned>,
    queues: Queues,
    memory: vk::PhysicalDeviceMemoryProperties,
    profile: Profile,
    format: Format,
    caps: probe::DecodeCaps,
    name: String,
    session: vk::VideoSessionKHR,
    parameters: session::Parameters,
    /// The DPB's pictures, a layer per slot, and with `DPB_AND_OUTPUT_DISTINCT` the pictures
    /// decoded into, likewise.
    dpb: vk::Image,
    dpb_views: Vec<vk::ImageView>,
    output: Option<(vk::Image, Vec<vk::ImageView>)>,
    /// The format of the picture last decoded into each slot, for its crop.
    slot_formats: Vec<Format>,
    bitstreams: Vec<Bitstream>,
    next_bitstream: usize,
    readbacks: Vec<Mapped>,
    pending: VecDeque<Pending>,
    next_readback: usize,
    decode_commands: Vec<Commands>,
    /// The structures each decode command buffer's last decode names (see [`coding`]).
    recorded: Vec<Option<coding::Recorded>>,
    copy_commands: Vec<Commands>,
    next_decode: usize,
    next_copy: usize,
    /// A timeline semaphore every submission waits on and signals, one count further.
    timeline: vk::Semaphore,
    submitted: u64,
    /// Whether the session was reset and its pictures put in their layouts, by the first decode.
    started: bool,
    /// Where decodes report their status, for AV1 where the decode family answers
    /// ([`status`]).
    status: Option<vk::QueryPool>,
    /// The decodes whose status is still to be read: the count at which each is done, and its
    /// command buffer (and query).
    unchecked: VecDeque<(u64, usize)>,
    /// The picture shader pictures go through on their way out, if any.
    processing: Option<process::Processing>,
}

/// A decoder: a stream's front end, and the session its first picture opened.
pub(crate) struct Decoder<'v, F: FrontEnd> {
    vulkan: &'v Vulkan,
    device: Option<usize>,
    stream: F,
    steps: Vec<Step<F::Job>>,
    session: Option<Session>,
    /// How long opening the session took.
    setup: Duration,
    /// Whether a failure left the session in a state not worth going on from.
    broken: bool,
    /// What the picture shader does to pictures on their way out, if anything.
    process: Option<Process>,
    /// Where the bitmaps burned into each picture come from.
    overlays: Option<Box<dyn Overlays + 'v>>,
    /// Where each picture's Dolby Vision RPU comes from.
    #[cfg(feature = "dolby-vision-5")]
    reshaping: Option<Box<dyn crate::picture::dovi::Reshaping + 'v>>,
    _instance: PhantomData<&'v Vulkan>,
}

impl<'v, F: FrontEnd> Decoder<'v, F> {
    /// A decoder that will open its session on the device numbered `device`, or on the first
    /// that decodes the stream.
    pub(crate) fn new(vulkan: &'v Vulkan, device: Option<usize>, limits: &Limits) -> Self {
        Self {
            vulkan,
            device,
            stream: F::new(limits),
            steps: Vec::new(),
            session: None,
            setup: Duration::ZERO,
            broken: false,
            process: None,
            overlays: None,
            #[cfg(feature = "dolby-vision-5")]
            reshaping: None,
            _instance: PhantomData,
        }
    }

    /// The device's name, once a session is open.
    pub(crate) fn name(&self) -> Option<&str> {
        self.session.as_ref().map(|s| s.name.as_str())
    }

    /// The format the session was opened for, once it is.
    pub(crate) fn format(&self) -> Option<Format> {
        self.session.as_ref().map(|s| s.format)
    }

    /// What the stream held besides its pictures.
    pub(crate) fn stats(&self) -> Stats {
        self.stream.stats()
    }

    /// How long opening the session took: the device, the session and its pictures.
    pub(crate) fn setup_time(&self) -> Duration {
        self.setup
    }

    /// Has pictures go through the picture shader as `process` says on their way out, or not
    /// with `None`. A session opened without one can't take one later: it must be given before
    /// the first picture. It may change afterwards, but not to one whose pictures are larger
    /// than the session's readback buffers, sized for the first, hold.
    pub(crate) fn set_process(&mut self, process: Option<Process>) -> Result<(), DecodeError> {
        if let Some(session) = self.session.as_mut() {
            match (session.processing.is_some(), process) {
                (true, Some(p)) if !session.takes(&p) => {
                    return Err(DecodeError::Unsupported(
                        "processing that puts out larger pictures than the session's buffers \
                         hold can't be given once pictures are decoded: give the largest first"
                            .to_owned(),
                    ));
                }
                (true, Some(p)) => {
                    if let Some(processing) = session.processing.as_mut() {
                        processing.process = p;
                    }
                }
                (false, None) => {}
                _ => {
                    return Err(DecodeError::Unsupported(
                        "processing can't be turned on or off once pictures are decoded".to_owned(),
                    ));
                }
            }
        }
        self.process = process;
        Ok(())
    }

    /// Has `overlays` give the bitmaps burned into each picture put out, where the processing
    /// asks for burning in ([`Process::burn_in`]); `None` gives none.
    pub(crate) fn set_overlays(&mut self, overlays: Option<Box<dyn Overlays + 'v>>) {
        self.overlays = overlays;
    }

    /// Tags the units pushed from now on with `tag`, which the bitmaps of the pictures they
    /// bring are asked for with ([`Overlays::tagged_bitmaps`]).
    pub(crate) fn set_tag(&mut self, tag: Option<u64>) {
        self.stream.set_tag(tag);
    }

    /// The GPU time spent in the picture shader so far, where the copy queue writes
    /// timestamps.
    pub(crate) fn shader_time(&self) -> Option<Duration> {
        self.session
            .as_ref()
            .and_then(|s| s.processing.as_ref())
            .and_then(process::Processing::shader_time)
    }

    /// Takes the stream's next NAL unit and does what it allows, handing decoded pictures to
    /// `sink` as they come.
    pub(crate) fn push(&mut self, nal: &[u8], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        self.guarded(|d| {
            d.stream.push(nal, &mut d.steps)?;
            d.run(sink, false)
        })
    }

    /// Ends the stream: decodes what's left and hands on every picture still waiting.
    pub(crate) fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        self.guarded(|d| {
            d.stream.finish(&mut d.steps);
            d.run(sink, true)
        })
    }

    /// Runs `f`, refusing to after a failure, and leaving the GPU idle after one.
    fn guarded(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<(), DecodeError>,
    ) -> Result<(), DecodeError> {
        if self.broken {
            return Err(DecodeError::Unsupported(
                "the decoder failed earlier".to_owned(),
            ));
        }
        let result = f(self);
        if result.is_err() {
            self.broken = true;
            if let Some(session) = &self.session {
                session.idle();
            }
        }
        result
    }

    /// Takes the steps the stream gave, then hands on the pictures copied out: all of them at
    /// the end, else those already done.
    fn run(&mut self, sink: &mut Sink<'_>, end: bool) -> Result<(), DecodeError> {
        let steps = std::mem::take(&mut self.steps);
        for step in steps {
            match step {
                Step::Decode(job) => {
                    if self.session.is_none() {
                        let started = Instant::now();
                        let format = job.format();
                        let session = open_for(self.vulkan, self.device, format, self.process)?;
                        self.session = Some(session);
                        self.setup = started.elapsed();
                    }
                    if let Some(session) = self.session.as_mut() {
                        session.decode(&*job, sink)?;
                    }
                }
                Step::Conceal { from, to } => {
                    if let Some(session) = self.session.as_mut() {
                        session.conceal(from, to)?;
                    }
                }
                Step::Output { slot, order, tag } => {
                    #[cfg(feature = "dolby-vision-5")]
                    self.reshape(tag)?;
                    if let Some(session) = self.session.as_mut() {
                        let overlays = self.overlays.as_deref_mut().map(|o| o as _);
                        session.output(slot, (order, tag), sink, overlays)?;
                    }
                }
            }
        }
        #[cfg(feature = "dolby-vision-5")]
        self.forget_unshown();
        match self.session.as_mut() {
            Some(session) => session.hand_on(sink, end),
            None => Ok(()),
        }
    }
}

impl Session {
    fn new(
        vulkan: &Vulkan,
        candidate: Candidate,
        format: Format,
        process: Option<Process>,
    ) -> Result<Self, DecodeError> {
        let timing = process.map(|_| {
            let bits = process::timestamp_bits(vulkan, candidate.handle, candidate.families.1);
            let period = vulkan
                .devices
                .iter()
                .find(|d| d.handle == candidate.handle)
                .map_or(0.0, |d| d.properties.limits.timestamp_period);
            (bits, period)
        });
        let (max_range, vendor) = vulkan
            .devices
            .iter()
            .find(|d| d.handle == candidate.handle)
            .map_or((0, 0), |d| {
                let range = u64::from(d.properties.limits.max_storage_buffer_range);
                (range, d.properties.vendor_id)
            });
        let (device, queues) = create_device(vulkan, &candidate)?;
        let video = ash::khr::video_queue::Device::new(&vulkan.instance, &device);
        let decode = ash::khr::video_decode_queue::Device::new(&vulkan.instance, &device);
        // From here the device is owned by `session`, whose Drop frees it on any return.
        let mut session = Session {
            device,
            video,
            decode,
            owned: Vec::new(),
            queues,
            memory: candidate.memory,
            profile: candidate.profile,
            format,
            caps: candidate.caps,
            name: candidate.name,
            session: vk::VideoSessionKHR::null(),
            parameters: session::Parameters::default(),
            dpb: vk::Image::null(),
            dpb_views: Vec::new(),
            output: None,
            slot_formats: vec![format; usize::from(format.slots)],
            bitstreams: Vec::new(),
            next_bitstream: 0,
            readbacks: Vec::new(),
            pending: VecDeque::new(),
            next_readback: 0,
            decode_commands: Vec::new(),
            recorded: (0..COMMANDS).map(|_| None).collect(),
            copy_commands: Vec::new(),
            next_decode: 0,
            next_copy: 0,
            timeline: vk::Semaphore::null(),
            submitted: 0,
            started: false,
            status: None,
            unchecked: VecDeque::new(),
            processing: process.map(|p| {
                let tiling = Tiling::for_vendor(vendor);
                process::Processing::new(p, vulkan.limits, max_range, tiling)
            }),
        };
        session.create_session(&candidate.std_header)?;
        session.create_pictures()?;
        session.create_commands()?;
        if let Some((bits, period)) = timing {
            session.create_timestamps(bits, period)?;
        }
        if candidate.status_queries {
            session.create_status_queries()?;
        }
        Ok(session)
    }

    /// Waits for the GPU to finish everything submitted, after a failure.
    fn idle(&self) {
        // Unbounded: Vulkan has no wait for idle with a time limit. If the GPU never finishes,
        // this waits until the driver gives up and reports the device lost.
        // SAFETY: a valid device; waiting has no other rule. Its failure leaves nothing running
        // either.
        let _ = unsafe { self.device.device_wait_idle() };
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let d = &self.device;
        // Unbounded, as destroying anything below needs the device idle and Vulkan has no wait
        // for idle with a time limit; the instance must outlive every device made from it, so
        // leaving the objects instead would not help.
        // SAFETY: waiting for the device to go idle has no valid-usage rule beyond a valid
        // device, and makes every submission finish, so nothing destroyed below is in use. A
        // failure (a lost device) leaves nothing running either.
        let _ = unsafe { d.device_wait_idle() };
        let video = self.video.fp();
        if let Some(processing) = self.processing.as_mut() {
            // SAFETY: the session's device, idle, so nothing submitted is pending.
            unsafe { processing.destroy(d) };
        }
        if self.parameters.handle != vk::VideoSessionParametersKHR::null() {
            // SAFETY: parameters of this device and session, not in use (the device is idle),
            // destroyed once and before the session (in `owned`). No allocator.
            unsafe {
                (video.destroy_video_session_parameters_khr)(
                    d.handle(),
                    self.parameters.handle,
                    std::ptr::null(),
                );
            }
        }
        for b in &self.bitstreams {
            // SAFETY: a buffer and its memory, made from this device for this session, not in
            // use (the device is idle), each destroyed once.
            unsafe {
                d.destroy_buffer(b.mapped.buffer, None);
                d.free_memory(b.memory, None);
            }
        }
        for owned in self.owned.iter().rev() {
            // SAFETY: each handle was created from this device, is destroyed once, after
            // everything created from it (views before images, parameters before sessions,
            // sessions before their memory, as the list is reversed), and with no allocator, as
            // it was created.
            unsafe { owned.destroy(d, video) };
        }
        // SAFETY: every object created from the device was destroyed above
        // (VUID-vkDestroyDevice-device-05137), and its queues are idle.
        unsafe { d.destroy_device(None) };
    }
}

#[cfg(test)]
mod tests;
