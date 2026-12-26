//! What Pieria's compute shaders do to a 4:2:0 picture, as plain values: [`Settings`] says what
//! comes in and what goes out, and [`Settings::plan`] checks them and works out what the shader
//! is given (its variant, specialization constants, push constants and workgroups). Nothing
//! here calls Vulkan; `vulkan::compute` runs the plan.
//!
//! A picture is NV12 at 8 bits or P010 at 10 ([`crate::decode::Frame`]'s layout). The shaders
//! are GLSL compiled offline (`shaders/`, docs/decisions/gpu-shaders.md).

use pieria_core::Limits;

use crate::decode::DecodeError;

pub mod burn;
mod colour;
#[cfg(feature = "dolby-vision-5")]
pub mod dovi;
mod passes;
mod sequences;
mod tiling;

pub use colour::{ASSUMED_PEAK, Colour, Light, Matrix, SDR_WHITE, Transfer};
#[cfg(test)]
pub(crate) use passes::MID_TARGET;
pub(crate) use passes::{ACROSS_GROUP, ACROSS_ROWS, Band};
pub use sequences::Processes;
pub(crate) use tiling::{SIZE_IDS, Tiling};

/// The largest width or height a picture may have, in samples: H.265's and AV1's largest
/// frames fit, and every count the shader works out stays far inside 32 bits.
pub const MAX_SIDE: u32 = 16_384;

/// Output chroma samples a workgroup of `picture.comp` writes across and down in its default
/// shape ([`Tiling::Square`]): its 4x4 invocations take a 2x2 block each.
const GROUP: u32 = 8;

/// The push constants' bytes: [`Plan::push`], then a band's ([`Plan::band_push`]).
pub(crate) const PUSH_BYTES: u32 = 72;

/// The most a picture may shrink along either axis: the shader's filters reach at most this
/// many times their radius, so its work per sample stays bounded.
pub const MAX_SHRINK: u32 = 8;

/// Where a picture's chroma samples sit against its luma samples: H.273's (and H.264's and
/// H.265's) `chroma_sample_loc_type`, for 4:2:0 frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Siting {
    /// Type 0, the default where a stream doesn't say: beside the left luma sample of each
    /// pair, half way down between the two rows (MPEG-2's place).
    #[default]
    Left,
    /// Type 1: in the middle of each 2x2 block of luma samples (MPEG-1's and JPEG's).
    Center,
    /// Type 2: on the top-left luma sample of each block (BT.2020's and BT.2100's).
    TopLeft,
    /// Type 3: half way along the top row of each block.
    Top,
    /// Type 4: on the bottom-left luma sample of each block.
    BottomLeft,
    /// Type 5: half way along the bottom row of each block.
    Bottom,
}

impl Siting {
    /// The siting of H.273's `chroma_sample_loc_type`, 0 to 5.
    pub fn from_type(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::Left,
            1 => Self::Center,
            2 => Self::TopLeft,
            3 => Self::Top,
            4 => Self::BottomLeft,
            5 => Self::Bottom,
            _ => return None,
        })
    }

    /// How far right of and below luma sample (2i, 2j) chroma sample (i, j) sits, in luma
    /// samples (H.264's figure E-1).
    pub fn offset(self) -> [f32; 2] {
        match self {
            Self::Left => [0.0, 0.5],
            Self::Center => [0.5, 0.5],
            Self::TopLeft => [0.0, 0.0],
            Self::Top => [0.5, 0.0],
            Self::BottomLeft => [0.0, 1.0],
            Self::Bottom => [0.5, 1.0],
        }
    }
}

/// How samples are resampled when a picture changes size or its chroma siting changes. Both
/// filters are stretched by the size ratio when a picture shrinks, so every source sample
/// counts, and edges repeat their last sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    /// A triangle of radius 1: linear interpolation when enlarging.
    Bilinear,
    /// Catmull-Rom's cubic (Mitchell and Netravali's B = 0, C = 1/2), radius 2: sharper than
    /// bilinear, it passes through the samples and rings little.
    #[default]
    Bicubic,
}

/// A 4:2:0 picture as the shaders read or write it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// Its width and height in luma samples, each from 1 to [`MAX_SIDE`]; the chroma planes are
    /// half as large, rounded up.
    pub size: [u32; 2],
    /// Bits per sample: 8 (NV12) or 10 (P010).
    pub bit_depth: u8,
    /// Whether samples use the full range of their code values rather than the narrow
    /// (broadcast) one, as H.273's `video_full_range_flag` says.
    pub full_range: bool,
    /// Where its chroma samples sit.
    pub siting: Siting,
}

/// What to turn pictures into: the pictures that come in, and those to put out, at any size
/// down to an eighth of the input's along each axis ([`MAX_SHRINK`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// The pictures given.
    pub input: Layout,
    /// The pictures to put out.
    pub output: Layout,
    /// The filter for a change of size or chroma siting.
    pub filter: Filter,
    /// What happens to colours.
    pub colour: Colour,
}

