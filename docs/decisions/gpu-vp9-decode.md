Decision: VP9 is read for GPU decoding by a front end of Pieria's own, written from the VP9
Bitstream & Decoding Process Specification v0.7 (the WebM project's free draft of 2017-02-22)
alone: `pieria_headers::vp9` reads superframes, every frame's uncompressed header and its
compressed header's syntax, and keeps what persists from frame to frame;
`pieria_gpu::decode::vp9::Stream` turns each frame into a job for a GPU decoder.

- **Superframes** (annex B): a chunk whose last byte is a superframe marker and whose index
  starts with the same byte is split by the index; each frame size is read little endian, which
  the draft leaves unsaid (it writes `f(SzBytes)`) and libvpx's streams show
  (docs/observations/vp9-superframes.md). An index whose frames don't fit before it, or that
  lists an empty frame, drops the chunk.
- **Headers:** the uncompressed header in full (6.2), checked as a decoder must: the frame
  marker, sync code, reserved bits, trailing bits, sRGB only in profiles 1 and 3, references of
  the frame's profile, bit depth, subsampling and colour space (7.2), at least one reference the
  frame may be scaled from
  (7.2.5), `tile_cols_log2` at most 6, and a compressed header of at least a byte. The
  compressed header is read with the boolean decoder (9.2) for its syntax (6.3): the marker bit,
  every probability update, and zero padding to its end; the transform and reference modes are
  kept. Each tile but the last must fit after its size, and a tile with blocks must have a byte.
  A frame that fails any of these is dropped before it reaches a driver.
- **Losses:** a dropped frame, or a chunk whose superframe index doesn't fit, may have refreshed
  reference slots, changed the loop filter deltas or segmentation features, or updated a
  probability context or the segmentation map that the decoder keeps; none of that can be known
  or undone. So every reference slot is emptied and every frame up to the next key frame is
  dropped too, counted as missing references; a key frame refreshes every slot and resets the
  rest. Emptying only the slots a lost frame names would still let later frames decode against
  stale deltas, features, contexts or map without anything saying so. Decoders of other codecs
  decode on after a loss and count it; VP9's carried state makes that unsound here, so Pieria
  drops rather than put out pictures it knows may be wrong.
- **Probabilities:** not kept. VA-API and NVDEC take the frame's bytes with the compressed header
  in them and `frame_context_idx`, `reset_frame_context` and `refresh_frame_context` as values;
  their picture parameters have no field for a probability but the segmentation map's, so they
  keep the four frame contexts, apply the updates and adapt the probabilities themselves. Pieria
  reads the updates and passes over their values: no default tables, no adaptation.
- **`frame_context_idx`** is set to 0 for an intra or error resilient frame once
  `setup_past_independence` has run, as 6.2 does, and that is what decoders are given; the coded
  value is kept beside it (`coded_frame_context_idx`). An intra-only frame with
  `reset_frame_context` 2 resets the coded context and decodes with context 0, which one index
  can't tell a decoder; no stream at hand has one.
- **What persists** (7.2): the loop filter's reference and mode deltas, and the segmentation
  features with `segmentation_abs_or_delta_update`, are carried from frame to frame and reset by
  `setup_past_independence`, which also clears `ref_frame_sign_bias`; each header holds the
  values in force, so a decoder that takes them as values needs no state of its own. The tree and
  prediction probabilities of the segmentation map are 255 where the frame doesn't code them.
  The colour configuration of the last key frame or intra-only frame applies to the inter frames
  after it; a profile 0 intra-only frame sets BT.601, 4:2:0 and 8 bits and leaves `color_range`
  as it was, which 6.2 doesn't set. Each reference slot keeps its frame's size, subsampling and
  bit depth (8.10), and its profile and colour space for the check above.
- **Quantizer and loop filter values** per segment, for decoders that take them as values:
  `get_qindex`, `dc_q` and `ac_q` (8.6.1) at 8 and 10 bits, and `LvlLookup` (8.8.1). Step 3 of
  8.8.1 names `loop_filter_delta_update` where only `loop_filter_delta_enabled` changes anything,
  as step 4 overwrites every entry; a frame with `loop_filter_level` 0 isn't filtered (8.1), so
  its levels are all 0; the one entry 8.8.1 leaves unset, intra with the second mode delta, is
  the segment's level.
- **Slots and output:** nine slots, one per reference slot and one for the frame decoded; each
  frame goes in the lowest slot no reference slot holds. A frame shown is put out straight after
  it is decoded; a hidden frame (`show_frame` 0) is decoded and not put out;
  `show_existing_frame` puts out the slot a reference slot holds again. Frames before the first
  key frame are skipped.
- **What the GPU path takes:** profile 0 (8-bit 4:2:0) and profile 2 at 10 bits; profiles 1 and
  3 and 12 bits are refused as the first frame needing them comes. A job's
  `coded_extent` is the largest frame so far, its crop the frame's own size, so a decoder can tell
  a frame larger than its session.

- **VA-API** (`Vaapi::vp9_decoder`): `VADecPictureParameterBufferVP9` with the surfaces of all
  eight reference slots and the three references as indexes into them, and one
  `VASliceParameterBufferVP9` covering the whole frame, with each segment's reference and skip
  features, loop filter levels and quantizers (only the first segment's without segmentation),
  translated from libva 2.24.1's `va/va_dec_vp9.h` with sizes and offsets checked at build time
  against a C compiler's. The frame's bytes go in whole; `frame_header_length_in_bytes` is the
  uncompressed header's length and `first_partition_size` the compressed header's.
- **NVDEC** (`pieria_nvenc::nvdec::Vp9Decoder`): `CUVIDVP9PICPARAMS` from nv-codec-headers
  n12.1.14.1's `dynlink_cuviddec.h`, the frame's bytes as one slice at offset 0. Its fields
  aren't described there beyond their names, so they take what the names say: the references'
  surfaces (`LastRefIdx`, `GoldenRefIdx`, `AltRefIdx`, and `activeRefIdx` likewise),
  `frameTagSize` the uncompressed header's length, `offsetToDctParts` the compressed header's,
  `qpYAc` `base_q_idx` and `qpYDc`, `qpChDc`, `qpChAc` the three deltas, the loop filter deltas
  as their two's complement.
- **Vulkan Video** (`Gpu::vp9_decoder`): `VK_KHR_video_decode_vp9`, its structures and the
  standard ones (`vulkan_video_codec_vp9std.h`, `vulkan_video_codec_vp9std_decode.h`) translated
  from Vulkan-Headers `vulkan-sdk-1.4.370.0` with sizes and offsets checked at build time against
  a C compiler's. A device must offer the `videoDecodeVP9` feature, which is enabled with the
  extension. `StdVideoDecodeVP9PictureInfo` takes the uncompressed header's values, the colour
  configuration, the loop filter and the segmentation as in force for the frame; the frame's
  bytes go in whole, with the offsets of its compressed header (after the uncompressed header)
  and its tiles (after both). The driver keeps the probability contexts, the segmentation map
  and the previous frame's motion vectors, so `UsePrevFrameMvs` is worked out as 7.2.6 says
  from the frame decoded before: the same size, shown, and this frame neither intra nor error
  resilient. The structure has a mask of which loop filter deltas the frame updates beside the
  deltas; as the deltas given are those in force, a frame that updates any is given every bit
  set, which leaves each delta as the frame's own updates would, and a frame that updates none
  is given none. VP9 has no session parameters and no structure for a DPB slot: the frame's slot
  is the setup slot, and each slot `LAST_FRAME`, `GOLDEN_FRAME` and `ALTREF_FRAME` name is bound
  once, at the size of the frame last decoded into it. Each decode's result status is read, as
  for AV1, and a decode the driver doesn't report complete stops the decoder. Before anything
  reaches the driver, refused with status 4: a frame or reference outside the device's sizes or
  the session's pictures; a frame naming any reference it may not be scaled from (7.2.5 bounds
  each at twice the frame's size and a sixteenth; `pieria-headers` asks it of one, but Vulkan
  Video is given all three); an intra-only or error resilient frame with `reset_frame_context`
  2 and a coded `frame_context_idx` other than 0, as the structure has one index for the
  context reset and the one decoded with; and, after `show_existing_frame`, an inter frame of
  the last decoded frame's size that isn't error resilient, as 7.2.6 leaves a frame shown
  again out of `UsePrevFrameMvs` and whether drivers do isn't known here. Its pictures
  go through the picture shader and burn-in as the other codecs' do (colour below).
- **Sizes and formats:** a key frame refreshes every reference slot, so at a key frame the
  session open doesn't decode (another size for NVDEC, a larger one for VA-API, another bit
  depth or profile for either) is closed and one made for it, after the frames already handed
  on are waited for. Between key frames, VA-API decodes a frame of any size up to its pictures',
  smaller ones among them; a larger frame, or under NVDEC a frame of another size or format, is
  refused (status 4): NVDEC puts frames of another size out scaled (nvdec.md), and a larger frame
  through VA-API would need larger pictures with the references copied into them. Vulkan Video
  sizes its session for the first frame and doesn't make it again: a later frame of that size or
  smaller is decoded, a larger one or another bit depth or profile refused (status 4). A stream from
  libvpx through ffmpeg changes size only at key frames.
