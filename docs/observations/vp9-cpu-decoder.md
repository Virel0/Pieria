# What the VP9 decoder was compared with, and what the comparisons showed

`pieria-vp9` was written from the VP9 specification draft (v0.7). Other decoders were run as
black boxes on the same streams, and each frame's samples compared, to find mistakes and to
settle what the draft leaves open. The tools: ffmpeg 9.0 with its own VP9 decoder and with
libvpx's (`-c:v vp9` and `-c:v libvpx-vp9`), and libvpx's encoder through ffmpeg.

## Streams and counts

- **Encoder-made:** 85 streams, 967 frames, from libvpx-vp9 through ffmpeg: speeds 0 to 8 of
  the good and realtime deadlines and the best one; constant quality from 2 to 63; lossless at
  8 and 10 bits; alternate reference frames with and without noise reduction; error resilient
  and frame parallel modes; one to eight tile columns and one to four tile rows; 10 and 12
  bits; 30 sizes from 1x1 to 1920x1080, odd ones among them; the five `aq-mode`s; sharpness 1
  to 7; three temporal layers. Every frame is the same as ffmpeg's decoder gives and as
  libvpx's gives.
- **A film:** 720 frames at 1920x818 (773 decoded, 53 of them never shown), the same as
  ffmpeg's.
- **Crafted:** 330 streams, 1,785 frames shown of 1,959 decoded, written by the crate's test
  writer from 30 seeds of 11 kinds: plain, odd sizes, 1x1, narrow, references of another size,
  segments, segments that skip, tiles, 10 bits, 12 bits, and fine quantizers. Each mixes key
  frames, inter frames, intra-only frames, hidden frames and frames shown again, with random
  resets of the frame contexts, reference slots, sign biases, filters, loop filter deltas and
  segment features. All 330 are the same as libvpx's decoder gives. 322 are the same as
  ffmpeg's own decoder gives (see below).
- **The official test vectors** (the WebM project's `vp90-2-*` and `vp91-2-*` files, with an
  MD5 for each frame at its own size): of the 331 of profile 0, 330 match on every one of
  their 5,243 frames, the ones that change size and the one that starts at an intra-only
  frame among them. The other is a stream damaged on purpose: its 108 frames match, and Pieria
  hands on one frame more, from a last chunk that holds more than one frame without a
  superframe index, which libvpx reads further into and refuses. The 4 files of profile 1 are
  refused as unsupported. 373 older files, from before the format was final, were decoded as
  hostile input: none makes the decoder panic or hang.
- **Tools reached:** the decoder counts 87 coding tools and cases in debug builds (frame kinds,
  context resets, each block size, intra mode, inter mode, filter, transform size and type,
  segment features and so on). The streams above reach every one; the 39 small streams the
  tests keep reach every one too, which a test checks.

## ffmpeg's own decoder and intra-only frames

Eight of the 330 crafted streams decode differently in ffmpeg's own VP9 decoder than in libvpx's
and in Pieria. In each, the first frame that differs is an intra-only frame, or the first frame
shown after one, whose header codes a `frame_context_idx` other than 0, while the frame contexts
hold different probabilities. The specification sets `frame_context_idx` to 0 for an intra-only
frame after `setup_past_independence` (6.2), so the frame is read with context 0; the pictures
are consistent with ffmpeg's decoder reading it with the context coded. Streams whose
intra-only frames code context 0, or whose contexts are alike, decode the same in all three.
libvpx's encoder wrote no such frame in any stream made here.

So the tests' checksums come from libvpx's decoder, and Pieria follows the specification.

## A tile that runs past its data

The specification's boolean decoder reads zeros once a tile's data is used up, and calls it a
breach of conformance (9.2.2). The damaged official test vector has 104 such tiles, and its
reference pictures are what reading zeros gives; ffmpeg's own decoder stops at the first and
gives 4 frames of 108. Pieria reads zeros, keeps the frame and counts the tile.

## Counting symbols

The draft says a special case of counting `more_coefs` "is described at the end of this
section" (9.3.4), and the section ends without it. Counting every `more_coefs` read, by the band
and context it was read in, gives the pictures of both other decoders on every stream whose
probabilities adapt, so no special case was needed.

Date: 2026-12-28