/// What a GPU decoder does to each picture before handing it on, whatever the stream's size and
/// depth turn out to be ([`Process::settings`]). The stream's chroma siting and range are the
/// caller's to give, from its parameter sets.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Process {
    /// The size to put pictures out at; `None` keeps each picture's.
    pub size: Option<[u32; 2]>,
    /// The bit depth to put pictures out at, 8 or 10; `None` keeps the stream's.
    pub bit_depth: Option<u8>,
    /// The filter for a change of size or chroma siting.
    pub filter: Filter,
    /// What happens to colours.
    pub colour: Colour,
    /// Where the stream's chroma samples sit.
    pub input_siting: Siting,
    /// Whether the stream's samples use the full range.
    pub input_full_range: bool,
    /// Where the output's chroma samples sit.
    pub output_siting: Siting,
    /// Whether the output's samples use the full range.
    pub output_full_range: bool,
    /// Burns bitmaps into each picture after the shader, their colours turned into Y'CbCr as
    /// this says (at the output's depth); `None` burns nothing in. The decoder's
    /// [`burn::Overlays`] give the bitmaps.
    pub burn_in: Option<burn::Coding>,
    /// The output's transfer where it is HDR (PQ or HLG, with BT.2020's primaries and
    /// matrix), so bitmaps burned in are placed with their white at BT.2408's HDR reference
    /// white ([`burn::REFERENCE_WHITE`]) and coded with BT.2020's matrix in the output's range;
    /// `burn_in` then says how a script meant its colours. `None` for SDR output. Refused
    /// unless `colour` is [`Colour::Keep`].
    pub burn_in_hdr: Option<Transfer>,
}

impl Process {
    /// The settings for pictures of `size` (after cropping) at `bit_depth` bits.
    pub fn settings(&self, size: [u32; 2], bit_depth: u8) -> Settings {
        Settings {
            input: Layout {
                size,
                bit_depth,
                full_range: self.input_full_range,
                siting: self.input_siting,
            },
            output: Layout {
                size: self.size.unwrap_or(size),
                bit_depth: self.bit_depth.unwrap_or(bit_depth),
                full_range: self.output_full_range,
                siting: self.output_siting,
            },
            filter: self.filter,
            colour: self.colour,
        }
    }
}

/// The shader's work for one [`Settings`], checked: `across.comp` over each band's source
/// rows, then `picture.comp` over its output rows ([`passes`]).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Plan {
    pub(crate) input: Layout,
    pub(crate) output: Layout,
    /// The SPIR-V of `picture.comp` for the input and output depths.
    pub(crate) shader: &'static [u8],
    /// The SPIR-V of `across.comp` for the input depth.
    pub(crate) across: &'static [u8],
    /// The specialization constants, in `constant_id` order, as 32-bit values; both passes
    /// take them.
    pub(crate) constants: Vec<u32>,
    /// The push constants' bytes every band starts with: the pictures' sizes and sitings.
    pub(crate) push: Vec<u8>,
    /// The workgroups of `picture.comp` across and down in its default shape, the picture taken
    /// as one band.
    pub(crate) groups: [u32; 2],
    /// The bands, and the intermediate buffer between the passes.
    pub(crate) passes: passes::Passes,
    /// What happens to colours, which burning in onto HDR output is checked against.
    pub(crate) colour: Colour,
}

impl Layout {
    /// Bytes per sample: 1 at 8 bits, 2 at 10.
    pub fn sample_bytes(&self) -> u64 {
        if self.bit_depth > 8 { 2 } else { 1 }
    }

    /// The chroma planes' width and height.
    pub fn chroma_size(&self) -> [u32; 2] {
        self.size.map(|s| s.div_ceil(2))
    }

    /// The bytes of a picture of this layout as [`crate::decode::Frame`] holds it: the luma
    /// plane, then Cb and Cr interleaved, with no padding.
    pub fn frame_bytes(&self) -> u64 {
        let [w, h] = self.size.map(u64::from);
        let [cw, ch] = self.chroma_size().map(u64::from);
        (w * h + cw * ch * 2) * self.sample_bytes()
    }

    fn check(&self, what: &str) -> Result<(), DecodeError> {
        let [w, h] = self.size;
        if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
            return Err(DecodeError::Unsupported(format!(
                "the {what} pictures are {w}x{h}, outside 1x1 to {MAX_SIDE}x{MAX_SIDE}"
            )));
        }
        if !matches!(self.bit_depth, 8 | 10) {
            return Err(DecodeError::Unsupported(format!(
                "the {what} pictures have {} bits a sample, not 8 or 10",
                self.bit_depth
            )));
        }
        Ok(())
    }
}

impl Settings {
    /// Checks the settings and works out the shader's work, each picture's bytes bounded by
    /// `limits`.
    pub(crate) fn plan(&self, limits: &Limits) -> Result<Plan, DecodeError> {
        self.plan_in_bands(limits, passes::MID_TARGET)
    }