- **Inputs:** IVF whose header names VP9 (`VP90`), and VP9 in Matroska, WebM or MP4, each frame
  or superframe whole (`pieria_remux::Elementary`).
- **Choosing:** `gpu-decode`, `transcode`, `trickplay` and `black-frames` decode VP9 through
  the interface `--api vulkan`, `vaapi` or `nvdec` names, and under `auto` only through a driver every frame tried was seen to decode
  exactly through: Vulkan Video on a device whose driver is NVIDIA's own
  (`nvidia-proprietary`; Mesa's NVK on the same GPUs wasn't checked) and offers VP9's decoding,
  first, as Vulkan Video comes first for the other codecs; else, with no `--device` (which
  numbers Vulkan's devices), VA-API on a render node whose driver is Intel's iHD and lists VP9
  decoding; else, with no `--device`, the processor decodes it (`vp9-cpu-path.md`, decided
  2026-12-28; it was refused with status 4 before). Intel's Vulkan driver, which offers VP9 only behind
  a debug switch, AMD's, which doesn't offer it, and AMD's and Intel's older (i965) VA-API
  drivers, which weren't checked, are never chosen. Where pictures are processed, `auto` takes such
  an NVIDIA device; `transcode` else has Intel's driver resize the pictures and change their bit
  depth, as it does H.264's and H.265's, for an encoder that takes them there, and leaves
  everything else to the processor (`vp9-cpu-path.md`). NVDEC isn't chosen for
  VP9 and takes no VP9 stream over; only AV1 is handed to it by itself. `--api cpu` refuses VP9
  (status 4). Decided: `auto` chooses an interface for VP9 among the drivers measured exact,
  rather than leaving VP9 to ffmpeg until every interface Pieria could choose from had been
  seen to decode it exactly, because every frame of every stream tried matched through each
  driver it can pick, and the drivers not measured are never picked.
- **Colour, for the picture shader and burn-in:** the colour configuration in force for each
  frame decoded (6.2, 7.2.2), read from the frames as they go to the decoder: `color_range`
  as the range, and `color_space` as H.273's matrix (CS_BT_601 and CS_SMPTE_170 6, CS_BT_709 1,
  CS_SMPTE_240 7, CS_BT_2020 9, CS_RGB 0). VP9 carries no primaries or transfer, so those come
  from the container's colour description where the file has one (Matroska's `Colour`, MP4's
  `colr` or else `vpcC`, as the probe reads them), and so does the matrix where `color_space` is
  CS_UNKNOWN (which 7.2.2 says is signalled outside the bitstream) or reserved, and BT.2020's
  constant luminance, which 7.2.2's note leaves to the container and otherwise takes as
  non-constant.
  Without the container's word a stream isn't PQ or HLG, so tone mapping is refused (status 4).
  Chroma siting is type 0, as VP9 says nothing of it. The light tone mapping takes, which H.265
  and AV1 carry in their streams, comes from the container for VP9: from Matroska's `Colour`
  element, the mastering display's `LuminanceMax` and `LuminanceMin` (`MasteringMetadata`) and
  `MaxCLL`, or from MP4's `mdcv` and `clli` boxes, or `SmDm` and `CoLL`, whichever come first
  (docs/observations/vp9-in-mp4.md), each as H.265's SEI messages give theirs; `MaxFALL` isn't
  taken, as for every codec. The container's own colour description is what the frames' colour is
  completed from, not the probe's, which has the first frame's matrix and range in it.
  `transcode` takes the source's bit depth from Matroska's `BitsPerChannel` where it is given,
  else from the header of the first frame from where it starts, rather than the probe's (the
  file's first frame alone), so an 8-bit stream needs no processing and may go through VA-API;
  and it tags its output with the container's own colour description, not the probe's; the
  stills (`trickplay`, `black-frames`) take their range and matrix from it too. In MP4 the
  container's range is `vpcC`'s, as `colr`'s isn't read. Taking the probe's values there would tag
  a file whose container says nothing with its frames' matrix and range (and change the stills'
  luma), and take a file whose first frame doesn't read as 8 bits: both are left undecided.

