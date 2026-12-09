Decision: Pieria reads H.264's sequence and picture parameter sets in full, slice headers up
to the slice data, and picture order counts (ITU-T H.264, clauses 7.3, 7.4 and 8.2.1), as a
decoder needs them when it hands slices to a GPU: Vulkan Video and VA-API leave bitstream
parsing to the application. The structures keep the syntax elements' names and values, as
those APIs take them; scaling matrices come with the fall-back rules of table 7-2 applied, in
the order the bitstream codes them. A slice header also gives where its slice data starts, in
bits from its NAL unit's header byte with emulation prevention bytes taken out, as VA-API's
`slice_data_bit_offset` counts them.
- Values a decoder relies on are checked against the ranges clause 7.4 gives them, and a
  parameter set or slice outside them is refused: IDs, chroma format, bit depths up to 14, frame
  number and order count lengths up to 16 bits, 16 reference frames, scaling list deltas, QPs
  and chroma QP offsets, 32 default active references and 15 active in a frame (31 in a field),
  weights and offsets, list modifications (no more than the list's references, differences
  below `MaxPicNum`), memory management operations 1 to 6 with their differences, long-term
  indices and numbers, deblocking offsets, slice group maps that fit the picture.
- A slice header holds at most 67 memory management operations. H.264 gives no count, but
  operations 1 to 3 each act on one of at most 32 reference fields, each at most twice, and 4,
  5 and 6 each set something once. With that and the other ranges, a header stays below 2^16
  bits, so where its data starts fits VA-API's 16-bit offset.
- A picture parameter set's meaning depends on the sequence parameter set it names, so when a
  sequence parameter set with the same ID changes, the picture parameter sets naming it must be
  read again under the new one.
- The probe's `h264::parse_sps` reads through the same parser with the range checks off, so it
  still reports what it can read of a parameter set a decoder would refuse: such a set still
  gives the picture's size, profile and colours.
- The VUI after its timing information is read as far as it goes, as before, and the bitstream
  restriction's values aren't checked: encoders get them wrong, and a decoder caps them by the
  level anyway.
- Slice groups (Baseline and Extended only) are read with their maps, though a GPU decoder will
  refuse them, as no GPU API takes them. NAL unit types other than 1 and 5 (data partitions,
  SVC and MVC slices) aren't read as slices.
- What a file can make large goes through `Limits`: the order count cycle (also at most 255),
  the picture's macroblocks, slice group IDs, and memory management operations.
- Picture order counts are a small state type of their own, given each picture's first slice
  header. Frames inferred for gaps in `frame_num` aren't counted: that and reference list
  construction belong to the decoded picture buffer, which comes next.

Why: GPU decoding needs every field the hardware doesn't parse itself, so the parser is the
first part of stage 3. A value left unchecked here would become an out-of-range index or an
overflow in the decoder later, so the ranges are checked once, where the data comes in. The
test streams, made by x264, were checked field by field against ffmpeg's `trace_headers`
output, used as a black box; the default scaling lists against x264's own, by giving x264 the
defaults and seeing it leave those lists out.

Date: 2026-12-08
