Decision: The Vulkan Video encoder (`gpu-encode-segments.md`) also encodes H.265 Main from NV12,
through `VK_KHR_video_encode_h265`, with the same segments, queues, slots, rate control and
checks as its H.264. `Gpu::encoder(codec, device, settings)` opens one for
`encode::Codec::{H264, Hevc}`; `Gpu::h264_encoder` stays, and `H264Encoder` is now a name for
the codec-neutral `VideoEncoder`, so existing callers don't change.

Main 10 (`Codec::Hevc10`, P010 pictures and references in
`G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16`) is written through the same paths but refused for
now: on the one driver tried, the encoder read the P010 source pictures as 8-bit samples while
writing a valid Main 10 stream, so every picture came out scrambled
(`docs/observations/vulkan-h265-encode.md`). 10-bit H.265 goes through NVENC or VA-API until a
driver shows it right.

- **Pictures:** an IDR picture, then P pictures each referring to the one before, in two DPB slots
  used in turn; the picture order count is the picture's place in its segment, its low bits enough
  not to wrap within it. Each P picture uses the SPS's one short-term reference picture set (the
  picture before), one slice segment a picture.
- **Parameter sets:** given as the Vulkan video headers' structures with the choices the VA-API
  H.265 encoder makes (`gpu-vaapi-encode.md`): a VPS, an SPS and a PPS, IDs 0, one temporal
  sub-layer, a buffer of two pictures and none reordered, the coded size cropped by the
  conformance window, a VUI with the frame rate and H.265's largest motion vectors. Block sizes
  come from the driver's answer (`ctbSizes`, `transformBlockSizes`): the largest coding tree block
  up to 64, coding blocks from 8 (or above the smallest transform), transforms within 4 to 32.
  Unlike the VA-API encoder's, transform trees may go as deep as those sizes allow, and asymmetric
  motion partitions are on: NVIDIA's driver splits transforms that deep whatever the SPS allows,
  so an SPS allowing two levels gave streams that can't be read, and it turns asymmetric
  partitions on whatever it's given (`docs/observations/vulkan-h265-encode.md`). SAO and temporal
  motion vector prediction are asked for only where the driver says Pieria may set them
  (`stdSyntaxFlags`). The level is the lowest of H.265's tables A.8 and A.9 (Main tier) that the
  coded size, frame rate and peak bitrate fit, no higher than the driver's.
- **What the driver writes is checked:** the parameter sets are read back and must be one VPS, SPS
  and PPS, the SPS for the size, profile, chroma format and bit depth asked, and coded with
  exactly the planned block sizes and tools (coding tree, coding and transform block sizes, both
  transform depths, asymmetric motion partitions, SAO, temporal motion vector prediction): a
  driver changing any of them has written another stream than the one planned, and opening the
  encoder fails (exit status 5). It may change other fields, and the summary says when it did. A
  picture's slices must be IDR slices at a segment's start and otherwise trailing, sub-layer
  switching or decodable leading ones. Each segment starts with the parameter sets the driver
  wrote, not ones Pieria writes itself: where the driver changes a field, its slice headers follow
  its own sets.
- `pieria gpu-encode --codec h265` now runs through Vulkan (Main 10, `--pixel-format p010`, exits
  with status 4 there); before, it was refused unless `--api vaapi` was given, because only an
  H.264 encoder existed on the Vulkan side, not for anything a driver lacked.

Why: Melete's live transcodes on NVIDIA use the Vulkan encoder at quality level 0 (the 2026-12-09
decision), and its HLS jobs ask for H.265; NVIDIA's driver offers H.265 encoding by default. One
encoder with the codec as a parameter keeps the segments, queues and checks shared, and reusing
the VA-API encoder's header choices keeps Pieria's H.265 streams alike whichever interface made
them.

Date: 2026-12-13