Why: Melete converts the VP9 trailers it fetches to HEVC with ffmpeg, so Pieria needs to decode
VP9 to stand in for it, and the GPUs at hand decode VP9: through Intel's VA-API driver, and
NVIDIA's NVDEC and Vulkan Video. The
specification is free, so the front end is written from it, as AV1's and VC-1's were. Both
interfaces keep VP9's probability contexts themselves, so the parts of the specification that
only a decoder of the tiles needs (default tables, adaptation, the tile syntax) are left for a
CPU decoder, if one is ever written. Each check above keeps a frame a decoder of the
specification would refuse away from a driver. The front end was checked against ffmpeg's
`trace_headers` filter, a black box, on every frame of the committed test streams. Through
Intel's VA-API driver, through NVDEC and through NVIDIA's Vulkan Video driver, every frame of
every stream tried matched ffmpeg's software decoder (docs/observations/vaapi-vp9-decode.md,
nvdec-vp9-decode.md, vulkan-vp9-decode.md), faster and with less CPU. So `auto` may pick
those drivers and no others: Intel's Vulkan driver offers VP9 decoding only behind a debug
switch, AMD's not at all (docs/observations/vulkan-video-capabilities.md), and AMD's VA-API
driver wasn't tried. `transcode` and the stills were then run on the test streams through each
picked driver against ffmpeg (docs/observations/gpu-vp9-transcode-stills.md). The streams tried
had no intra-only frames, `show_existing_frame` or changes of size.

Date: 2026-12-18
