Decision: Pieria decodes AV1 on a GPU through Vulkan Video (`VK_KHR_video_decode_av1`), with the
reference state kept on the CPU by `pieria-headers`' `av1::Stream` (av1-stream.md), the way it
decodes H.264 and H.265 (gpu-h264-decode.md, gpu-hevc-decode.md). A front end with no Vulkan in
it (`pieria_gpu::decode::av1::Stream`) turns each temporal unit into steps: decode a frame into
a slot, or read a slot's frame out as the next shown.

- **What is decoded:** the Main profile, 4:2:0, 8 bits decoded as NV12 pictures and 10 bits as
  P010, frames of any size the device takes, odd sizes included (their chroma rounded up, as
  ffmpeg puts them out). Superres, frames that change size against scaled references,
  intra-only and switch frames, uniform and explicit tiles, and frames shown again by
  `show_existing_frame` are all decoded; showing a frame again needs no work on the GPU, and a
  key frame shown again leaves the slots as `av1::Stream` says.
- **Refused, with the reason (exit status 4 from the command line):** the High and Professional
  profiles, monochrome, 4:2:2, 4:4:4 and 12 bits, whatever a driver lists (drivers list
  profiles they can't deliver, vulkan-video-capabilities.md); an operating point of several
  spatial layers (av1-stream.md); a later sequence of another profile or bit depth, or with a
  larger largest frame than the session was opened for; a frame smaller than the device's
  smallest, or larger than the session's pictures. Tile list OBUs, which only large scale tile
  decoding uses, are passed over, as `av1::Stream` passes them.
- **Film grain is never added:** frames are put out as decoded, and `Stats::grain_left_out`
  (`grain_left_out` in the command's summary) counts those shown whose header asks for grain.
  The session's profile never sets `filmGrainSupport`.
- **Units the front end drops:** one `av1::Stream` refuses as unreadable, and one whose sequence
  header changes after a frame header in it (a new coded video sequence starts a temporal unit,
  7.5), though not one that changes only its decoder model parameters, which `av1::Stream`
  keeps in the sequence; `Stats::dropped_pictures` counts both. A frame shown from a slot nothing was decoded into
  is dropped too. A unit going past the limits, or a stream the GPU path doesn't decode, stops
  the decoder.
- **Sessions:** opened when the first frame comes, sized for the sequence's largest frame
  (`max_frame_width_minus_1` and `max_frame_height_minus_1`); where that is past the device's
  largest, or a picture of it past `Limits::max_allocation`, for the first frame instead, as one
  encoder writes 16384x8704 for 1080p frames, and a few bytes of stream mustn't size every
  buffer for the largest frame AV1 allows.
  Nine slots (one for each reference slot, and the frame being decoded) and seven active
  references. The session parameters hold the sequence header; one that changes gets new
  parameters once the GPU is idle, as AV1's can't be updated. Every frame is set up as a
  reference in its slot, stored or not: AMD's driver crashed decoding a frame without one.
- **What a decode is given:** the frame's OBUs from its frame header OBU or frame OBU to its last
  tile's last byte, the header at offset 0, and each tile's offset and size in them; the frame
  header's values as `StdVideoDecodeAV1PictureInfo` takes them; each slot `ref_frame_idx` names,
  once, with the frame type, order hint, saved order hints, sign biases (bit i for reference
  frame i), `disable_frame_end_update_cdf` and `segmentation_enabled` of the frame in it, and the
  seven names mapped to those slots (none for an intra frame). Three values are given otherwise
  than AV1's syntax gives them, as both drivers decode only so: each tile's first column and row
  in superblocks, not in 4x4 blocks (the last entry, the frame's end, rounded up to the
  superblock holding it); `LoopRestorationSize` as the unit's base 2 logarithm less
  5; and a CDEF secondary strength as coded (3, where 5.9.19 makes it 4).
- **Decode status:** an AV1 decode reports its status in a result status query where the decode
  queue family answers them; a decode whose status isn't `VK_QUERY_RESULT_STATUS_COMPLETE_KHR`
  stops the decoder with an error (exit status 5) before any picture copied after it is handed
  on.
- **Untrusted input:** each unit's OBUs and each frame's tiles go through `Limits`; before
  anything reaches the driver, the slot, references and names are checked against the session's
  9 slots and 7 references, each frame's size and its references' against the session's
  pictures and the device's smallest, and the tiles against AV1's 64 columns and rows, the
  frame's layout, its bitstream and Vulkan's 32-bit offsets. The front end is fuzzed
  (`av1_decode`).

Why: Vulkan Video decodes a frame's tiles but takes the reference frames as slots with their
state from the application, and leaves output to it, which `av1::Stream` already keeps. AV1
decoding is exact, so every frame was checked against ffmpeg's libdav1d decoder, as a black box,
byte for byte: on NVIDIA's and AMD's drivers every frame of every stream matched, but for
NVIDIA's failures below (docs/observations/vulkan-av1-decode.md). Film grain synthesis is exact
too, but no driver here adds it correctly: NVIDIA's (580) offers no profile with film grain, and
AMD's (Mesa 25.2.8) offers one but then decodes the 10th frame and every 9th after it wrongly,
where the same profile with grain left out decodes every frame exactly. Putting every frame out
as decoded keeps one behaviour on every device, and the counts say where grain was left out; it
can be added on the CPU (7.18.3) or kept as parameters for an encoder. NVIDIA's driver fails some
frames of streams with eight or more tiles and puts a reference out in their place, and the
result status query is the one sign of it; stopping lets a host decode the stream another way
instead of showing wrong pictures. On NVIDIA that way is NVDEC (nvdec.md): `pieria gpu-decode`
decodes the stream again from its start through NVDEC and passes over the frames already
written (owner, 2026-12-10: Vulkan Video first, NVDEC as the fallback).

Date: 2026-12-09
