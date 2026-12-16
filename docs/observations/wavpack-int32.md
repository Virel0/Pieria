# WavPack's 32-bit integers in lossless files, observed

Two details of lossless 32-bit integer blocks that `wavpack-decorrelation.md` left out: the
extra bitstream `wavpack --optimize-int32` writes, and the checksum of a block that both sends
bits apart and shifts others in. Both were learned from WavPack's own encoder and decoder,
`wavpack` and `wvunpack` 5.9.0, run as black boxes, with the format document ("WavPack 4 & 5
Binary File / Block Format") and `wavpack --help` as the only texts. WavPack is lossless here,
so every reading was checked against the encoder's input, sample for sample.

## The checksum after the bits shifted in

A block's 32-bit integer details (sub-block 0x9) give the bits sent apart in the extra
bitstream and the zeros, ones or duplicates shifted in below them. The extra bitstream's
checksum, its first 4 bytes, is of the samples after both: the formula of
`wavpack-decorrelation.md`, taken before the shift, matched none of the blocks that do both.

`wavpack`'s default mode writes such blocks for short files and for sources whose low bits
repeat: 2 samples of mono give `01040000` (1 bit sent, 4 zeros), 3 samples of 5.1
`05010000`, and a sine whose low byte is always 1 `07000100` (7 bits sent, 1 one). ffmpeg's
encoder writes `07000100` and `07010000` for such sources too. Of the comparison below, 168
files made without `--optimize-int32` decode to their input only so: 32-bit integers converted
from floats by ffmpeg, of 2 to 3000 samples, and others of 2 to 5 samples.

## Sub-block 0x2C

The format document gives 0x20 in a sub-block's ID as the mark of one a decoder needn't
understand, and lists 0xC as the extra bitstream "for floating point data or integers > 24
bit"; it lists no 0x2C. `wavpack --help` says `--optimize-int32` makes "optimizations for some
specific 32-bit integer files (e.g., integer files sourced from float data)", and that older
decoders give such files "only 24-bit equivalent resolution". Files it makes carry a sub-block
0x2C where the default mode writes 0xC, and their 32-bit integer details are the same.

Its contents, read against the encoder's input:

- **The checksum**, 4 bytes, as 0xC's: in a file made both ways from one source, the two
  sub-blocks start with the same 4 bytes.
- **A window**, 5 bits, read as WavPack's bitstreams are, lowest first
  (`wavpack-entropy.md`): a count of significant bits, or 0 for all of them.
- **Each sample's sent bits**, a sample of each channel in turn. With a window of 0, all of
  them, as 0xC sends them. Otherwise only those within the window below the sample's top bit:
  the sample's length is the bit length of the integer decoded before the sent bits are added
  (of its complement, where negative) plus the sent count, and the sent bits below the length
  less the window are zeros, not in the stream. The bits that are come as one value, lowest
  first, shifted up past those zeros.
- **Padding** to whole 16-bit words. `wvunpack` refused every crafted sub-block 0x2C of odd
  length (flag 0x40 in its ID) as "not compatible with this version", and accepted every one
  of even length; Pieria refuses them too.

With random low bits the encoder writes a window of 0 and the stream is 5 bits longer than
0xC's; with integers made from 32-bit floats, 24 (2,116 bytes where 0xC took 6,004); with
sources cut to 12 to 28 significant bits, that count; with the low byte always 1, 23 below the
bit shifted in. Integers made so that a negative power of two lies among them pin the length:
`-2^k` has length `k` by its complement and `k + 1` by its magnitude, and only the complement
decodes them.

The rest was checked with crafted blocks: an encoder's block with its sub-block 0x2C rewritten
for another window, its samples predicted by the reading above, and its checksum sub-block
(0x2F) dropped with its flag (bit 28). `wvunpack` decoded windows of 0, 1, 3, 4, 6 to 9, 12,
20, 23, 24, 30 and 31, over blocks sending 7 and 8 bits, each to the predicted samples, the
windows below the sent count included.

## The comparison

`crates/pieria-wavpack/tests/files/int32.py` makes the test files: integers from floats, with
negative powers of two, with the low bit set, random ones of random lengths, short files, and
two crafted windows, 4 and 20. Beyond them, 1,728 lossless files were made with `wavpack`:
8, 16, 24 and 32-bit integers and 32-bit floats from ffmpeg's tone source (32-bit integers
also from its floats, and quiet ones), 1, 2 and 6 channels, 1 to 3000 samples, and 9 modes
(`-x0`, `-x6`, `-h`, `-hh`, `-f`, `-j0`, `-j1`, `--blocksize`, the default), plus three
`--optimize-int32` modes for the 32-bit integers. Pieria decodes all 1,728 to `wvunpack`'s
output, which is the input. Before these two readings it decoded 1,434: of the other 294, the
126 `--optimize-int32` files with bits sent and 163 of the 168 above failed with an error, and
5 of the 168, in blocks of 129 samples, came out short without one.
