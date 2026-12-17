### Added

- `pieria-gpu`: AV1 encoding through Vulkan Video (`VK_KHR_video_encode_av1`), Main profile at 8
  bits from NV12 and 10 bits from P010, in closed segments with constant quantizer index, CBR or
  VBR: `encode::Codec::{Av1, Av1_10}`, `encode::plan_av1`, `encode::av1` (the driver's answers,
  levels, the sequence header asked for, each frame's plan and its check, and the checks on the
  sequence header and frames the driver writes), `Segment::av1` and `Plan::picture_extent`. Every
  inter frame is predicted from its segment's key frame alone, as the one driver tried kept
  reconstructions of inter frames that its own stream doesn't decode to.
- `pieria gpu-encode --codec av1` (with `--pixel-format p010` for 10 bits) writes AV1 OBUs in the
  low overhead format through Vulkan Video; `--qp` is the quantizer index, 90 by default, and a
  segment holds at most 128 pictures. Under a constant quantizer the stream claims the level its
  frames could need, not the lowest its size fits.
