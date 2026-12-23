# Where ffmpeg's HEVC decoder filters otherwise than H.265 says, as observed

`pieria-hevc` is tested by comparing every frame with ffmpeg's software HEVC decoder
(`docs/decisions/hevc-cpu-decoder.md`). On a few kinds of stream the two differ in a handful of
samples, always in the loop filters, and each time a second reference sides with Pieria. This
note records what was seen, from outside: ffmpeg's source was not read, so what ffmpeg does
inside is not known, only where its output differs.

## Method

Streams came from two places: x265 (through ffmpeg, and its own command line, 4.3), and the
crate's test-only writer (`src/craft.rs`), which codes random syntax elements into intra
pictures with tiles, slices, dependent slice segments and PCM. Each stream was decoded by
ffmpeg 9.0.2 (`-cpuflags 0`, and again with `-threads 1`), by Pieria, and by a hardware decoder
reached through ffmpeg's `-hwaccel`, which shares ffmpeg's header parsing but none of its
sample decoding. For x265's own streams there is a third reference: the reconstruction x265
writes with `--recon`, the pictures the encoder itself predicts from.

## What differs

Each case below was found on streams differing from ffmpeg's output in a few samples only, with
every header and every other sample the same.

- **Sample adaptive offset beside coding units the filters must leave alone.** H.265 (8.7.3.2)
  leaves a sample as it is when its coding unit is lossless (`cu_transquant_bypass_flag`) or
  PCM with `pcm_loop_filter_disabled_flag`. ffmpeg's output differs in a few chroma samples of
  such units or beside them. Seen on x265 streams with `cu-lossless=1` and the offset filter on:
  3 streams of 77, 155 bytes of 10.1 million. Pieria's output equals the hardware decoder's
  on all three, and x265's reconstruction on the one stream checked that way (8 pictures, no
  sample different). Crafted streams with PCM, its loop filter off and the offset filter on
  differ the same way.
- **Chroma deblocking between slices with different `slice_tc_offset_div2`.** H.265 (8-383)
  takes the offset of the slice holding the sample `q0,0`. Where two slices with different
  offsets meet at a vertical edge, ffmpeg's chroma samples either side of it differ by one
  from Pieria's, luma's being the same.
- **Sample adaptive offset across slices whose `slice_loop_filter_across_slices_enabled_flag`
  differ.** H.265 (8.7.3.2) lets the later of two slices in decoding order say whether an edge
  offset reads across their boundary. ffmpeg's output differs in samples along such boundaries.
- **Sample adaptive offset with deblocking at the corners of 16x16 coding tree blocks.** One
  or two samples a picture differ, at a block's corner, where an edge offset reads a diagonal
  neighbour in another block. Seen on crafted streams only: x265's streams with 16x16 blocks
  and both filters decode the same in all three decoders.

Of 112 crafted streams made to combine three features each, 92 decode to ffmpeg's samples and
20 differ, every one in the ways above; the hardware decoder gives Pieria's samples for all 20.
Of 40 crafted streams with random layouts, 22 decode to ffmpeg's samples; of the other 18, the
hardware decoder gives Pieria's samples for 15 and no pictures for the last 3, streams of nine
or more tile columns. All 18 hold at least one of the features above.

Two things first looked like differences and weren't: streams whose slices ignored H.265's
limits on slices in tiles and in wavefront rows (7.4.7.1), which the writer now keeps, and
tiles together with wavefronts, which the Main profiles don't allow and Pieria refuses.

## What follows

- The streams committed for the tests keep clear of these cases, so ffmpeg's frame CRCs can be
  their reference: no lossless or unfiltered PCM units with the offset filter, and slices that
  share their filter settings.
- Where ffmpeg and H.265 differ in these cases, Pieria follows H.265. A file that holds them
  decodes to pictures a few samples apart from ffmpeg's.
