Decision: Pieria reads HEVC's video, sequence and picture parameter sets in full (ITU-T H.265,
edition 01/2026, clauses 7.3 and 7.4 and annex E), as a decoder needs them when it hands slices
to a GPU: Vulkan Video and VA-API leave bitstream parsing to the application. The structures
keep the syntax elements' names and values, as those APIs take them, with the values the
semantics infer filled in: each sub-layer's buffering, and the short-term reference picture
sets' pictures as 7.4.8 derives them, beside the syntax of a set predicted from another.
Scaling lists come after prediction and defaults, in the order the bitstream codes them (the
up-right diagonal scan), as `StdVideoH265ScalingLists` and VA-API take them.
- Values are checked against the ranges clause 7.4 gives them, and a parameter set outside them
  is refused: IDs, sub-layers, chroma format, bit depths up to 16, order count LSBs up to 16
  bits, buffering (at most 16 pictures, reorder within it, not falling from one sub-layer to the
  next), block sizes and depths against each other, a picture size that is a whole number of
  coding blocks, the conformance window, PCM depths and sizes, scaling list predictions and
  factors, 64 short-term sets and 32 long-term pictures, VUI and HRD values, QPs and chroma QP
  offsets, 15 default active references, deblocking offsets, merge level, and the range
  extensions' values.
- Refused besides, though H.265 alone allows them: coding tree blocks other than 16x16 to
  64x64, which every profile of annex A requires; more than 20 tile columns or 22 tile rows,
  the most table A.8 allows any level and what Vulkan Video's arrays hold; a short-term set of
  more pictures than its sequence buffers (`sps_max_dec_pic_buffering_minus1`), or reaching
  further than 2^15 pictures either way. A set given in full steps at most 2^15 from one
  picture to the next, but a chain of predicted sets can reach any distance, which Vulkan
  Video's 16-bit steps can't carry and which H.265's limit on order count differences (8.3.1)
  makes useless.
- Only the base layer is read: a parameter set of another layer is refused, as a decoder of
  the base layer drops those units (7.4.2.2). The range extensions are read; the sequence
  parameter set's multilayer extension (one flag) too. The 3D and screen content coding
  extensions, and the picture parameter set's multilayer extension, are refused; data flagged
  by the extension bits after them is passed over, as H.265 says, and so is the video
  parameter set's extension.
- `num_extra_slice_header_bits` may be anything from 0 to 7: H.265 asks decoders to allow
  any value.
- A picture parameter set's meaning depends on the sequence parameter set it names, so when a
  sequence parameter set with the same ID changes, the picture parameter sets naming it must be
  read again under the new one.
- The probe's `hevc::parse_sps` reads through the same parser with the range checks off, so it
  still reports what it can of a set a decoder would refuse, and keeps what it read when the
  VUI goes wrong after its colour description, as it stopped there before. A few checks stay
  on, where the reader couldn't go on soundly: a NAL header with its forbidden bit set or a
  temporal ID plus one of 0, scaling list values outside their ranges or predicted from past
  the first list, a latency past 32 bits, and short-term sets reaching past ±2^15.
- Slice segment headers are read up to their slice data (7.3.6), with each segment's address,
  the slice's own short-term set and its size in bits (Vulkan Video's
  `NumBitsForSTRefPicSetInSlice`), long-term pictures, list modifications, the collocated
  picture, prediction weights, QPs, deblocking, entry points and the header extension, which
  is passed over. A dependent slice segment takes the fields it doesn't send from the
  independent segment its slice starts with, which the caller hands it. Where the slice data
  starts is given twice: in bits of the RBSP from the NAL unit's first header byte, and in
  bytes of the NAL unit as stored, emulation prevention bytes included, as VA-API's
  `slice_data_byte_offset` counts it. Refused besides the ranges 7.4.7 gives: an inter slice
  in an IRAP picture or a sub-layer without room for references, or with no picture of its
  set to refer to (`NumPicTotalCurr` 0); more long-term and short-term pictures together than
  the highest sub-layer's buffer (a lower sub-layer's picture may keep higher ones' pictures);
  a dependent slice segment naming another picture parameter set than its slice; more entry points than tiles, rows or both allow; a header whose
  alignment bit isn't 1. Every entry of a weight table may send weights: the case where one
  wouldn't, a reference with the current picture's order count, needs the screen content
  coding extension or another layer, both refused before.
- What a file can make large goes through `Limits`: the picture's smallest coding blocks, the
  video parameter set's layer sets and HRDs, and a slice's entry points.

Why: GPU decoding needs every field the hardware doesn't parse itself. A value left unchecked
here would become an out-of-range index or an overflow later, so the ranges are checked once,
where the data comes in. The test streams, made by x265, were checked field by field against
ffmpeg's `trace_headers` output, used as a black box, and the scaling lists against the lists
x265 was given; the slice headers too, with where each one's data starts. x265 was seen to send
a 32x32 inter list as a prediction from three lists back when it equals the intra one, which
H.265 doesn't allow: ffmpeg refuses such a stream, and so does Pieria. Its second pass, which
puts the short-term sets in the sequence parameter set, repeats that set without them at the
next GOP while the slices still name them, which both refuse too.

Date: 2026-12-09
