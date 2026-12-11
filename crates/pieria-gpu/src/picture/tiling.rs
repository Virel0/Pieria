//! The shape of `picture.comp`'s workgroups, chosen per GPU when its pipeline is made: the
//! shader takes it as specialization constants, so one source serves every shape.

/// How `picture.comp`'s invocations, each writing a 2x2 block of output chroma samples (and the
/// 4x4 luma samples with them), are grouped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tiling {
    /// 4x4 invocations, 8x8 chroma samples: the shader's default.
    Square,
    /// 16x1 invocations, 32x2 chroma samples: the invocations of a workgroup read the same rows
    /// of the intermediate buffer, so each read of 16 of them is 256 bytes in a row. Faster than
    /// [`Tiling::Square`] on Intel's and AMD's integrated GPUs, by up to half on the former and a
    /// tenth to a sixth on the latter; the same on NVIDIA's (docs/observations/gpu-shaders.md).
    Rows,
}

/// PCI vendor IDs, as Vulkan reports them.
const INTEL: u32 = 0x8086;
const AMD: u32 = 0x1002;

/// The specialization constant IDs of `picture.comp`'s workgroup width and height.
pub(crate) const SIZE_IDS: [u32; 2] = [25, 26];

impl Tiling {
    /// The shape for a device of `vendor_id`.
    pub(crate) fn for_vendor(vendor_id: u32) -> Self {
        match vendor_id {
            INTEL | AMD => Self::Rows,
            _ => Self::Square,
        }
    }

    /// Invocations across and down.
    pub(crate) fn invocations(self) -> [u32; 2] {
        match self {
            Self::Square => [4, 4],
            Self::Rows => [16, 1],
        }
    }

    /// Output chroma samples a workgroup writes across and down.
    pub(crate) fn samples(self) -> [u32; 2] {
        self.invocations().map(|n| n * 2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_32x2_chroma_samples_a_workgroup_on_intel_and_amd() {
        assert_eq!(Tiling::for_vendor(0x8086), Tiling::Rows);
        assert_eq!(Tiling::for_vendor(0x1002), Tiling::Rows);
        assert_eq!(Tiling::Rows.samples(), [32, 2]);
        assert_eq!(Tiling::for_vendor(0x10de), Tiling::Square);
        assert_eq!(Tiling::Square.samples(), [8, 8]);
    }
}
