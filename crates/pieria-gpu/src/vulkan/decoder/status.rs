//! Whether each AV1 or VP9 decode succeeded, as the driver says in a result status query: a
//! picture is handed on only once every decode before its copy reported success. NVIDIA's driver
//! (580) reported failure for some AV1 frames it then put out as a copy of a reference
//! (docs/observations/vulkan-av1-decode.md), so a decode that fails stops the decoder rather
//! than letting a wrong picture through. AV1 and VP9 sessions ask, on a decode family that
//! answers such queries.

use std::ffi::c_void;
use std::ptr;

use ash::vk;

use super::objects::Owned;
use super::{COMMANDS, Session};
use crate::decode::DecodeError;
use crate::vulkan::{MAX_QUEUE_FAMILIES, PhysicalDevice, Vulkan};

/// `VK_QUERY_RESULT_STATUS_COMPLETE_KHR`: the decode succeeded. Vulkan counts any positive
/// status as success, but NVIDIA's driver answered a positive status of its own (1000331003)
/// for decodes that failed, so only this one is taken as success.
const COMPLETE: i32 = 1;

/// Whether queue family `family` of `device` answers result status queries.
pub(super) fn supported(vulkan: &Vulkan, device: &PhysicalDevice, family: u32) -> bool {
    let get = vulkan
        .instance
        .fp_v1_1()
        .get_physical_device_queue_family_properties2;
    let mut count = 0;
    // SAFETY: the device is Vulkan 1.3; `count` points to a u32, and a null array asks for
    // the count alone.
    unsafe { get(device.handle, &mut count, ptr::null_mut()) };
    let count = count.min(MAX_QUEUE_FAMILIES);
    let Ok(room) = usize::try_from(count) else {
        return false;
    };
    let mut status = vec![vk::QueueFamilyQueryResultStatusPropertiesKHR::default(); room];
    let mut properties: Vec<vk::QueueFamilyProperties2> = status
        .iter_mut()
        .map(|s| vk::QueueFamilyProperties2 {
            p_next: ptr::from_mut(s).cast::<c_void>(),
            ..Default::default()
        })
        .collect();
    let mut written = count;
    // SAFETY: `properties` holds `written` structures, each with its sType set and chaining its
    // own VkQueueFamilyQueryResultStatusPropertiesKHR, which the device's VK_KHR_video_queue
    // makes valid. Neither vector moves or is touched until the call returns.
    unsafe { get(device.handle, &mut written, properties.as_mut_ptr()) };
    usize::try_from(family)
        .ok()
        .filter(|&f| f < usize::try_from(written).unwrap_or(0))
        .and_then(|f| status.get(f))
        .is_some_and(|s| s.query_result_status_support == vk::TRUE)
}

impl Session {
    /// Makes the query pool decodes report their status in: one query per decode command
    /// buffer.
    pub(super) fn create_status_queries(&mut self) -> Result<(), DecodeError> {
        let device = &self.device;
        let pool = self.profile.with(|profile, _| {
            let info = vk::QueryPoolCreateInfo {
                p_next: ptr::from_ref(profile).cast::<c_void>(),
                query_type: vk::QueryType::RESULT_STATUS_ONLY_KHR,
                query_count: COMMANDS as u32,
                ..Default::default()
            };
            // SAFETY: the decode family answers result status queries (`supported`), so the
            // device takes this query type with the session's profile chained, as a result
            // status query names one (VUID-VkQueryPoolCreateInfo-queryType-07906). No
            // allocator.
            unsafe { device.create_query_pool(&info, None) }
        });
        let pool = pool.map_err(|e| DecodeError::Vulkan("vkCreateQueryPool", e.as_raw()))?;
        self.own(Owned::QueryPool(pool));
        self.status = Some(pool);
        Ok(())
    }

    /// Records the reset of decode command buffer `index`'s query, before its coding scope.
    pub(super) fn record_status_reset(&self, buffer: vk::CommandBuffer, index: usize) {
        let (Some(pool), Ok(index)) = (self.status, u32::try_from(index)) else {
            return;
        };
        // SAFETY: recording on the decode queue outside any coding scope; the query is below
        // the pool's count (one per decode command buffer) and the GPU is done with its last
        // use, the command buffer's last submission having finished.
        unsafe { self.device.cmd_reset_query_pool(buffer, pool, index, 1) };
    }

    /// The query a decode recorded in command buffer `index` reports in, if any.
    pub(super) fn status_query(&self, index: usize) -> Option<(vk::QueryPool, u32)> {
        Some((self.status?, u32::try_from(index).ok()?))
    }

    /// Notes that the decode in command buffer `index` is done at count `done_at`.
    pub(super) fn awaiting_status(&mut self, index: usize, done_at: u64) {
        if self.status.is_some() {
            self.unchecked.push_back((done_at, index));
        }
    }

    /// Checks every decode the GPU finished by count `reached`, in order: an error for the
    /// first that didn't succeed.
    pub(super) fn check_statuses(&mut self, reached: u64) -> Result<(), DecodeError> {
        let Some(pool) = self.status else {
            return Ok(());
        };
        while let Some(&(done_at, index)) = self.unchecked.front() {
            if done_at > reached {
                break;
            }
            self.unchecked.pop_front();
            let mut status = [0i32];
            let index = u32::try_from(index).unwrap_or(0);
            // SAFETY: a query of this device's pool, below its count, whose decode has
            // finished (its count was reached) and which isn't reset again until its command
            // buffer is begun anew, after this; one 32-bit value with its status.
            let read = unsafe {
                self.device.get_query_pool_results(
                    pool,
                    index,
                    &mut status,
                    vk::QueryResultFlags::WITH_STATUS_KHR,
                )
            };
            read.map_err(|e| DecodeError::Vulkan("vkGetQueryPoolResults", e.as_raw()))?;
            if status[0] != COMPLETE {
                return Err(DecodeError::Failed(status[0]));
            }
        }
        Ok(())
    }
}
