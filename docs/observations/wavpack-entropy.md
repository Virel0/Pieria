# WavPack's entropy coder, observed

How the bitstream sub-block (0xA) codes the residuals, learned as `wavpack-blocks.md` says: from
ffmpeg's encoder's files, every reading checked by decoding 101 files to the encoder's input and
by each block's checksum, and with crafted blocks decoded by ffmpeg's decoder.

## Bits

Bits are read from each byte's lowest first, and a value of several bits comes lowest bit
first: ffmpeg's first block of a 16-bit stereo sine starts `306b`, which read so gives the
residuals the source implies, and read the other way gives none. Residuals alternate between the
channels of a stereo block, left first.

## The medians

Sub-block 0x5 holds three 16-bit logarithms a channel (`wavpack-blocks.md`), the channel's
medians `m0`, `m1`, `m2`, kept for the whole block. Each sets a step, `(m >> 4) + 1`. A residual
is a count of ones `n` (below), a code, and a sign:

- `n = 0`: the magnitude is below `m0`'s step, and `m0` falls by `2 · ((m0 + 126) / 128)`;
- otherwise `m0` rises by `5 · ((m0 + 128) / 128)`, the magnitude starts at its old step, and
  for `n = 1` lies within `m1`'s step, `m1` falling by `2 · ((m1 + 62) / 64)`;
- otherwise `m1` rises by `5 · ((m1 + 64) / 64)`, the magnitude starts past `m1`'s step too, and
  lies `n - 2` of `m2`'s steps on, within one; `m2` falls by `2 · ((m2 + 30) / 32)` for `n = 2`
  and rises by `5 · ((m2 + 32) / 32)` past it.

The code is the magnitude's place within its range of `k + 1` values: with `w` the bits `k`
takes, the codes below `2^w - k - 1` take `w - 1` bits and the rest `w`, the extra bit last
(`(c << 1) - extras + bit`); a range of one value takes none, of two one bit. Then a sign bit:
1 gives the residual `-(magnitude + 1)` (its bits inverted), 0 the magnitude.

## The count of ones

Ones are read up to a zero, which is read too, or up to 33 ones, where the count stops. A count
of exactly 16 is followed by a number (below) added to it; any other count, 17 to 33 included,
is the count. ffmpeg's encoder reaches 16 on loud blocks (16-bit stereo at level 0 did 106 times
in 13,230 samples), and a decoder that took the 16 ones without the zero after them lost the
stream at its first use; counts of 17, 25 and 40 ones in crafted blocks decode in ffmpeg's
decoder as the rule gives (`ones-*` in `crafted.txt`). The count is halved, its parity held
over: an odd count says the next residual's `n` is at least 1, and the next count then gives
`n` as half of it plus one; an even count says the next residual's `n` is 0, and no bits are
read for it.

## Runs of zeros

Where both channels' `m0` are below 2 (a mono block's second channel counts as 0), and no
parity is held over, a number follows: that many residuals are 0, and every median of both
channels goes to 0. A run of 0 reads nothing more. Silence and the gaps between clicks code so:
in an 8-bit sine at level 0, a block's fourth residual showed that a held odd parity stops a
run from starting. Numbers, here and after 16 ones, are a run of ones giving the number's
length in bits, a zero, then its bits below the top one; lengths 0 and 1 are the numbers 0 and
1. Crafted numbers 31 bits long decode as that gives; from 32 bits on, ffmpeg's decoder gives
the whole block as silence, and Pieria refuses the block.
