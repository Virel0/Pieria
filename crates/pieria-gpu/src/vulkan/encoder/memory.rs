//! Device memory for the encoder: each allocation's size bounded before it's made, and recorded
//! so the encoder's Drop frees it.

use ash::vk;

use super::{Encoder, Owned};
use crate::encode::EncodeError;

/// The largest allocation a driver may ask for, for one object or binding; a request for more
/// is refused rather than trusted.
const MAX_DEVICE_ALLOCATION: u64 = 2 << 30;

/// The first memory type among `types` that `bits` allows and that has every flag of
/// `required`, preferring one that also has `preferred`.
pub(super) fn memory_type(
    types: &[vk::MemoryType],
    bits: u32,
    required: vk::MemoryPropertyFlags,
    preferred: vk::MemoryPropertyFlags,
) -> Option<u32> {
    let allowed = |&(i, t): &(u32, &vk::MemoryType)| {
        i < 32 && bits & (1 << i) != 0 && t.property_flags.contains(required)
    };
    let candidates = || (0u32..).zip(types).filter(allowed);
    candidates()
        .find(|(_, t)| t.property_flags.contains(preferred))
        .or_else(|| candidates().next())
        .map(|(i, _)| i)
}

impl Encoder<'_> {
    /// Allocates memory for `requirements` from a type with `required` flags, preferring
    /// `preferred` ones.
    pub(super) fn allocate(
        &mut self,
        requirements: &vk::MemoryRequirements,
        required: vk::MemoryPropertyFlags,
        preferred: vk::MemoryPropertyFlags,
    ) -> Result<vk::DeviceMemory, EncodeError> {
        if requirements.size == 0 || requirements.size > MAX_DEVICE_ALLOCATION {
            return Err(EncodeError::Unsupported(format!(
                "the driver asks for {} bytes for one object",
                requirements.size
            )));
        }
        let count = usize::try_from(self.memory.memory_type_count).unwrap_or(0);
        let types = self.memory.memory_types.get(..count).unwrap_or(&[]);
        let index = memory_type(types, requirements.memory_type_bits, required, preferred)
            .ok_or_else(|| {
                EncodeError::Unsupported("no memory type suits the encoder's data".to_owned())
            })?;
        let info = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(index);
        // SAFETY: the size isn't zero and the type is one the device lists and the object's
        // requirements allow (VUID-vkAllocateMemory-pAllocateInfo-01714). No allocator.
        let memory = unsafe { self.device.allocate_memory(&info, None) }
            .map_err(|e| EncodeError::Vulkan("vkAllocateMemory", e.as_raw()))?;
        self.own(Owned::Memory(memory));
        Ok(memory)
    }
}
