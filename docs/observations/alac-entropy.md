# ALAC's entropy coder, observed

How a compressed element's residuals are coded, learned as `alac-frames.md` describes: read from
the files of ffmpeg's and Apple's encoders, every reading checked by decoding the 93 files to
their encoders' input sample for sample, and what the files can't show checked with crafted
frames decoded by ffmpeg's and Apple's decoders (`crates/pieria-alac/tests/files/crafted.py`).
The cookie's `pb`, `mb` and `kb` (40, 10 and 14 from every encoder, and 0, 0, 0 from ffmpeg's
level 0, which writes only escaped frames) are the coder's settings: a crafted frame coded for
40, 10, 14 decodes in both decoders only where the file's cookie says so.

## A value

Each residual is a value `v`, from which the residual is `(v + 1) / 2`, rounded down, negative
where `v` is odd: 0, -1, 1, -2, 2 and so on. A value is coded with a parameter `k`:

- a prefix of ones ended by a zero, `q` ones;
- then `k` bits `r`; where `r` is 0 or 1 only its first `k - 1` bits are written (both 0), and
  `v = q · (2^k - 1)`; otherwise `v = q · (2^k - 1) + r - 1`;
- a prefix of nine ones has no zero after it, and is followed by the value whole, in as many
  bits as the channel's samples take (`alac-frames.md`): 16, 17 and 21 bits in the files, for
  16-bit mono, 16-bit pairs and 20-bit pairs without low bytes.

Silence shows it plainly: ffmpeg's frame of 4,096 silent mono samples ends with `0`, nine ones,
`0000111111111111`, `111` and padding: a zero value (a zero prefix, and `k - 1 = 0` bits), then
a run of zeros (below) whose count, 4,095, is written whole in 16 bits after nine ones, then
the end tag.

## The parameter

`k` follows a history `h` of the values before it: `k` is the base-2 logarithm, rounded down,
of `(h >> 9) + 3`, at most `kb`. The history starts at `mb` and after each value `v` becomes
`h + v · pb' - ((h · pb') >> 9)`, or 65,535 where `v` is over 65,535, where `pb'` is `pb` times
the channel's history factor (from its predictor header, 4 from every encoder) over 4: crafted
factors 1, 2, 3, 5, 6 and 7 decode in both decoders as that gives. A factor of 0 is decoded by
Apple's decoder that way and refused by ffmpeg's. Over the files, `k` took every value from 1 to
14.

## Runs of zeros

Where the history falls below 128 after a value and samples remain, a count of zeros follows,
coded as a value with `k` the number of leading zeros of `h` as a 32-bit number, plus
`(h + 16) >> 6`, less 24 (2, 3 and 4 in the files), and written whole in 16 bits after nine
ones (396 times in the files, silence among them). That many residuals are 0; the history
restarts at 0, and the value after the run is coded one less than it is, as it can't be a
zero there. A count past the frame's end is refused.

The encoders' frames hold at most 4,096 samples, Apple's refuses more than that, and a run can't
reach 65,535 in a frame shorter than 65,536; whether a run that long changes what follows it
wasn't observed, so Pieria refuses cookies whose frames are longer than 65,535 samples.
