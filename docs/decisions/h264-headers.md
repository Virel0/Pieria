Decision: Pieria reads H.264's sequence and picture parameter sets in full (ITU-T H.264, clauses
7.3.2 and 7.4.2, and annex E), as a decoder needs them when it hands slices to a GPU: Vulkan
Video and VA-API leave bitstream parsing to the application. The structures keep the syntax
elements' names and values, as those APIs take them; scaling matrices come with the fall-back
rules of table 7-2 applied, in the order the bitstream codes them.
- Values a decoder relies on are checked against the ranges clause 7.4 gives them, and a
  parameter set outside them is refused: IDs, chroma format, bit depths up to 14, frame number
  and order count lengths up to 16 bits, 16 reference frames, 32 default active references,
  scaling list deltas, initial QPs and chroma QP offsets, slice group maps that fit the
  picture.
- The probe's `h264::parse_sps` reads through the same parser with the range checks off, so it
  still reports what it can read of a parameter set a decoder would refuse: such a set still
  gives the picture's size, profile and colours.
- The VUI after its timing information is read as far as it goes, as before, and the bitstream
  restriction's values aren't checked: encoders get them wrong, and a decoder caps them by the
  level anyway.
- Slice groups (Baseline and Extended only) are read with their maps, though a GPU decoder will
  refuse them, as no GPU API takes them.
- What a file can make large goes through `Limits`: the order count cycle (also at most 255),
  the picture's macroblocks and slice group IDs.

Why: GPU decoding needs every field the hardware doesn't parse itself, so the parser is the
first part of stage 3. A value left unchecked here would become an out-of-range index or an
overflow in the decoder later, so the ranges are checked once, where the data comes in. The
test streams, made by x264, were checked field by field against ffmpeg's `trace_headers`
output, used as a black box; the default scaling lists against x264's own, by giving x264 the
defaults and seeing it leave those lists out.

Date: 2026-12-08
