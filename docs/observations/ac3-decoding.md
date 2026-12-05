# AC-3 in ffmpeg 9.0.2, as observed

ETSI TS 102 366 defines AC-3 completely, so `pieria-ac3` follows it alone. What follows is what
ffmpeg does where the specification leaves a choice or the test files needed something its
encoder doesn't write, learned by running ffmpeg 9.0.2 as a black box on the files that
`crates/pieria-ac3/tests/files/make.sh` makes and on longer encodes made the same way, and by
reading the streams back with `pieria-ac3`.

## The encoders: `ac3` and `ac3_fixed`

- Every block of every channel has `dithflag` set.
- No block is ever split: `blksw` is 0 everywhere, with clicks in the input too.
- No `dynrng` or `compr` is sent, so a decoder's dynamic range control does nothing to them.
- The frame is filled to within a few bits: there is no room after the last block to add a
  field. With the downmix options (`-dmix_mode`, `-ad_conv_type`), the encoder writes annex D's
  header (`bsid` 6) with both extra fields, 28 bits that an edit can give back.
- Delta bit allocation, skip fields and phase flags never appeared in the files made.
- `-cpl_start_band` sets `cplbegf`; `-channel_coupling 0` turns coupling off.

The crate's `craft` example edits ffmpeg's streams for what the tests need, recomputing both
CRCs: it clears dither flags, sets `blksw`, and adds `dynrng` and `compr` words in the room
annex D's fields leave.

## The decoder: `ac3`

**Coefficients on a grid.** ffmpeg's float decoder holds each transform coefficient as a
multiple of 2^−23. Running the specification's forward transform (7.2.3) over ffmpeg's output
gives each block's coefficients back; across 89,856 coefficients of five test files they were
within 0.07 of a step of the grid, and within 1.73 steps of `pieria-ac3`'s, which keeps them
as floats: under one step in `mono.ac3`, `5.1.ac3` and `no-coupling.ac3`, and 1.39 and 1.73 in
the two stereo files with coupling and rematrixing. Through the transform this makes the two
decoders' output differ by up to about 1.4e-5 at unity gain, and by more where dynamic range
control raises the gain afterwards: up to 1.1e-4 at a gain of 15.75.

**Dynamic range.** By default ffmpeg applies `dynrng` in full (`-drc_scale 1`). Measured gain
by gain, from the ratio of each block's coefficients to those decoded with `-drc_scale 0`, a
scale *s* gives a boost *g* as *g*^*s*, and a cut as *g*^min(*s*, 1): at scales above 1, cuts
stay at their full size. `-heavy_compr 1` applies `compr` in place of `dynrng` in frames that
carry it, unscaled, whatever `-drc_scale` says.

**Dither.** The output is the same from run to run. Its noise isn't the specification's (there
is none) and differs from any other decoder's, but its strength matches uniform noise from
−0.707 to 0.707: with dither and without, ffmpeg's output and `pieria-ac3`'s differ by RMS
values within 4% of each other on three of four test files (2.08e-3 against 2.01e-3 on
`stereo.ac3`, 2.77e-3 against 2.72e-3 on `5.1.ac3`), and by 26% less in `pieria-ac3` on the
32 kHz stereo file at 64 kbit/s. The LFE channel gets none in either.

**CRCs.** ffmpeg decodes a frame whose CRCs don't match unless asked to check
(`-err_detect crccheck`).

**Probing.** ffmpeg's format probe doesn't always take a short raw AC-3 file edited as above
for AC-3; naming the format with `-f ac3` reads it.
