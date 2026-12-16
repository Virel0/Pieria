# WavPack's hybrid mode, observed

How hybrid (lossy) blocks and their correction files decode. The author's "WavPack 4 & 5 Binary
File / Block Format" names the flags (bit 3 hybrid, bit 6 noise shaping, bit 9 limits by
bitrate, bit 10 balance between channels, bit 29 feedback for negative shaping) and the
sub-blocks (0x6 hybrid profile, 0x7 shaping weights, 0xB correction bitstream), and says that a
correction file's blocks match the main file's audio blocks one to one, their headers differing
only in size and checksum. It says nothing of how the audio is coded. That was learned from
WavPack's own encoder and decoder, `wavpack` and `wvunpack` 5.9.0, run as black boxes, with
ffmpeg 9.0.2's decoder, which decodes hybrid files without their correction files, as a second
reference. The rest of the format is in `wavpack-blocks.md`, `wavpack-entropy.md`,
`wavpack-decorrelation.md` and `wavpack-float.md`.

Every detail below was checked three ways:

- **Encoded files.** Sources generated for the purpose (sines, noise, chirps, clicks, steps,
  ramps, silence, mixes, signals driven past full scale) were encoded with `wavpack` over its
  hybrid options: bitrates from 2.2 to 23.9 bits a sample and in kbps, `-c` correction files,
  `-s` from -1 to 1, `--use-dns`, `-j0` and `-j1`, `-cc`, `--cross-decorr`, `-f`, `-h`, `-hh`,
  `-x0` to `-x6`, `--blocksize`, `--pre-quantize`; 8, 12, 16, 20, 24 and 32-bit integers and
  32-bit floats; 1, 2, 3, 4, 6 and 8 channels; 8 to 192 kHz and odd rates; and 32-bit sources
  reaching full scale with their low bits all ones. Of 410 hybrid files, 242 with a correction
  file, all but one (noted at the end) decode to `wvunpack -i`'s output sample for sample (floats
  bit for bit), and all 242 with their correction files to `wvunpack`'s lossless output; that is
  the encoder's input in the 230 compared with it, and in 9 more encoded with `--pre-quantize`,
  which quantizes the input first, the quantized input. A second set of 410, made for
  `docs/benchmarks/2026-12-15-wavpack-hybrid-speed.md` with `--cross-decorr` among the options,
  found two details those had left out, both below: 21 correction files with terms -1 and -2
  failed, and 4 lossy 32-bit files held at full scale gave 0 for 0x7FFFFF00. With them, all
  410 decode to `wvunpack -i`'s output and all 207 with correction files to the source.
- **The block checksums.** The header's checksum is of the lossy samples, the correction
  block's of the lossless ones (both as `wavpack-decorrelation.md` computes it); each matched in
  every block.
- **Crafted blocks.** `wvunpack` gives a block whose checksum doesn't match as silence, so it
  judges a crafted block exactly: given the checksum of the samples a reading predicts, it
  accepts the block only if it decodes to those samples. Thousands of random hybrid blocks,
  mono and stereo, decoded as the readings below give; where two readings differed, `wvunpack`
  accepted only one. `crates/pieria-wavpack/tests/files/hybrid-crafted.py` keeps the cases that
  pin a detail, checked the same way, in `hybrid-crafted.txt`.

## The hybrid profile (0x6)

