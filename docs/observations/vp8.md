# What the VP8 decoder was compared with, and what the comparisons settled

`pieria-vp8` was written from the text, tables and snippets of RFC 6386, sections 1 to 19. The
source files of the reference decoder that the RFC prints in section 20 were left unread. Where
the text leaves something out or contradicts itself, two other decoders were run as black boxes on
the same streams and their samples compared: ffmpeg 9.0's own VP8 decoder and libvpx's, through
ffmpeg (`-c:v vp8` and `-c:v libvpx`).

## Streams and counts

- **The official test vectors:** all 872 pictures of the 18 streams match their MD5s.
- **Crafted:** streams of random but valid symbols from the crate's test writer: every macroblock
  mode, split vectors, both loop filters, segments, several partitions, sign biases, golden and
  alternate copies, hidden frames and new sizes at key frames. Of 300 streams of 12 frames, 296 are the
  same as libvpx's decoder gives, on one thread and on five. The other four hold vectors far outside
  the frame or coefficients that overflow. Without segments and copies, where the two decoders
  differ from each other (below), 1,000 of 1,000 are the same as ffmpeg's decoder gives. 20 streams are
  kept as tests.
- **Encoder-made:** libvpx's encoder through ffmpeg in one and two passes, good and realtime,
  one to eight partitions, versions 0 to 3, sizes down to 1x1 and odd ones.

## What the text leaves out

- **Quantizer scales.** Section 9.6 gives the six indices and section 14.1 the tables, and both
  leave the scaling of some factors to the source files. It was measured: one-coefficient streams
  at each index, and the sample values that came out. The second-order block's DC factor is twice
  the table's; its AC factor is 31/20 of the table's, rounded down, and at least 8; the chroma DC
  factor is at most 132. An index plus its delta is held to 0 to 127.
- **Segments kept.** The segment map stays for later frames that don't send one, frames with
  segmentation off among them. A key frame that sends none puts every macroblock in segment 0. That
  is libvpx's behaviour; ffmpeg's own decoder differs.
- **Key frames** reset the segments' values and the loop filter's deltas.
- **Both copies at once.** Where a frame copies golden to alternate and alternate to golden,
  libvpx makes the alternate copy first and the golden frame then takes the new alternate one.
  ffmpeg's decoder swaps them. Pieria does as libvpx does.
- **A copy flag of 3** is reserved, and is read as no copy. libvpx hands on fewer frames of a stream that
  has one.

## Where the text is wrong

- **New vectors aren't clamped.** Section 18.1 can be read as clamping every vector where clamping is
  on. Both decoders clamp only the near and nearest vectors, before the coded difference is added.
- **How far vectors are clamped:** a near vector may point one macroblock past the frame's
  edge, and no further.

Date: 2026-12-29
