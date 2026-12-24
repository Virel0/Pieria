Decision: Pieria reads AV1 frame headers in full (AV1 specification, sections 5.9 and 6.8, the
uncompressed header of a frame header OBU or frame OBU), against the sequence header in force
and the eight reference slots, as Vulkan Video's `StdVideoDecodeAV1PictureInfo` and its parts
take them, and keeps the slots as 7.20 and 7.21 update and load them (`av1::Refs`).
- **Fields** keep the syntax elements' names and values, with what the semantics derive beside
  them: `OrderHints`, `RefFrameSignBias`, `SkipModeFrame`, `LosslessArray`, `CodedLossless`,
  `AllLossless`, the frame's size after superres, `MiCols` and `MiRows`, each tile's start in
  4x4 blocks and size in superblocks (worked out for uniform spacing too, as
  `StdVideoAV1TileInfo` takes them), `FrameRestorationType` and `LoopRestorationSize`.
  `ref_frame_idx` is set by 7.8's process when `frame_refs_short_signaling` is set.
- **What a frame keeps from another:** segmentation features, loop filter deltas and the global
  motion parameters each is predicted from come from the primary reference frame, or from
  `setup_past_independence` without one; `update_grain` 0 loads the film grain parameters of a
  reference frame, keeping the seed sent. A header loaded that way holds `apply_grain` as sent:
  a frame without grain left all its points zero, so loading from it adds no grain either way.
- **The slots** keep what 7.20 lists (sizes, frame type, order hints, global motion, loop filter
  deltas, segmentation, film grain, frame ID) and what Vulkan Video's
  `StdVideoDecodeAV1ReferenceInfo` takes besides. A shown key frame invalidates every slot
  before refreshing them all. In error resilient mode, a slot whose sent `ref_order_hint`
  disagrees is no longer valid and takes the hint sent, as annex C recommends; frame IDs mark
  slots too far back as invalid (5.9.4). `show_existing_frame` of a key frame loads it (7.21)
  and stores it in every slot, after which it may not be shown again.
- **Values as the semantics use them:** a CDEF secondary strength coded 3 is kept as 4, and
  `force_integer_mv` of an intra frame is 1 whatever was sent.
- **Refused,** besides values outside their syntax: a reference, primary reference or frame
  shown that names a slot without a valid frame; a frame shown again that isn't showable; a
  reference of another bit depth or subsampling, or too different in size to scale (6.8.6);
  short signaling of a frame that isn't before the current one (7.8); a reference whose frame ID
  isn't the expected one; a `current_frame_id` equal to or too far from the last; frame IDs of
  more than 16 bits; an intra-only frame refreshing every slot; a frame larger than the
  sequence's largest, sent or taken from a reference, unless `Stream::larger_frames` asks for
  them: SVT-AV1 writes such frames with superres, and the processor decoder takes them, while a
  GPU's pictures are made at the sequence's largest size; tile layouts beyond 64 columns or rows,
  or larger tiles than 6.8.14 allows, or a `context_update_tile_id` past the last tile;
  quantizer deltas in a lossless frame; more film grain points than allowed, points that don't
  rise, 4:2:0 grain on one chroma plane only, or grain loaded from a frame that isn't a
  reference.

Why: Vulkan Video decodes tiles but takes every field of the frame header from the application,
and the state a frame inherits lives in the slots the application keeps. Every field of the 193
frame headers of twelve SVT-AV1 streams was compared with ffmpeg's `trace_headers` output: key,
inter, intra-only and switch frames, hidden frames shown later, error resilient mode with every
slot's order hint, sizes from a reference, superres, segmentation, uniform tiles, loop
restoration, CDEF, delta quantizers, global motion, and 10-bit film grain. ffmpeg prints global
motion parameters as their subexponential codes, which the test works out from the parameters
read and their prediction. What SVT-AV1 never writes was checked by rewriting its streams:
uniform tiles rewritten as explicit sizes (35 frames of three streams) decode in ffmpeg to the
same frames as the originals; for short signaling, the same streams with each inter frame's
references sent short and sent in full as 7.8 gives them here decode to the same frames as each
other, though most fall into decoding errors after the first reference that changed (all 16
frames of one stream with ten such frames decode). Loop filter delta updates, delta loop
filters, frame IDs, a decoder model's times, and film grain loaded from a reference are checked
against headers built bit by bit.

Date: 2026-12-09
