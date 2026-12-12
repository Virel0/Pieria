//! What a decoder sets up once: the video session bound to the memory the driver asks for, its
//! pictures, the buffers slices go in and pictures come out by, the command buffers and the
//! timeline semaphore; and the session parameters, which follow the stream's parameter sets.

use std::ptr;
use std::sync::Arc;
use std::time::Duration;

use ash::vk;
use pieria_headers::h264::{Pps, Sps};

use super::objects::{BufferUse, Owned};
use super::parameter_sets::StdSets;
use super::{BITSTREAMS, Bitstream, COMMANDS, Commands, READBACKS, Session};
use crate::decode::{DecodeError, Job, PPS_IDS, SPS_IDS};

/// How long Pieria waits for the GPU to finish one submission before deciding it has stopped.
const TIMEOUT: Duration = Duration::from_secs(20);

/// The most memory bindings Pieria reads for a session; drivers ask for a few.
const MAX_BINDINGS: u32 = 64;

/// The most bytes an H.264 macroblock takes, 4:2:0 at 8 bits (3,200 bits, clause A.3.1),
/// rounded up to leave room for slice headers; a picture's bitstream buffers start this large
/// per macroblock and grow for a picture that needs more.
const MACROBLOCK_BYTES: u64 = 400;
/// Room for a picture's headers beyond its macroblocks.
const PICTURE_HEADROOM: u64 = 64 * 1024;

/// The session parameters, and the parameter sets they hold, by ID: H.264's, or H.265's; or
/// AV1's sequence header.
pub(crate) struct Parameters {
    pub(super) handle: vk::VideoSessionParametersKHR,
    sps: Vec<Option<Arc<Sps>>>,
    pps: Vec<Option<Arc<Pps>>>,
    pub(super) hevc: super::h265::HeldSets,
    pub(super) av1: Option<Arc<pieria_headers::av1::SequenceHeader>>,
    updates: u32,
}

impl Default for Parameters {
    fn default() -> Self {
        Self {
            handle: vk::VideoSessionParametersKHR::null(),
            sps: vec![None; SPS_IDS],
            pps: vec![None; PPS_IDS],
            hevc: super::h265::HeldSets::default(),
            av1: None,
            updates: 0,
        }
    }
}

/// Whether a parameter set the session holds is the one a picture needs.
#[derive(PartialEq, Eq)]
pub(super) enum Held {
    Same,
    Missing,
    Changed,
}

pub(super) fn held<T: PartialEq>(kept: Option<&Option<Arc<T>>>, wanted: &Arc<T>) -> Held {
    match kept {
        Some(Some(k)) if Arc::ptr_eq(k, wanted) || **k == **wanted => Held::Same,
        Some(Some(_)) => Held::Changed,
        _ => Held::Missing,
    }
}

pub(super) fn check(result: vk::Result, call: &'static str) -> Result<(), DecodeError> {
    if result == vk::Result::SUCCESS {
        Ok(())
    } else {
        Err(DecodeError::Vulkan(call, result.as_raw()))
    }
}

impl Session {
    /// Waits until the timeline semaphore reaches `value`.
    pub(super) fn wait_for(&self, value: u64) -> Result<(), DecodeError> {
        self.wait_on(self.timeline, value)
    }

    /// Waits until `semaphore`, one of the session's timelines, reaches `value`.
    pub(super) fn wait_on(&self, semaphore: vk::Semaphore, value: u64) -> Result<(), DecodeError> {
        let semaphores = [semaphore];
        let values = [value];
        let info = vk::SemaphoreWaitInfo::default()
            .semaphores(&semaphores)
            .values(&values);
        let timeout = u64::try_from(TIMEOUT.as_nanos()).unwrap_or(u64::MAX);
        // SAFETY: a timeline semaphore of this device, waited for a value no higher than one a
        // submission signals (the caller only asks for values submitted).
        match unsafe { self.device.wait_semaphores(&info, timeout) } {
            Ok(()) => Ok(()),
            Err(vk::Result::TIMEOUT) => Err(DecodeError::Timeout),
            Err(e) => Err(DecodeError::Vulkan("vkWaitSemaphores", e.as_raw())),
        }
    }