    /// As [`Settings::plan`], with bands whose intermediate takes at most `band_bytes` (and at
    /// most `limits.max_allocation`) where one output row each allows. Tests choose small bands
    /// through this, to check the seams between them.
    pub(crate) fn plan_in_bands(
        &self,
        limits: &Limits,
        band_bytes: u64,
    ) -> Result<Plan, DecodeError> {
        self.input.check("input")?;
        self.output.check("output")?;
        let shrinks = self
            .input
            .size
            .iter()
            .zip(self.output.size)
            .any(|(&i, o)| i > o.saturating_mul(MAX_SHRINK));
        if shrinks {
            return Err(DecodeError::Unsupported(format!(
                "pictures may shrink at most {MAX_SHRINK} times along each axis"
            )));
        }
        if let Colour::ToneMap { target, .. } = self.colour
            && !(1.0..=10_000.0).contains(&target)
        {
            return Err(DecodeError::Unsupported(format!(
                "an SDR white of {target} cd/m2, outside 1 to 10,000"
            )));
        }
        limits.allocation(self.input.frame_bytes(), 0)?;
        limits.allocation(self.output.frame_bytes(), 0)?;
        let passes = self.passes(band_bytes.min(limits.max_allocation));
        limits.allocation(passes.mid_bytes, 0)?;
        if passes.mid_bytes > passes::MID_LIMIT {
            return Err(DecodeError::Unsupported(format!(
                "the shader's intermediate would take {} bytes",
                passes.mid_bytes
            )));
        }
        let mut constants = vec![
            u32::from(self.input.full_range),
            u32::from(self.output.full_range),
            match self.filter {
                Filter::Bilinear => 0,
                Filter::Bicubic => 1,
            },
        ];
        constants.extend(colour::constants(&self.colour));
        let [iw, ih] = self.input.size;
        let [ow, oh] = self.output.size;
        let sizes = [iw, ih, ow, oh].into_iter().flat_map(u32::to_ne_bytes);
        let sitings = [self.input.siting.offset(), self.output.siting.offset()];
        let push = sizes
            .chain(sitings.into_iter().flatten().flat_map(f32::to_ne_bytes))
            .collect();
        let groups = self
            .output
            .chroma_size()
            .map(|blocks| blocks.div_ceil(GROUP));
        Ok(Plan {
            input: self.input,
            output: self.output,
            shader: shader(self.input.bit_depth, self.output.bit_depth),
            across: across(self.input.bit_depth),
            constants,
            push,
            groups,
            passes,
            colour: self.colour,
        })
    }
}

impl Plan {
    /// The push constants for `band`: [`Plan::push`], where the intermediate's regions start,
    /// then the band's rows.
    pub(crate) fn band_push(&self, band: &Band) -> Vec<u8> {
        let words = self
            .passes
            .regions
            .iter()
            .chain(&band.luma_rows)
            .chain(&band.chroma_rows)
            .chain(&band.blocks)
            .flat_map(|w| w.to_ne_bytes());
        self.push.iter().copied().chain(words).collect()
    }

    /// The workgroups of `across.comp` for `band`, across and down: a column of
    /// [`ACROSS_ROWS`] luma rows each, then of chroma rows.
    pub(crate) fn across_groups(&self, band: &Band) -> [u32; 2] {
        let across = self.output.chroma_size()[0].div_ceil(ACROSS_GROUP);
        let down =
            band.luma_rows[1].div_ceil(ACROSS_ROWS) + band.chroma_rows[1].div_ceil(ACROSS_ROWS);
        [across, down]
    }

    /// The workgroups of `picture.comp` for `band`, across and down, in workgroups of
    /// `tiling`'s shape.
    pub(crate) fn band_groups(&self, band: &Band, tiling: Tiling) -> [u32; 2] {
        match tiling {
            Tiling::Square => [self.groups[0], band.blocks[1].div_ceil(GROUP)],
            Tiling::Rows => {
                let [across, down] = tiling.samples();
                [
                    self.output.chroma_size()[0].div_ceil(across),
                    band.blocks[1].div_ceil(down),
                ]
            }
        }
    }
}

/// The compiled shader for pictures of `input` bits a sample in and `output` out.
fn shader(input: u8, output: u8) -> &'static [u8] {
    match (input > 8, output > 8) {
        (false, false) => include_bytes!("../shaders/picture-8-8.spv"),
        (false, true) => include_bytes!("../shaders/picture-8-10.spv"),
        (true, false) => include_bytes!("../shaders/picture-10-8.spv"),
        (true, true) => include_bytes!("../shaders/picture-10-10.spv"),
    }
}

/// The compiled first pass for pictures of `input` bits a sample.
fn across(input: u8) -> &'static [u8] {
    if input > 8 {
        include_bytes!("../shaders/across-10.spv")
    } else {
        include_bytes!("../shaders/across-8.spv")
    }
}

/// SPIR-V bytes as the 32-bit words Vulkan takes, if they are whole words starting with
/// SPIR-V's magic number.
pub(crate) fn words(spirv: &[u8]) -> Option<Vec<u32>> {
    let (chunks, rest) = spirv.as_chunks::<4>();
    let words: Vec<u32> = chunks.iter().map(|c| u32::from_le_bytes(*c)).collect();
    (rest.is_empty() && words.first() == Some(&0x0723_0203)).then_some(words)
}

#[cfg(test)]
pub(crate) mod reference;
#[cfg(test)]
mod tests;
