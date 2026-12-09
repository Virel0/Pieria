//! Decoding H.264 and H.265 through Vulkan Video: [`Decoder`] runs a stream front end's steps
//! on a GPU, opening a session on the first device that decodes the stream's format once its
//! first picture comes, and handing on each decoded picture as NV12 or P010 in output order.
//! AV1's profile and capabilities are asked for already ([`av1`]).

mod av1;
mod coding;
mod h264;
mod h265;
mod objects;
mod parameter_sets;
mod probe;
mod profile;
mod record;
mod session;

use std::collections::VecDeque;
use std::marker::PhantomData;
use std::time::{Duration, Instant};

use ash::vk;
use pieria_core::Limits;

use self::objects::{Mapped, Owned};
use self::probe::Candidate;
use self::profile::Profile;
use super::Vulkan;
use crate::decode::{DecodeError, Format, Frame, Stats, Step, Stream, hevc};

/// Where decoded pictures go: called with each in output order.
pub(crate) type Sink<'a> = dyn FnMut(&Frame<'_>) -> std::io::Result<()> + 'a;

/// A stream's front end, which turns its NAL units into the steps a decoder takes.
pub(crate) trait FrontEnd {
    /// The codec's picture to decode.
    type Job: Picture;
    /// A front end at a stream's start.
    fn new(limits: &Limits) -> Self;
    /// Takes the next NAL unit, adding the steps it allows.
    fn push(&mut self, nal: &[u8], steps: &mut Vec<Step<Self::Job>>) -> Result<(), DecodeError>;
    /// Ends the stream, adding the steps left.
    fn finish(&mut self, steps: &mut Vec<Step<Self::Job>>);
    /// What the stream held besides its pictures.
    fn stats(&self) -> Stats;
}

impl FrontEnd for Stream {
    type Job = crate::decode::Job;
    fn new(limits: &Limits) -> Self {
        Stream::new(limits)
    }
    fn push(&mut self, nal: &[u8], steps: &mut Vec<Step>) -> Result<(), DecodeError> {
        Stream::push(self, nal, steps)
    }
    fn finish(&mut self, steps: &mut Vec<Step>) {
        Stream::finish(self, steps);
    }
    fn stats(&self) -> Stats {
        Stream::stats(self)
    }
}

impl FrontEnd for hevc::Stream {
    type Job = hevc::Job;
    fn new(limits: &Limits) -> Self {
        hevc::Stream::new(limits)
    }
    fn push(&mut self, nal: &[u8], steps: &mut Vec<hevc::HevcStep>) -> Result<(), DecodeError> {
        hevc::Stream::push(self, nal, steps)
    }
    fn finish(&mut self, steps: &mut Vec<hevc::HevcStep>) {
        hevc::Stream::finish(self, steps);
    }
    fn stats(&self) -> Stats {
        hevc::Stream::stats(self)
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
    /// The picture's width and height, after cropping.
    size: [u32; 2],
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
                        self.session = Some(open(self.vulkan, self.device, job.format())?);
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
                Step::Output { slot, order } => {
                    if let Some(session) = self.session.as_mut() {
                        session.output(slot, order, sink)?;
                    }
                }
            }
        }
        match self.session.as_mut() {
            Some(session) => session.hand_on(sink, end),
            None => Ok(()),
        }
    }
}

impl Session {
    fn new(vulkan: &Vulkan, candidate: Candidate, format: Format) -> Result<Self, DecodeError> {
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
        };
        session.create_session(&candidate.std_header)?;
        session.create_pictures()?;
        session.create_commands()?;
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

/// Opens a session for `format` on the device numbered `device`, or on the first that decodes
/// it.
fn open(vulkan: &Vulkan, device: Option<usize>, format: &Format) -> Result<Session, DecodeError> {
    let count = vulkan.devices.len();
    let devices: Vec<usize> = match device {
        Some(index) if index < count => vec![index],
        Some(_) => {
            return Err(DecodeError::Unsupported(
                "there's no device of that number".to_owned(),
            ));
        }
        None => (0..count).collect(),
    };
    // The reason given is the first from a device that decodes the codec at all, as it says
    // what stands in the way; failing that, the last device's.
    let mut why = DecodeError::Unsupported("Vulkan lists no device".to_owned());
    let mut specific = false;
    for index in devices {
        match probe::candidate(vulkan, index, format) {
            Ok(candidate) => return Session::new(vulkan, candidate, *format),
            Err(e @ DecodeError::Unsupported(_)) if !specific => {
                specific = probe::decodes(vulkan, index, Profile::of(format));
                why = e;
            }
            Err(DecodeError::Unsupported(_)) => {}
            Err(e) => return Err(e),
        }
    }
    Err(why)
}

/// Creates the logical device: one decode queue and one copy queue, the video extensions,
/// synchronization2 and timeline semaphores (core in Vulkan 1.3 and 1.2, which the candidate's
/// device is).
fn create_device(
    vulkan: &Vulkan,
    candidate: &Candidate,
) -> Result<(ash::Device, Queues), DecodeError> {
    let (decode_family, copy_family) = candidate.families;
    let priority = [1.0f32];
    let mut queue_infos = vec![
        vk::DeviceQueueCreateInfo::default()
            .queue_family_index(decode_family)
            .queue_priorities(&priority),
    ];
    if copy_family != decode_family {
        queue_infos.push(
            vk::DeviceQueueCreateInfo::default()
                .queue_family_index(copy_family)
                .queue_priorities(&priority),
        );
    }
    let extensions = candidate.profile.extensions().map(std::ffi::CStr::as_ptr);
    let mut vulkan_12 = vk::PhysicalDeviceVulkan12Features::default().timeline_semaphore(true);
    let mut vulkan_13 = vk::PhysicalDeviceVulkan13Features::default().synchronization2(true);
    let info = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_infos)
        .enabled_extension_names(&extensions)
        .push_next(&mut vulkan_12)
        .push_next(&mut vulkan_13);
    // SAFETY: the physical device belongs to this instance and is Vulkan 1.3, so
    // VkPhysicalDeviceVulkan12Features and 13Features may be chained, and it reported both
    // features enabled (timelineSemaphore, synchronization2). Each queue family index is one it
    // listed with at least one queue, each named once with one queue
    // (VUID-VkDeviceCreateInfo-queueFamilyIndex-02802). Every extension is one it lists, and
    // VK_KHR_video_decode_queue's and the codec's decode extension's dependencies
    // (video_queue, synchronization2) are enabled.
    let device = unsafe {
        vulkan
            .instance
            .create_device(candidate.handle, &info, None)
            .map_err(|e| DecodeError::Vulkan("vkCreateDevice", e.as_raw()))?
    };
    if let Err(e) = probe::device_functions(vulkan, &device) {
        // SAFETY: nothing was created from the device yet.
        unsafe { device.destroy_device(None) };
        return Err(e);
    }
    // SAFETY: each family was created with one queue, so queue 0 of it exists
    // (VUID-vkGetDeviceQueue-queueIndex-00385).
    let (decode, copy) = unsafe {
        (
            device.get_device_queue(decode_family, 0),
            device.get_device_queue(copy_family, 0),
        )
    };
    Ok((
        device,
        Queues {
            decode_family,
            decode,
            copy_family,
            copy,
        },
    ))
}

#[cfg(test)]
mod tests;
