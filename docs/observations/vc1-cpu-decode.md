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
| Advanced profile, 1920 × 1080, interlaced frames and six frames of field pictures (two I/P pairs, four B/B) | 86 | 86 |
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

## Field pictures

The tests write 23 streams of 15 frames coded as two fields (`src/tests/fields.rs`): every
pair of field types, plain, with one coding tool each, among frames coded otherwise, and with
all. A P field is written calm (one small vector, the rest repeating their predictors) or
chequered with intra macroblocks, so that `HYBRIDPRED` is never coded, which the writer can't
follow; B fields code any vector. ffmpeg gives the same pictures for 18. That settled these
readings:

- In a row's last macroblock, candidate B of a 1-MV macroblock is block 2 of the macroblock
  above to the left, as clause 10.3.5.4.3.2 says, not block 3 as in progressive pictures.
- Figure 118's median of `samefieldpredA_y`, `samefieldpredA_y` and `samefieldpredC_y` is of A,
  B and C.
- A second B field's backward predictors scale by table 113 (the nearer reference field is of
  the opposite parity, as for a first P field), a first B field's by table 115, each by the
  backward reference frame distance.
- With half-sample vectors the range of table 75 counts half samples (table 96), as do the
  thresholds of figures 119, 120 and 127.
- A vector into the field of opposite parity lies half a field line off, in luma and in the
  colour difference planes alike (figure 112).
- Intensity compensation changes what later pictures predict from, the B pictures between
  among them, and not the frame as shown.
- B fields have every edge between blocks loop filtered, and those inside a block where
  either part has coefficients (clause 10.10.3).

Where ffmpeg decodes field pictures otherwise, Pieria follows the standard:

- **A predictor taken unscaled from the other field.** Figures 119 and 127 hold every result to
  the vector range. ffmpeg leaves one it didn't scale (larger than 63 down or 255 across) as
  it is, which shows only after a direct mode vector outside the range, as nothing else
  stores one. With the limit left out there, Pieria's pictures of such a stream were ffmpeg's.
  In a longer stream of random vectors (1280 × 720, 148 pictures, written for benchmarks) 127
  pictures are ffmpeg's. With the limit left out 14 of the other 21 are too, and 16 that agreed
  no longer do, so ffmpeg keeps the limit in some cases; which wasn't found. Leaving it out
  for one direction or one parity alone, and moving a bottom field's limit by a line in twelve
  other ways, gave no more of its pictures than the figures' limit does.
- **A slice that repeats the picture header.** Clause 9.1.2 has it repeat the frame's fields
  and then its field's. ffmpeg reads a second field's slice as if only the field's own header
  were repeated (streams written so gave it no errors; streams written as the clause says did),
  and where a first field's repeated header has intensity compensation its pictures differ
  from then on, as they would if it were applied a second time.
- **Samples outside a reference with one field compensated.** Clause 10.3.8 repeats the edge
  after compensation, by the reference frame's coding: above a progressive frame every line
  is its first. ffmpeg's first line of such a field differed in the streams tried, and only
  where a field was compensated.
- **A colour difference plane of an odd number of lines** (a height that isn't a multiple of
  four). The plane's last line belongs to the top field. Pieria's pictures are ffmpeg's when
  predictions are kept from reading it, as if each field had the same number of lines.
- **`DQUANT` 2, `FASTUVMC` in B fields and range mapping,** as in frames.

One difference in frames showed beside them and wasn't explained: where a block of a
progressive picture lies wholly above or below an anchor coded interlaced, far out, ffmpeg's
samples differed in one macroblock (in three of the streams tried with frames among fields;
the two the tests keep don't have it). Clause 8.3.2 repeats such an anchor's two edge lines in turn, which Pieria
does. A B frame whose later anchor is coded another way than it is (progressive after
interlaced, or the reverse) has no direct mode the standard defines; the tests write none.

## Not compared

`HYBRIDPRED` in field pictures is decoded only in the stream from another encoder.
`MULTIRES` pictures coded at a smaller size, sync
markers, pictures with pull-down flags and `PSF` had no stream.

## One departure from the standard's text

Clause 8.6.4.1 has a Main profile decoder filter some block edges of P pictures that clause
8.6.2 leaves alone (three exceptions). Pieria doesn't apply them. The tests' Main profile
streams with the loop filter and every transform size, which have `Reserved6` 1, decode as
ffmpeg decodes them without the exceptions, as does the Main profile stream made before the
standard. No decoder that applies them was at hand to compare with, so which pictures real
streams expect there isn't known.