    pub(super) fn create_session(
        &mut self,
        std_header: &vk::ExtensionProperties,
    ) -> Result<(), DecodeError> {
        let [width, height] = self.caps.session_extent;
        let create = self.video.fp().create_video_session_khr;
        let device = self.device.handle();
        let family = self.queues.decode_family;
        let (slots, references) = (self.format.slots, self.format.references);
        let mut session = vk::VideoSessionKHR::null();
        let picture_format = self.profile.picture_format();
        let result = self.profile.with(|profile, _| {
            let info = vk::VideoSessionCreateInfoKHR {
                queue_family_index: family,
                p_video_profile: profile,
                picture_format,
                max_coded_extent: vk::Extent2D { width, height },
                reference_picture_format: picture_format,
                max_dpb_slots: u32::from(slots),
                max_active_reference_pictures: u32::from(references),
                p_std_header_version: std_header,
                ..Default::default()
            };
            // SAFETY: the family is the decode family the device was created with, which
            // offers the codec's decoding (VUID-vkCreateVideoSessionKHR-pCreateInfo-04876). The
            // profile is one the driver gave capabilities for, and the probe kept the extent
            // within its smallest and largest, the slots and references within its maxima, the
            // picture format among the formats it offers, and the header named as it named it,
            // at a version no newer (VUID-VkVideoSessionCreateInfoKHR-pStdHeaderVersion-07190).
            // No allocator.
            unsafe { create(device, &info, ptr::null(), &mut session) }
        });
        check(result, "vkCreateVideoSessionKHR")?;
        self.session = session;
        let at = self.owned.len();
        self.own(Owned::Session(session));
        let bound = self.bind_session_memory();
        // Puts the session after its memory in the list, so it's destroyed first. Done on
        // failure too, as the list is what Drop frees.
        if let Some(created) = self.owned.get_mut(at..) {
            created.rotate_left(1);
        }
        bound
    }

    /// Gives the session the memory it asks for, preferring memory on the device.
    fn bind_session_memory(&mut self) -> Result<(), DecodeError> {
        let get = self.video.fp().get_video_session_memory_requirements_khr;
        let (device, session) = (self.device.handle(), self.session);
        let blank = vk::VideoSessionMemoryRequirementsKHR::default();
        let listed = crate::vulkan::two_calls(
            &pieria_core::Limits::default(),
            MAX_BINDINGS,
            blank,
            |count, out| {
                // SAFETY: a session of this device; `count` points to a u32 and `out` is null
                // or points to `*count` structures with their sType set.
                unsafe { get(device, session, count, out) }
            },
        )
        .map_err(|e| super::probe::failure(e, "vkGetVideoSessionMemoryRequirementsKHR"))?;
        if listed.cut {
            return Err(DecodeError::Unsupported(
                "the session asks for too many memory bindings".to_owned(),
            ));
        }
        let mut binds = Vec::with_capacity(listed.items.len());
        for requirement in &listed.items {
            let memory = self.allocate(
                &requirement.memory_requirements,
                vk::MemoryPropertyFlags::empty(),
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
            )?;
            binds.push(vk::BindVideoSessionMemoryInfoKHR {
                memory_bind_index: requirement.memory_bind_index,
                memory,
                memory_offset: 0,
                memory_size: requirement.memory_requirements.size,
                ..Default::default()
            });
        }
        if binds.is_empty() {
            return Ok(());
        }
        let bind = self.video.fp().bind_video_session_memory_khr;
        let count = u32::try_from(binds.len()).unwrap_or(0);
        // SAFETY: each binding is one the driver listed, once, with memory allocated from a
        // type its requirements allow, of exactly the size it asked for, at offset 0; the
        // session's memory isn't bound yet (VUID-vkBindVideoSessionMemoryKHR-videoSession-07195).
        let result = unsafe { bind(device, session, count, binds.as_ptr()) };
        check(result, "vkBindVideoSessionMemoryKHR")
    }

    /// The DPB's pictures, the pictures decoded into where they are distinct, a view of each
    /// layer, and the buffers pictures come out by and slices go in by.
    pub(super) fn create_pictures(&mut self) -> Result<(), DecodeError> {
        let slots = u32::from(self.format.slots);
        let mut dpb_usage = vk::ImageUsageFlags::VIDEO_DECODE_DPB_KHR;
        if self.caps.coincide {
            dpb_usage |=
                vk::ImageUsageFlags::VIDEO_DECODE_DST_KHR | vk::ImageUsageFlags::TRANSFER_SRC;
        }
        if self.caps.conceal {
            dpb_usage |= vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST;
        }
        self.dpb = self.image(slots, dpb_usage)?;
        self.dpb_views = (0..slots)
            .map(|layer| self.view(self.dpb, layer))
            .collect::<Result<_, _>>()?;
        if !self.caps.coincide {
            let usage =
                vk::ImageUsageFlags::VIDEO_DECODE_DST_KHR | vk::ImageUsageFlags::TRANSFER_SRC;
            let image = self.image(slots, usage)?;
            let views = (0..slots)
                .map(|layer| self.view(image, layer))
                .collect::<Result<_, _>>()?;
            self.output = Some((image, views));
        }
        let [width, height] = self.caps.extent.map(u64::from);
        let bytes = self.profile.sample_bytes();
        let processed = self.processing.as_ref().map_or(0, |p| {
            p.largest_output(self.caps.extent, self.format.bit_depth)
        });
        let readback = (width * height * 3 / 2 * bytes).max(processed);
        for _ in 0..READBACKS {
            let (mapped, memory) = self.mapped_buffer(readback, BufferUse::Readback)?;
            self.own(Owned::Memory(memory));
            self.own(Owned::Buffer(mapped.buffer));
            self.readbacks.push(mapped);
        }
        let macroblocks = (width / 16) * (height / 16);
        let capacity = macroblocks * MACROBLOCK_BYTES + PICTURE_HEADROOM;
        for _ in 0..BITSTREAMS {
            let bitstream = self.bitstream(capacity)?;
            self.bitstreams.push(bitstream);
        }
        Ok(())
    }

