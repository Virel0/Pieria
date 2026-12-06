# MP3's scaling and scale factor bands, measured from two decoders

`src/tables/measure_scale.py` measures these from ffmpeg 9.0.2's MP3 decoder (`-c:a mp3float`)
and Apple's AudioToolbox (`-c:a mp3_at`), black boxes, and writes `scale.rs`, `lsf.rs` and
`lsf_intensity.rs` beside it; it gives the same files on every run. Crafted granules put values
on chosen lines (`huffman.rs`'s codes), and the values the decoders give them are read back by
least squares through the measured synthesis (`mp3-synthesis.md`, `model.py`). Where the
decoders disagree it says so below.

## Gain and requantization

- Value 1 on line 0 at each `global_gain` from 0 to 255 comes out as 2^((gain - 210) / 4):
  ffmpeg's within 9.2e-8 at all 256 gains, AudioToolbox's within 6.4e-5 at the 27 its 16-bit
  output can show.
- Value q (table 31, with linbits) comes out as q^(4/3), for every q from 1 to 8206: ffmpeg's
  within 1.4e-7, AudioToolbox's within 1.1e-5 (relative).

## Bands

- Long bands: with region 0 (and region 1) on table 1 and the rest on table 0, which gives
  zeros, a granule of value 1 on every even line keeps them up to where the regions end, which
  is a band edge. Both decoders agree on all 22 edges at all nine rates (`LONG_EDGES`). At 8 kHz
  the last bands are 2 lines wide (566, 568, 570, 572, 574, 576).
- Short bands: where each line of a short block lands (`mp3-synthesis.md`) gives each rate's 13
  widths (`SHORT_WIDTHS`), and every fifth line of AudioToolbox's lands within 2 steps of
  2^-15 of the same place.
- Region 0 with window switching ends at the lines `mp3-layout.md` gives (`SWITCHED_REGION0`).
- Mixed blocks at 8 kHz: the decoders disagree from line 28 on (by up to 10,000 steps of
  2^-15); Pieria refuses them.

## MPEG-1 scale factors

- Part 2's length for each `scalefac_compress` value is the number of zero bits before table
  1's code for value 1 on the first line of each band that leaves those values whole: one
  length fits each value.
- Setting each bit alone (`scalefac_compress` 15): long blocks have 21 scale factors, bands 0
  to 10 of one length and 11 to 20 of another, most significant bit first, each step lowering
  the band by 2^-1/2; band 21 has none. Short blocks have 36, bands 0 to 11 each with its three
  windows in turn, bands 0 to 5 of the first length; mixed blocks 35, long bands 0 to 7 then
  short bands 3 to 11 (bands 0 to 7 and 3 to 5 of the first length).
- All ones for each value gives the two lengths (`SLEN`): 0 0, 0 1, 0 2, 0 3, 3 0, 1 1, 1 2,
  1 3, 2 1, 2 2, 2 3, 3 1, 3 2, 3 3, 4 2, 4 3, the same for every block kind.
- `scalefac_scale` 1 makes each step 2^-1.
- `preflag` with zero scale factors lowers long bands 11 to 20 by 1, 1, 1, 1, 2, 2, 3, 3, 3, 2
  steps (`PRETAB`), twice that with `scalefac_scale` 1.
- `scfsi`: with a first granule of all-ones scale factors and no values, each bit of the
  second granule's `scfsi` alone makes it take bands 0 to 5, 6 to 10, 11 to 15 or 16 to 20 from
  the first (first bit first) and leaves their bits out. In a short or mixed second granule
  both decoders ignore it (crafted streams with it set decode alike only that way); Pieria does
  the same.
- `subblock_gain` g lowers its window of a short block by 2^-2g, g from 0 to 7.

## MPEG-2 and 2.5 scale factors

`scalefac_compress` has 9 bits, and a right channel with intensity stereo reads it differently.
For each of the 512 values, each block kind (long, short, mixed) and each kind of channel, at
22.05 kHz, four crafted granules (on eight processes):

1. 220 one bits, then table 1's code for value 1, then ones: the scale factors take their bits,
   table 1 reads each one left as a zero pair (`1` is (0, 0)), and the value lands that many
   pairs on, which gives the scale factors' length (ffmpeg's decoder).
2. That many zeros, then value 1 on one line per scale factor: what zero scale factors leave
   (a preflag).
3. That many ones: each scale factor's length (2^n - 1 steps).
4. A scale factor of 1 in each, from those lengths: every one lowers its line by one step, so
   the order holds, and both decoders show it.

Both decoders agree on every length, and the lengths add up to part 2's in every case. The
lengths come in up to four runs (`LSF_*`, as runs of count and bits); values 500 and up lower
long bands 11 to 20 by `PRETAB` (`LSF_*_PREFLAG`). Every seventh value at 16 and 8 kHz, long and
short, gives the same lengths. Lengths reach 4 bits, 5 in a right channel with intensity
stereo.

One dispute: in a right channel with intensity stereo, values 500 to 511 lower bands 11 to 20
by `PRETAB` in AudioToolbox and not in ffmpeg (12 values at 22.05 kHz, and the ones checked at
16 and 8 kHz). Pieria follows ffmpeg.
