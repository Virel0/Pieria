# WavPack's floats, observed

How blocks with flag bit 7 (floating-point data) give 32-bit floats, learned as
`wavpack-blocks.md` says, every reading checked bit for bit against the encoder's input: sines
and noise, sines scaled past 1.0, whole multiples of 2^-15, negative zeros, infinities, NaNs,
denormals, and values near 10^-30 and 10^30.

Sub-block 0x8 holds four bytes: flags, a shift, the block's largest exponent and the exponent of
1.0 (127 in every file). The decoded integers (`wavpack-decorrelation.md`, the checksum taken on
them) are mantissas scaled to the largest exponent. Each nonzero integer, shifted up by the
shift, gives the sign from its own, and from its magnitude: where it is 2^24, an infinity or a
NaN (exponent 255), its mantissa from the extra bitstream after a 1 bit there; otherwise the
float of the largest exponent less the places the magnitude is shifted up until bit 23 is set,
stopping at exponent 0. The bits shifted in below are, by the flags:

| Flag | Bits shifted in | Seen from the encoder |
|---|---|---|
| 0x01 | ones | No; crafted |
| 0x02 | ones where the extra bitstream's next bit is 1, else zeros | No; crafted |
| 0x04 | as many bits from the extra bitstream | Yes, every float file with an extra bitstream |
| none | zeros | Yes, with a shift of 7 or 14, for whole multiples of a power of two |

0x01 is taken before 0x02, and 0x02 before 0x04. A zero integer is +0.0, or where flag 0x08 is
set, a bit from the extra bitstream: after a 1, 23 mantissa bits, 8 exponent bits where the
largest exponent is 25 or more, and a sign bit; after a 0, where flag 0x10 is also set, a sign
bit, for -0.0. The encoder wrote 0x0C for sines and noise, 0x1C with negative zeros, 0x24 with
NaNs, 0x3C with negative zeros, infinities, NaNs and denormals, 0x04 for values near 10^-30 and
10^30, and none, with a shift, for whole multiples; Pieria reads nothing for 0x20, and those
files decode. Every combination decoded every file, and
crafted blocks with flags 0x01, 0x02, 0x04, 0x05, 0x06, 0x08, 0x10, 0x18 and 0x12 decode in
ffmpeg's decoder as this gives (`float-flags-*` in `crafted.txt`).

The extra bitstream's checksum, its first 4 bytes, is of the floats: from all ones, 27 times
itself plus 9 times the mantissa, 3 times the exponent and the sign. It matched every block.
