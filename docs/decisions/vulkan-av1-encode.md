Decision: The Vulkan Video encoder (`gpu-encode-segments.md`) also encodes AV1, Main profile,
4:2:0, from NV12 at 8 bits and P010 at 10 (`encode::Codec::{Av1, Av1_10}`), through
`VK_KHR_video_encode_av1`, with the same segments, queues, slots, rate control modes (constant
quantizer index, CBR, VBR) and checks as its H.264 and H.265. The extension's structures and
`vulkan_video_codec_av1std_encode` 1.0.0's are Pieria's own (`vulkan-bindings.md`), in
`pieria-gpu`'s `vulkan/encoder/av1/ffi.rs`, their sizes and offsets checked at build time.

- **Frames:** a key frame, then inter frames each predicted from the key frame alone: every
  one of the seven reference names reads it (`ref_frame_idx` all 0), each name the driver takes
  is bound to its DPB slot, and an inter frame refreshes no reference frame, so no frame is ever
  predicted from an inter frame. The DPB has two slots: the key frame's, and one the inter
  frames are reconstructed into and dropped from. Every frame after the key frame takes its CDFs
  from it (`primary_ref_frame` 0). Order hints are 8 bits, the frame's place in its segment,
  and a segment holds at most 128 frames (a longer `--gop` is refused, status 2):
  `get_relative_dist` with 8-bit hints puts a frame 128 or more after the key frame before it,
  so the key frame would read as a future frame. Rate control is told of a regular group of
  pictures and no reference pattern, as neither the flat nor the dyadic one describes frames
  that all read the key frame.
  Frames are coded at the picture's own size, as AV1 codes any size; pictures and references
  are allocated in whole macroblocks and the device's granularity, filled from the picture's
  edges. A driver whose `codedPictureAlignment` would enlarge the frames is refused (exit status
  4), as a stream of larger frames isn't the one asked for.
- **Sequence header:** Pieria asks for Main profile, colours unspecified, studio swing, frames of
  the picture's size only, no timing information (the containers' timestamps rule), one operating
  point at the lowest level of the AV1 specification's annex A (tables A.1 and A.2) that the
  picture size, frame rate and peak bitrate fit, Main tier, no higher than the driver's; the
  session is created with that level as its bound. Under a constant quantizer the bitrate is
  the most the level itself lets frames take (their uncompressed size over the level's least
  compression ratio, `MainCR` times the speed adjustment and at least 0.8, plus 128 bytes,
  times the frame rate); where no level's `MainMbps` holds that, the highest level that holds
  the rest, as a stream of unknown bitrate may claim. So 352 x 288 at 25 frames a second claims
  5.2, and 1080p at 30 the highest the device offers up to 6.3. H.264's and H.265's levels
  still count a constant QP's bitrate as zero, as `gpu-encode-segments.md` and
  `vulkan-h265-encode.md` have it; that is to change the same way. It offers the tools a driver chooses per frame
  (filter intra, the intra edge filter, motion vectors from references, CDEF, loop restoration)
  and no film grain, superres, frame IDs or screen content tools. Superblocks are 64 x 64 unless
  the driver offers only 128.
- **Checked before anything is recorded:** every frame's plan (`encode::av1::check_frame`): its
  slots within the session's two, the reference not the frame's own slot, `ref_frame_idx`
  within the eight reference frames, a key frame naming no reference and refreshing all, an
  inter frame reading the key frame alone, through names the driver takes for single reference
  prediction (`singleReferenceNameMask`), each naming a reference frame that holds it,
  refreshing none, its primary reference frame one of them, and a constant quantizer index
  within the driver's `minQIndex` to `maxQIndex`. No segmentation, OBU extension headers,
  CDF-only references or tile layout are given; the driver chooses the tiles, and writes its own
  loop filter levels, interpolation filters and compound prediction whatever it's given.
- **What the driver writes is checked:** its sequence header (from
  `vkGetEncodedVideoSessionParametersKHR`) must be one OBU with its size, keeping every value the
  Vulkan specification forbids a driver to change (profile, still pictures, timing, frame IDs,
  order hints, film grain, colour configuration, the operating point and its level) and the
  frame size; it may change the tools, and the summary says when it did. Each frame's OBUs must
  be a frame, or a frame header and tile groups, with metadata or padding, each with its size;
  Pieria writes every temporal unit's temporal delimiter and, before each key frame, the
  sequence header the driver encoded. Every unit is read with `pieria-headers`' AV1 stream
  reader from a fresh reader at each key frame: it must show one frame of the picture's size, a
  key frame at a segment's start and an inter frame after, none reading anything before its
  segment.
- `pieria gpu-encode --codec av1` (with `--pixel-format p010` for 10 bits) writes OBUs in the low
  overhead format; `--qp` is the quantizer index, 0 to 255. `--api vaapi` refuses AV1 (status
  4).

- **Not chosen by `auto`:** `gpu-encode` encodes AV1 only through Vulkan Video, which is its
  default interface; `transcode` and any other job choosing an encoder takes this one only when
  asked by name, until it has been proven in use.

Why: Melete asks for AV1 where a client plays it, and NVIDIA's driver offers AV1 encoding through
Vulkan by default; ash's registry predates the extension, so its structures are declared here, as
the capability report already declared the profile and capabilities. One encoder with the codec
as a parameter keeps the segments, queues and checks shared with H.264 and H.265. Frames read the
key frame alone because, on NVIDIA's driver 580, the encoder's own reconstructions of inter frames
weren't the pictures its stream decodes to: whether an inter frame read the frame before, or the
four before and the key frame as NVIDIA's own encoder arranges them, frames drifted from what
every decoder showed, by 6 to 21 dB within five frames, while frames reading the key frame alone
were exact (docs/observations/vulkan-av1-encode.md). That costs bits: about 28% more than NVENC's
AV1 at P4 for the same SSIM on a test pattern (docs/benchmarks/2026-12-16-vulkan-av1.md). A
correct stream that costs more is worth having; a smaller one that decoders show differently from
what was encoded isn't. Checking each frame's plan on the processor before recording means no
structure a driver would have to reject reaches it; reading the driver's output with the same
reader the decoders use checks its frames against the specification rather than trusting them.

Date: 2026-12-16
