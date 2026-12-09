Decision: Pieria decodes AV1 on a GPU through Vulkan Video (`VK_KHR_video_decode_av1`), with the
reference state kept on the CPU by `pieria-headers`' `av1::Stream` (av1-stream.md), the way it
decodes H.264 and H.265 (gpu-h264-decode.md, gpu-hevc-decode.md). A front end with no Vulkan in
it (`pieria_gpu::decode::av1::Stream`) turns each temporal unit into steps: decode a frame into
a slot, or read a slot's frame out as the next shown.

- **What is decoded:** the Main profile, 4:2:0, 8 bits (to be decoded as NV12 pictures) and 10
  bits (as P010), frames of any size, odd sizes included. Frames shown again by
  `show_existing_frame` are read out from their slot; a key frame shown again leaves the slots as
  `av1::Stream` says.
- **Refused, with the reason:** the High and Professional profiles, monochrome, 4:2:2, 4:4:4 and
  12 bits; an operating point of several spatial layers (av1-stream.md). Tile list OBUs, which
  only large scale tile decoding uses, are passed over, as `av1::Stream` passes them.
- **Film grain is never added:** frames are to be put out as decoded, and
  `Stats::grain_left_out` counts those shown whose header asks for grain.
- **Units the front end drops:** one `av1::Stream` refuses as unreadable, and one whose sequence
  header changes after a frame header in it (a new coded video sequence starts a temporal unit,
  7.5); `Stats::dropped_pictures` counts both. A frame shown from a slot nothing was decoded into
  is dropped too. A unit going past the limits, or a stream the GPU path doesn't decode, stops
  the stream.
- **What a frame to decode carries:** its OBUs from its frame header OBU or frame OBU to its last
  tile's last byte, the header at offset 0, and each tile's offset and size in them, as Vulkan's
  `VkVideoDecodeAV1PictureInfoKHR` takes them; its frame header; the slot `av1::Stream` gives
  it; each slot `ref_frame_idx` names, once, with the frame type, order hint, saved order hints,
  sign biases (bit i for reference frame i), `disable_frame_end_update_cdf`,
  `segmentation_enabled` and size of the frame in it, as `StdVideoDecodeAV1ReferenceInfo` and
  the picture resource take them; and the seven names mapped to those slots (none for an intra
  frame). The format names the sequence's largest frame and the frame's own size, from 0, 0.
- **Untrusted input:** each unit's OBUs and each frame's tiles go through `Limits`; tiles of no
  bytes, outside their unit or past Vulkan's 32-bit offsets are refused. The front end is fuzzed
  (`av1_decode`).

Why: Vulkan Video decodes a frame's tiles but takes the reference frames as slots with their
state from the application, and leaves output to it, which `av1::Stream` already keeps. A frame
read under one sequence header and handed on with another would be decoded with the wrong
tools, so a unit that changes the header after a frame is dropped whole. Neither driver tried
adds film grain correctly (NVIDIA's offers no profile with it, AMD's goes wrong with it), so
frames are put out as decoded, with the count saying where grain was left out.

Date: 2026-12-09
