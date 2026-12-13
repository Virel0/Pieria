# H.265 encoding through Vulkan Video on NVIDIA, as observed

`pieria gpu-encode --codec h265` was run on 2026-12-13 on the AVX-512 x86-64 machine's NVIDIA GPU,
driver 580.196.07, with `VK_DRIVER_FILES` naming NVIDIA's driver alone. Every output was decoded
with ffmpeg 9.0.2 as a black box on another machine.

## What the driver answered

For H.265 Main and Main 10, 4:2:0, the largest coding tree block it offered was 32x32,
transforms from 4x4 to 32x32, and of the syntax Pieria sets it let SAO be turned on
(`stdSyntaxFlags`) but not temporal motion vector prediction. With the high-quality tuning mode
it took both profiles.

## What it changed

Given an SPS with asymmetric motion partitions off, it reported changed parameters
(`hasOverrides` and `hasStdSpsOverrides`) and wrote `amp_enabled_flag` 1. With the flag on, it
reported no change, so Pieria now asks for them.

## Transform depth

With the SPS's `max_transform_hierarchy_depth_inter` and `_intra` at 2, as the VA-API encoder
sets them, ffmpeg's decoder failed on the streams the driver wrote, though every header it wrote
read back as Pieria gave it:

- At constant QP, every Main 10 stream (`grain` and `gradients` sources, QP 18 to 38) and two of
  twenty Main streams drew `CABAC_MAX_BIN` errors in the slice data.
- With rate control (VBR 3, 6 and 12 Mbit/s), every stream drew errors, `cu_qp_delta ... is
  outside the valid range` in most, and lost pictures.

Changing SAO, asymmetric partitions or `diff_cu_qp_delta_depth` made no difference. At depth 1
the errors stayed; at depth 3, as deep as 32x32 coding tree blocks and 4x4 transforms allow, a
Main 10 stream at QP 28, the two Main streams at constant QP that had failed, and a Main stream
at VBR 6 Mbit/s all decoded with no message. So the driver seems to split transforms to
the smallest size whatever the SPS allows, and the decoder, following the SPS, reads the bits
differently. Pieria now sets both depths to the most the block sizes allow.

## Main 10 pictures

With the depth fixed, Main 10 streams decoded with no message, but their pictures weren't the
source's: SSIM against it was 0.02 to 0.13 at every rate. Decoded, a picture showed the source's
rows alternating between its left and right halves, each squeezed to half width, and the source
reaching only halfway down: the layout of 16-bit samples read one byte a sample. The pictures
were uploaded as P010 into an image of the driver's 10-bit format, as the 8-bit path uploads NV12,
and the same P010 pictures encoded through NVENC came out right (SSIM 0.95 or more). The
driver listed the format for encode source pictures with the Main 10 profile and took it in the
session. Pieria refuses Main 10 through Vulkan until a driver shows it right.
