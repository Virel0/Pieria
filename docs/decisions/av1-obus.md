Decision: Pieria reads AV1's OBUs and sequence headers in full (AV1 Bitstream & Decoding Process
Specification, v1.0.0 with errata 1, sections 5.3 to 5.5, 6.2 to 6.4, 7.5 and annex B), as a
decoder handing tiles to a GPU needs them: Vulkan Video's AV1 decoding takes the sequence header
as `StdVideoAV1SequenceHeader` and leaves the bitstream above the tiles to the application.
- **Framing:** OBUs are split from the low overhead format (`av1::obus`), as MP4 and Matroska
  samples and `.obu` files carry them, an OBU without a size running to the end of its data, and
  from annex B's length delimited format (`av1::annex_b`): temporal units of frame units of
  OBUs, each after its length, an OBU's own `obu_size` having to agree with its `obu_length`.
  Each OBU keeps where its header and payload start, as Vulkan Video counts offsets in the
  buffer it is handed. `av1::temporal_units` splits the low overhead format at temporal
  delimiters. The number of OBUs and temporal units goes through `Limits`.
- **Sequence headers** (`av1::parse_sequence`) keep the syntax elements' names and values, with
  the values a reduced still picture header and `color_config( )` infer filled in. Refused,
  besides the reserved profiles: a reduced still picture header without `still_picture`;
  timing or decoding ticks of zero; `num_ticks_per_picture_minus_1` of 2^32 - 1; two operating
  points with the same `operating_point_idc`; the levels 6.4.1 reserves (24 to 30); the
  identity matrix with subsampled chroma.
- **Operating points:** the decoder's choice (`choose_operating_point( )`) is the first the
  sequence header lists, as 6.4.1 asks decoders to prefer; the decoding of layers comes with
  the frame headers.
- The probe's `av1::parse_sequence_header` reads through the same parser with those range
  checks off, so it still reports what it can of a header a decoder would refuse, as before.

Why: GPU decoding needs every field the hardware doesn't parse itself, and a value left
unchecked here would become an out-of-range index later, so the ranges are checked once, where
the data comes in. Twelve test streams made by SVT-AV1 (through ffmpeg, as a black box) were
read OBU by OBU and every field compared with ffmpeg's `trace_headers` output: the OBU headers,
and sequence headers of the Main profile at 8 and 10 bits, with display delays, a reduced still
picture header, and timing information that ffmpeg's `av1_metadata` filter added. Annex B was
checked by rewriting those streams in it: ffmpeg's annex B reader decodes them to the same
frames. Decoder model information, 4:4:4, 4:2:2, 12 bits and monochrome, which SVT-AV1 doesn't
write, are checked against headers built bit by bit from the specification's syntax.

Date: 2026-12-09