16-bit words, a channel each: where flag bit 9 is set, the slow levels (below) as logarithms
(`wavpack-blocks.md`); then the bitrates; then, optionally, the bitrates' steps as logarithms.
The encoder writes the levels and bitrates only: `-b3` gives 200 (0xC8) for every block, `-b4`
456, each bit a sample 256 more (the encoder's own mapping; the decoder only reads it). Stereo
files carry a second bitrate word, 0 with `-j0` and 256 with mid/side, read under flag bit 10 as
a balance (below).

Each channel keeps the bitrate as an unsigned 32-bit accumulator, the word in its top 16 bits: a
word of 0xFE18 is a bitrate of 65,048, which leaves no limit, not one of -488 (crafted
`bitrate-word-high`). Before each sample of a block (each pair in stereo) the steps are added;
a sample that is a zero of a run (`wavpack-entropy.md`) takes its step back. That last rule was
found with crafted blocks with steps, where only it decoded every block `wvunpack` accepted
(`bitrate-steps-zero-runs`); ffmpeg's decoder gives such blocks as silence. The encoder wrote no
steps in any file.

## The error limit

Each channel's limit for a sample is `exp2s(l - b + 256)`, or 0 where that logarithm isn't
positive; `l` is the slow level, rounded to 256ths (`(s + 128) >> 8`), `b` the bitrate's top 16
bits, and `exp2s` the table of `wavpack-blocks.md` taken to any power. Without flag bit 9 the
limit is `exp2s(b)`. Measured with one-sample crafted blocks: a range from 0 to `w` is left whole
(the residual is its middle, no bits read) exactly when `w` is at most the limit, so each
profile's limit was found by stepping `w`, as 256 for a slow level word of 0x1400 and no
bitrate, 128 at a bitrate of 256, 16 at 1024, 65,536 for 0x1500 (crafted `limit-256`,
`limit-257`).

With flag bit 10, in stereo, the two bitrates become `b0 - d` and `b0 + d`, where `d` is half
of the level difference plus the second word, rounded up (`(l1 - l0 + b1 + 1) >> 1`), with a
`d` past `b0` either way giving one channel `2·b0` and the other 0. Measured as above: levels of
2^19 and 2^18 and a bitrate of 512 give limits of 16 and 16; a second word of 256, 22 and 11;
of 512, 32 and 8. Random stereo blocks chose `+ 1` over no rounding each time they differed.
Without flag bit 10 each channel keeps its own word: `wvunpack` accepted that reading in every
random block where the two differed (31 of 32), and the crafted `no-balance`; ffmpeg's decoder
balances whatever the flag says.

## The residuals

The count of ones, the ranges and the medians are the lossless coder's (`wavpack-entropy.md`).
Where a channel's limit is 0 the magnitude's code is read as there. Otherwise the range from
`low` to `high` is halved a bit at a time while `high - low` is above the limit: the middle is
`(low + high + 1) >> 1`, and a 1 keeps the upper half from it, a 0 the lower below it. The
magnitude is the last middle, then the sign bit as there. Encoded files decode only so; ffmpeg's
decoder decodes 30 random blocks of 40 samples so too.

## The slow level

Each channel's slow level starts from the profile and, after each of its residuals, zeros of
runs included, loses `(s + 128) >> 8` and gains the logarithm of the magnitude. That logarithm,
in 256ths, is the bit length of `v + (v >> 9)` above, and below it `round(256·log2(1 + i/256))`,
`i` being the 8 bits under its top bit (256 where they overflow it). Measured with two-sample
crafted blocks: the first sample's magnitude, the slow level starting at 256 times an integer
`k`, and the second sample's limit read at a boundary as `k` steps, so that the step falls where
`k` equals the logarithm plus 128 less a multiple of 256. All 256 values from 256 to 511 gave
the table; 6004 gives 3469 and 6005 gives 3470 (crafted `log-6004`, `log-6005`), where
`256·log2` is 3469.4 for both, which only the added `v >> 9` explains, as it does every
boundary measured from 513 to 30,007. The rounding of the decay was chosen by random blocks:
`+ 128` was accepted every time it differed from `+ 0` or `+ 255`.

## The correction file

A correction block has the main block's header but for its size and its checksum, which is of
the lossless samples, and sub-blocks 0x7 (when noise shaping was used), 0xB (the correction
bitstream) and, for 32-bit integers and floats, 0xC: the extra bitstream that lossless blocks
keep in the main file (`wavpack-decorrelation.md`, `wavpack-float.md`). The main blocks of a
hybrid float or 32-bit file have none, so decoded alone their sent bits are zeros. With
`--optimize-int32`, which `wavpack --help` says applies to lossless mode only, the encoder still
writes a 32-bit hybrid file's correction blocks with 0x2C in place of 0xC, as in lossless files
(`wavpack-int32.md`): its window and the bits within it decode those files to the source, and
0x2C read as 0xC or skipped doesn't. A correction block whose main block sends bits but that
carries neither is refused, so that sent bits are never left unchecked.

For every residual whose limit was above 0, the correction bitstream gives its place within
the final range, `low` to `high`, coded as the lossless coder codes a magnitude in its range;
the rest is that place less the middle, negated with the sign. Residuals sent whole, and zeros
of runs, have no rest. The rests go onto the passes' output before mid/side: `-s0` files decode
so in mono and with `-j1`; adding them after mid/side doesn't.

The passes run on the lossy residuals, their weights and the samples they predict from staying
lossy, except in one place: terms -1 and -2, which predict a channel from the other channel's
sample of the same frame (`wavpack-decorrelation.md`), take that sample's lossless value. So a
channel's rest grows, at each such pass, by the weighted prediction from the other channel's
lossless sample less that from its lossy one; the weight still moves by the lossy sample. Found
with `-cc` and `-h` or `-hh`, which write terms -1 and -2 (term -3, from the samples before,
decoded as above): with `-s0 -j0` the rests added after the passes missed the source in 9,258
of 10,000 samples, and the reading here matched all of them. Moving the weight by the lossless
sample instead changes the lossy samples, whose checksum then fails. The 21 of the 410 files
compared whose correction files the first reading failed (`-cc` or `--cross-decorr`; 12 to
32-bit integers and floats; stereo and 5.1, mid/side or not, shaped or not) all decode to the
source so, and `hybrid-edges.py` keeps three such files.

## Noise shaping

Sub-block 0x7 holds, for each channel, the last error before the block, negated, and the
weight, both logarithms, then, with dynamic shaping, each weight's step as a logarithm: `-s0.5`
gives the weight word 0x1A00, `-s0.25` 0x1900, `-s1` 0x1B00, `-s-0.5` 0xE600; the weight is in
1024ths in the top 16 bits of a 32-bit value (0x1A00 is `2^25`, 0.5). After mid/side, for each
sample of each channel in turn, the step is added to the weight, and the sample loses
`(e·w + 511) >> 10`, `w` the weight's top 16 bits and `e` the channel's last error, which is
the sample's correction (its lossless value less its lossy one) before shaping; where flag bit
29 is set and the weight is negative, `e` is instead what the correction was after shaping, and
the term never reaches the error's size: where `|term| ≥ |e|` it is `|e| - 1`, by the term's
sign. These were found by fitting the difference between the encoder's input and the lossy
samples plus their rests: `-s0.5`, `-s0.25` and `-s1` files fit the first rule in every sample;
`-s-0.5` and `-s-1` files fit the second, the clamp in every sample with a small total error
(54 of 6000 in one `-s-1` file), where plain rounding missed by one. Joint stereo files fit only
with the shaping after mid/side; dynamic shaping (the encoder's default below 64 kHz, and
`--use-dns`) fits with the weight stepping each sample, crossing between the two rules within a
block.

## After the samples

Integers stop at the ends of their bytes per sample instead of wrapping as lossless ones do:
16-bit files driven past full scale give 32,767 and -32,768 in `wvunpack`'s output, and 12-bit
ones (32-bit integer details shifting in 4 zeros) give 32,767 too, so the shift comes first. With
bits sent apart and no correction file, each sample stops at the ends of the bits above the sent
ones before they are added: a 32-bit file gives 0x7FFFFF00 at most. With bits both sent and
shifted in, the extra bitstream's checksum is of the samples after the shift: 32-bit files with
`-s-1` and clicks (7 bits sent, 1 shifted in) match only so.

Crafted 32-bit blocks, judged by `wvunpack` with the extra bitstream's checksum of each
candidate, and encoded 32-bit files whose low bits are all ones, pin the rest (`int32-*` in
`hybrid-crafted.txt`, `hybrid-mono32-top` and `hybrid-stereo32-past-top`). Without the
correction file a 32-bit sample stops at 0x7FFFFF00 above, not 0x7FFFFFFF: 11 with 31 ones
shifted in, and 3000 with 20 zeros, both give 0x7FFFFF00; with it, the encoder's 0x7FFFFFFF
comes back. Without the correction file and an extra bitstream, a 32-bit sample (only) keeps its
low 8 bits clear of shifted-in ones and duplicates: they come out as zeros there, and above as
they would. 5 with 4 ones gives 80 in a 32-bit block and 95 in a 16 or 24-bit one; 5 with 12
ones gives 0x5F00, 0 with 31 ones 0x7FFFFF00, -2 with 12 ones -0x1100, 1 with 9 duplicates 0x300
(`hybrid-edges.py crafted` prints these and the rest of the cases, each a crafted block decoded
by `wvunpack -i`). Where bits are sent but the extra bitstream is missing, ones and duplicates
come out as zeros throughout: 5, 4 bits sent and 12 ones give 0x50000. The encoded files' lossy
samples agree: those whose sources end in 8 ones end in zeros, those ending in 12 ones end in
`0xF00`, and a block holding 0x7FFFFFFF throughout, coded as a residual of 0 and 31 ones, gives
0x7FFFFF00 (`hybrid-edges.py`'s files). Bits shifted in after sent bits read from an extra
bitstream wrap to 32 bits: 5, a sent 1 and 31 ones give -1; without the extra bitstream they are
shifted in whole and stop at the ends, as in a file sending 4 bits and shifting in 4 ones. A
count of 32 shifts nothing: 5 and a sent 1 give 11 with 32 ones or duplicates, as 11 alone does.
The header's shift (flag bits 13 to 17) comes after all of this, the sample stopping first at
its ends shifted down by it, and in a 32-bit sample it counts among the low 8 bits kept clear: 1
with 8 ones and a shift of 8 gives 0x1FF00, 5 with 9 duplicates and a shift of 1 0x1700, 1 with
20 ones and a shift of 12 0x7FFFF000, and in a 16-bit block 1 with 4 ones and a shift of 4 gives
0x1F0, 0x1000 with a shift of 4 0x7FF0. A shift as large as the sample's bits or larger gives 0
whatever the sample: -1 with a shift of 16 or 31 in a 16-bit block gives 0, where a shift of 15
gives -0x8000, and the same holds in 8 and 24-bit blocks (`hybrid-edges.py crafted` prints the
cases). No encoder
setting tried writes a header shift: none of 8,343 files and correction files from `wavpack`
(hybrid and lossless, 8 to 32-bit, `--pre-quantize` and `--merge-blocks` among the options) has
one. Lossless blocks take it last in `wvunpack` too (1 with 4 ones and a shift of 4 gives
0x1F0), where Pieria takes it first (0x10F); that is left as it is for now. `wvunpack` acts on
the 32-bit integer details only where flag bit 8 is set (Pieria reads them either way), and
refuses crafted values far past the header's magnitude field (bits 18 to 22); with 30 or 31
there it accepts or refuses by no rule observed, so the crafted blocks use the encoder's 23.

## In Matroska

This part comes from the specifications, not from observation. The Matroska codec mappings
document's `A_WAVPACK4` entry and its "WavPack" section ("Hybrid Storage") carry a hybrid
stream's correction file in the BlockAdditional of a BlockMore whose BlockAddID is 1, which RFC
9559 (section 5.1.3.5.2.3) gives to data the codec defines. The Block holds the lossy frame as
it would without the correction (`wavpack-blocks.md`), so a reader or a copy that drops the
BlockAdditional still has a lossy stream. The BlockAdditional holds, for each of the frame's
blocks in order, the correction block's checksum, then its size less the 32-byte header where
the frame has more than one block, then its sub-blocks. The rest of a correction block's header
is its main block's, as in a correction file. Pieria tells a frame of one block by the block's
flags (initial and final both set), as it does for the Block; the mapping says "mono/stereo"
and "multichannel" for the same two cases.

The mapping also asks for a BlockAdditionMapping on the track with BlockAddIDType 1. RFC 9559
gives BlockAddIDValue a range of 2 and up, which can't name BlockAddID 1, so the test files
carry the mapping without a value; Pieria reads the correction from BlockAddID 1 whatever the
track's mappings say.

No third-party Matroska file with hybrid WavPack and its correction was available, so this
layout rests on the specification alone: no muxer's output was observed. The test files
(`crates/pieria-audio/tests/wavpack_matroska_hybrid.rs`) are built from the 16 `.wv` and `.wvc`
pairs above with Pieria's own Matroska writer, laid out as the mapping says. Each decodes from
Matroska to the encoder's source with its corrections, and to `wvunpack -i`'s lossy output
without them.

## Where wvunpack and ffmpeg's decoder differ, and Pieria

`wvunpack` decodes a block with the hybrid flag but no hybrid profile as if it were lossless; no
encoder writes one, and Pieria refuses it (`profile-missing`). One 32-bit file of the 410 (an
8 kHz chirp, `-c3 -s-1`) `wvunpack -i` gives as silence for a checksum error in its own lossy
decode; Pieria decodes it, the checksum matching. ffmpeg's decoder gives the same samples as
Pieria in 390 of the first 402 files; in the other 12, all 32-bit, it wraps samples past full scale
where `wvunpack` and Pieria stop at the ends. And counts of 17
or more ones, which the encoder never writes, `wvunpack` doesn't read as ffmpeg's decoder does
(`wavpack-entropy.md`); hybrid blocks with them, from random bits, were left out of the
comparisons above.
