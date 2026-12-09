//! Decoding H.264 through Vulkan Video: [`Decoder`] runs a [`Stream`]'s steps on a GPU, opening
//! a session on the first device that decodes the stream's format once its first picture
//! comes, and handing on each decoded picture as NV12 in output order.

mod coding;
mod objects;
mod parameter_sets;
mod probe;
mod record;
mod session;

use std::collections::VecDeque;
use std::marker::PhantomData;
use std::time::{Duration, Instant};

use ash::vk;
use pieria_core::Limits;

use self::objects::{Mapped, Owned};
use self::probe::Candidate;
use super::Vulkan;
use crate::decode::{DecodeError, Format, Frame, Stats, Step, Stream};

/// Where decoded pictures go: called with each in output order.
pub(crate) type Sink<'a> = dyn FnMut(&Frame<'_>) -> std::io::Result<()> + 'a;

/// The H.264 decode profile of a stream: its `profile_idc` and whether its frames may hold
/// fields (decoded with interleaved lines). The same chain of structures is given to every call
/// that names the profile, as Vulkan requires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Profile {
    idc: u32,
    interlaced: bool,
}

impl Profile {
    /// Calls `f` with the profile and a list holding it, valid during the call.
    fn with<R>(
        self,
        f: impl FnOnce(&vk::VideoProfileInfoKHR<'_>, &vk::VideoProfileListInfoKHR<'_>) -> R,
    ) -> R {
        let h264 = vk::VideoDecodeH264ProfileInfoKHR {
            std_profile_idc: self.idc,
            picture_layout: if self.interlaced {
                vk::VideoDecodeH264PictureLayoutFlagsKHR::INTERLACED_INTERLEAVED_LINES
            } else {
                vk::VideoDecodeH264PictureLayoutFlagsKHR::PROGRESSIVE
            },
            ..Default::default()
        };
        let info = vk::VideoProfileInfoKHR {
            p_next: std::ptr::from_ref(&h264).cast(),
            video_codec_operation: vk::VideoCodecOperationFlagsKHR::DECODE_H264,
            chroma_subsampling: vk::VideoChromaSubsamplingFlagsKHR::TYPE_420,
            luma_bit_depth: vk::VideoComponentBitDepthFlagsKHR::TYPE_8,
            chroma_bit_depth: vk::VideoComponentBitDepthFlagsKHR::TYPE_8,
            ..Default::default()
        };
        let list = vk::VideoProfileListInfoKHR::default().profiles(std::slice::from_ref(&info));
        f(&info, &list)
    }

    /// The profile in words, for a refusal.
    fn describe(self) -> String {
        let name = match self.idc {
            66 => "Baseline",
            77 => "Main",
            _ => "High",
        };
        let layout = if self.interlaced { " interlaced" } else { "" };
        format!("H.264 {name}{layout} 4:2:0 8-bit")
    }
}

/// The picture format decoded into and kept as references: NV12's layout.
const NV12: vk::Format = vk::Format::G8_B8R8_2PLANE_420_UNORM;

/// Device extensions a decoder needs.
const EXTENSIONS: [&std::ffi::CStr; 3] = [
    c"VK_KHR_video_queue",
    c"VK_KHR_video_decode_queue",
    c"VK_KHR_video_decode_h264",
];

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
    recorded: Vec<Option<Box<coding::Recorded>>>,
    copy_commands: Vec<Commands>,
    next_decode: usize,
    next_copy: usize,
    /// A timeline semaphore every submission waits on and signals, one count further.
    timeline: vk::Semaphore,
    submitted: u64,
    /// Whether the session was reset and its pictures put in their layouts, by the first decode.
    started: bool,
}

/// An H.264 decoder: a stream's front end, and the session its first picture opened.
pub(crate) struct Decoder<'v> {
    vulkan: &'v Vulkan,
    device: Option<usize>,
    stream: Stream,
    steps: Vec<Step>,
    session: Option<Session>,
    /// How long opening the session took.
    setup: Duration,
    /// Whether a failure left the session in a state not worth going on from.
    broken: bool,
    _instance: PhantomData<&'v Vulkan>,
}

impl<'v> Decoder<'v> {
    /// A decoder that will open its session on the device numbered `device`, or on the first
    /// that decodes the stream.
    pub(crate) fn new(vulkan: &'v Vulkan, device: Option<usize>, limits: &Limits) -> Self {
        Self {
            vulkan,
            device,
            stream: Stream::new(limits),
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
                        self.session = Some(open(self.vulkan, self.device, &job.format)?);
                        self.setup = started.elapsed();
                    }
                    if let Some(session) = self.session.as_mut() {
                        session.decode(&job, sink)?;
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
    // The reason given is the first from a device that decodes H.264 at all, as it says
    // what stands in the way; failing that, the last device's.
    let mut why = DecodeError::Unsupported("Vulkan lists no device".to_owned());
    let mut specific = false;
    for index in devices {
        match probe::candidate(vulkan, index, format) {
            Ok(candidate) => return Session::new(vulkan, candidate, *format),
            Err(e @ DecodeError::Unsupported(_)) if !specific => {
                specific = probe::decodes_h264(vulkan, index);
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
    let extensions = EXTENSIONS.map(std::ffi::CStr::as_ptr);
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
    // VK_KHR_video_decode_queue's and VK_KHR_video_decode_h264's dependencies (video_queue,
    // synchronization2) are enabled.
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
