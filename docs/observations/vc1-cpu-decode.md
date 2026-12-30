# VC-1 decoded on the processor: what was compared with ffmpeg

`pieria-vc1` is written from SMPTE ST 421:2013. Its pictures were compared with those of
ffmpeg 9.0.2's `vc1` and `wmv3` decoders, run as a black box, sample for sample. Date:
2026-12-30.

## Streams from other encoders

| Stream | Pictures | Same as ffmpeg's |
|---|---|---|
| Simple profile, 352 × 288, I and P, variable transforms, `FASTUVMC` | 595 | 595 |
| Main profile, 352 × 288, I and P, loop filter, `DQUANT` 1, variable transforms | 595 | 595 |
| Advanced profile, 1920 × 1080, interlaced frames, I, P and B, loop filter, `DQUANT` 1, long vectors | 725 | 725 |
| Advanced profile, 1920 × 1080, interlaced frames and six frames of field pictures | 86 | the 30 before the first field pictures |
| Advanced profile, 352 × 288 and smaller, intra only, with units of reserved types | 214 | 35 |

The last stream isn't VC-1 as the standard has it: each frame is followed by a unit whose
start code suffix (0x02 to 0x07) the standard reserves, its bytes break annex E.4's rules in
most frames, and ffmpeg reports errors on it and gives 200 pictures. Pieria gives 214, of
which 54 decode without anything concealed; 35 of those are ffmpeg's to the sample.

## Streams made before the standard

Both streams of the Simple and Main profiles have `Reserved6` 0 in `STRUCT_C`, which annex
J.2 forbids. Read by the standard's tables they stop decoding at the second macroblock of the
first P picture. Trying each transform and each count of bits before a block's coefficients
against ffmpeg's samples showed what differs:

- After a `TTBLK` that names an 8 × 4 or a 4 × 8 transform comes a subblock pattern coded as
  `SUBBLKPAT` is (table 68), which says which halves have coefficients; in every block of both
  streams it named the halves the `TTBLK` code names too.
- The loop filter is clause 8.6.2's with none of clause 8.6.4.1's exceptions: with them left
  out the Main profile stream's 595 pictures are ffmpeg's.

Streams with `Reserved6` 1, which the tests write, decode as ffmpeg decodes them by the
standard's syntax, without that pattern.

## Streams the tests write

The tests write 46 streams of 7 or 11 pictures (`crates/pieria-vc1/tests/README.md`): the
Simple, Main and Advanced profiles and the Advanced profile's interlaced frames, each plain,
with one coding tool, and with all. ffmpeg gives the same pictures for 39. That settled three
readings of the standard:

- An intra macroblock of a progressive P picture codes no `HYBRIDPRED` (table 29 could be read
  either way).
- In interlaced frame pictures the edges between intra blocks are overlap smoothed on the
  frame's lines: a field-coded macroblock's luma blocks are laid back on alternate lines
  first (clause 10.9.2 doesn't say). Smoothing the blocks as coded gave other pictures.
- `TTBLK`'s tables are the standard's for streams with `Reserved6` 1.

## Where ffmpeg decodes otherwise than the standard says

Pieria follows the standard in each.

- **`DQUANT` 2** (three streams). Table 24 codes `PQDIFF` alone and clause 7.1.1.31 gives the
  picture's edge macroblocks `ALTPQUANT`. ffmpeg reads such pictures otherwise: it reports
  reading past the end of P pictures of the Main profile stream, and no Advanced profile
  picture is the same.
- **`FASTUVMC` in B pictures** (three streams). P pictures agree; B pictures' colour
  difference samples differ, the luma not. Figure 72 rounds a B picture's colour difference
  vector as a P picture's is. Leaving the rounding out, rounding away from zero, down, or to
  the nearest even gave ffmpeg's pictures no more than the standard's rounding does. The
  standard also has interlaced frame pictures ignore `FASTUVMC`; ffmpeg's interlaced B
  pictures change with it.
- **`RANGEREDFRM` changing between anchors** (one stream). Pictures up to the first change
  agree. After it they differ whether or not the reference is rescaled (clause 8.3.4.11) and
  whether or not the picture is doubled on its way out (8.1.1.4), so what ffmpeg does wasn't
  found.
- **Range mapping** (`RANGE_MAPY`, `RANGE_MAPUV`): ffmpeg says it doesn't apply it. Without
  it applied, Pieria's pictures of such a stream are ffmpeg's.

## Not compared

Interlaced field pictures aren't decoded. `MULTIRES` pictures coded at a smaller size, sync
markers, pictures with pull-down flags and `PSF` had no stream.

## One departure from the standard's text

Clause 8.6.4.1 has a Main profile decoder filter some block edges of P pictures that clause
8.6.2 leaves alone (three exceptions). Pieria doesn't apply them. The tests' Main profile
streams with the loop filter and every transform size, which have `Reserved6` 1, decode as
ffmpeg decodes them without the exceptions, as does the Main profile stream made before the
standard. No decoder that applies them was at hand to compare with, so which pictures real
streams expect there isn't known.