    /// A bitstream buffer of at least `bytes`, rounded up to the driver's alignment.
    pub(super) fn bitstream(&self, bytes: u64) -> Result<Bitstream, DecodeError> {
        let size = bytes.next_multiple_of(self.caps.size_alignment);
        let (mapped, memory) = self.mapped_buffer(size, BufferUse::Bitstream)?;
        Ok(Bitstream {
            mapped,
            memory,
            done_at: 0,
        })
    }

    /// The command pools and buffers for both queues, and the timeline semaphore.
    pub(super) fn create_commands(&mut self) -> Result<(), DecodeError> {
        self.decode_commands = self.command_buffers(self.queues.decode_family)?;
        self.copy_commands = self.command_buffers(self.queues.copy_family)?;
        self.timeline = self.new_timeline()?;
        Ok(())
    }

    /// A timeline semaphore at 0, owned by the session.
    pub(super) fn new_timeline(&mut self) -> Result<vk::Semaphore, DecodeError> {
        let mut kind = vk::SemaphoreTypeCreateInfo::default()
            .semaphore_type(vk::SemaphoreType::TIMELINE)
            .initial_value(0);
        let info = vk::SemaphoreCreateInfo::default().push_next(&mut kind);
        // SAFETY: timeline semaphores were enabled on the device, so the type structure may
        // name one; both structures have their sType set. No allocator.
        let timeline = unsafe { self.device.create_semaphore(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreateSemaphore", e.as_raw()))?;
        self.own(Owned::Semaphore(timeline));
        Ok(timeline)
    }

    /// A command pool on `family` and [`COMMANDS`] command buffers from it.
    pub(super) fn command_buffers(&mut self, family: u32) -> Result<Vec<Commands>, DecodeError> {
        let info = vk::CommandPoolCreateInfo::default()
            .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER)
            .queue_family_index(family);
        // SAFETY: a family the device was created with; no allocator.
        let pool = unsafe { self.device.create_command_pool(&info, None) }
            .map_err(|e| DecodeError::Vulkan("vkCreateCommandPool", e.as_raw()))?;
        self.own(Owned::CommandPool(pool));
        let info = vk::CommandBufferAllocateInfo::default()
            .command_pool(pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(COMMANDS as u32);
        // SAFETY: a pool of this device; the buffers are freed with it.
        let buffers = unsafe { self.device.allocate_command_buffers(&info) }
            .map_err(|e| DecodeError::Vulkan("vkAllocateCommandBuffers", e.as_raw()))?;
        Ok(buffers
            .into_iter()
            .map(|buffer| Commands { buffer, done_at: 0 })
            .collect())
    }

    /// Makes the session parameters hold the parameter sets `job` is decoded under: adds those
    /// they lack, or, where one changed under the same ID (which an update can't do), waits for
    /// the GPU and makes new parameters with every set held so far.
    pub(super) fn hold_parameter_sets(&mut self, job: &Job) -> Result<(), DecodeError> {
        let sps_id = usize::from(job.picture.sps_id);
        let pps_id = usize::from(job.picture.pps_id);
        let sps = held(self.parameters.sps.get(sps_id), &job.sps);
        let pps = held(self.parameters.pps.get(pps_id), &job.pps);
        if sps == Held::Same && pps == Held::Same {
            return Ok(());
        }
        let new = self.parameters.handle == vk::VideoSessionParametersKHR::null()
            || sps == Held::Changed
            || pps == Held::Changed;
        if let Some(entry) = self.parameters.sps.get_mut(sps_id) {
            *entry = Some(Arc::clone(&job.sps));
        }
        if let Some(entry) = self.parameters.pps.get_mut(pps_id) {
            *entry = Some(Arc::clone(&job.pps));
        }
        if new {
            return self.new_parameters();
        }
        let add_sps: Vec<&Sps> = (sps == Held::Missing)
            .then_some(&*job.sps)
            .into_iter()
            .collect();
        let add_pps: Vec<&Pps> = (pps == Held::Missing)
            .then_some(&*job.pps)
            .into_iter()
            .collect();
        self.update_parameters(&add_sps, &add_pps)
    }

    /// Makes new session parameters holding every set held so far, after the GPU is done with
    /// the old ones, and destroys those.
    fn new_parameters(&mut self) -> Result<(), DecodeError> {
        let sps: Vec<&Sps> = self.parameters.sps.iter().flatten().map(|s| &**s).collect();
        let pps: Vec<&Pps> = self.parameters.pps.iter().flatten().map(|p| &**p).collect();
        let sets = StdSets::new(&sps, &pps);
        let add = vk::VideoDecodeH264SessionParametersAddInfoKHR::default()
            .std_sp_ss(&sets.sps)
            .std_pp_ss(&sets.pps);
        let mut h264 = vk::VideoDecodeH264SessionParametersCreateInfoKHR::default()
            .max_std_sps_count(SPS_IDS as u32)
            .max_std_pps_count(PPS_IDS as u32)
            .parameters_add_info(&add);
        // Every array the sets point to lives in `sets` until the call returns.
        self.replace_parameters(&mut h264)
    }

    /// Destroys the session parameters, once the GPU is done with them, and makes new ones
    /// from `codec`: the codec's creation structure, holding every set they are to hold, each
    /// with a distinct ID within its counts, every array it points to alive until this returns.
    pub(super) fn replace_parameters<T: vk::ExtendsVideoSessionParametersCreateInfoKHR>(
        &mut self,
        codec: &mut T,
    ) -> Result<(), DecodeError> {
        let old = self.parameters.handle;
        if old != vk::VideoSessionParametersKHR::null() {
            self.wait_for(self.submitted)?;
            self.parameters.handle = vk::VideoSessionParametersKHR::null();
            // SAFETY: parameters of this device, which no submission uses any more (every one
            // submitted has finished), destroyed once. No allocator.
            unsafe {
                (self.video.fp().destroy_video_session_parameters_khr)(
                    self.device.handle(),
                    old,
                    ptr::null(),
                );
            }
        }
        let info = vk::VideoSessionParametersCreateInfoKHR::default()
            .video_session(self.session)
            .push_next(codec);
        let create = self.video.fp().create_video_session_parameters_khr;
        let mut parameters = vk::VideoSessionParametersKHR::null();
        // SAFETY: the session is this device's decode session for the codec whose creation
        // structure is chained, as the caller gives it, so it is the one to chain
        // (VUID-VkVideoSessionParametersCreateInfoKHR-videoSession-07206). Each set has a
        // distinct ID (they come from tables indexed by ID), within the counts given; every
        // array the sets point to lives until the call returns, as the caller promises. No
        // template, no allocator.
        let result = unsafe { create(self.device.handle(), &info, ptr::null(), &mut parameters) };
        check(result, "vkCreateVideoSessionParametersKHR")?;
        self.parameters.handle = parameters;
        self.parameters.updates = 0;
        Ok(())
    }

    /// Adds sets with IDs the parameters don't hold yet.
    fn update_parameters(&mut self, sps: &[&Sps], pps: &[&Pps]) -> Result<(), DecodeError> {
        let sets = StdSets::new(sps, pps);
        let mut add = vk::VideoDecodeH264SessionParametersAddInfoKHR::default()
            .std_sp_ss(&sets.sps)
            .std_pp_ss(&sets.pps);
        // The arrays the sets point to live in `sets` until the call returns.
        self.add_to_parameters(&mut add)
    }

    /// Adds to the session parameters the sets `add` holds: the codec's add structure, each set
    /// with an ID the parameters don't hold yet, within the counts they were made for, every
    /// array it points to alive until this returns.
    pub(super) fn add_to_parameters<T: vk::ExtendsVideoSessionParametersUpdateInfoKHR>(
        &mut self,
        add: &mut T,
    ) -> Result<(), DecodeError> {
        self.parameters.updates = self.parameters.updates.saturating_add(1);
        let info = vk::VideoSessionParametersUpdateInfoKHR::default()
            .update_sequence_count(self.parameters.updates)
            .push_next(add);
        let update = self.video.fp().update_video_session_parameters_khr;
        // SAFETY: parameters of this device, which no command buffer is being recorded with
        // (recording is done before this is called). The sequence count is one more than the
        // last (VUID-vkUpdateVideoSessionParametersKHR-pUpdateInfo-07215), and each set's ID is
        // one the parameters don't hold (-07216 and -07218, and H.265's -07220 to -07222),
        // within the counts they were made for, as the caller promises. The arrays the sets
        // point to live until the call returns.
        let result = unsafe { update(self.device.handle(), self.parameters.handle, &info) };
        check(result, "vkUpdateVideoSessionParametersKHR")
    }
}
