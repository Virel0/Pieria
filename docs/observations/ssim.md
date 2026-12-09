# ffmpeg's `ssim` filter, observed

`pieria-quality` offers SSIM with the paper's Gaussian window and with 8×8 blocks
(`docs/decisions/ssim.md`). Which of these ffmpeg's `ssim` filter computes was found from its
output alone, as a black box: ffmpeg 9.0.2, scoring the frames `crates/pieria-quality/tests/
files/make.sh` makes (testsrc2 at 64×36 and 45×31, with noise, a blur and a low-quality x264
encode, 8-bit and 10-bit: 8 pairs, 24 frames, 96 scores), with `ssim=stats_file=-`, which
prints each frame's Y, U, V and All to 6 decimals.

Candidates, set against the first noisy frame's scores (ffmpeg's Y 0.691371, U 0.777055,
V 0.862500):

| Window | Y | U | V |
|--------|---|---|---|
| The paper's 11×11 Gaussian, every place | 0.693893 | 0.739778 | 0.771008 |
| 8×8 uniform, every place, variances over 64 | 0.725549 | 0.785464 | 0.832789 |
| 8×8 uniform, every place, variances over 63 | 0.724709 | 0.784961 | 0.832526 |
| 8×8 uniform, every 4 samples, variances over 64 | 0.692367 | 0.777650 | 0.862713 |
| 8×8 uniform, every 4 samples, variances over 63 | 0.691372 | 0.777055 | 0.862500 |

- **The window** is the last: a uniform 8×8 window placed every 4 samples across and down,
  from the plane's top left corner, wherever it fits wholly inside; means over 64 samples,
  variances and covariance over 63 (the paper's equations 4 to 6). Every one of the 96 scores
  matched it to within 1.4e-6; the next closest, with variances over 64, was off by
  8e-5 to 1e-3.
- **Edges:** at 45×31 the windows stop where they fit (10 across and 6 down on Y, with the last
  column and the last 3 rows in no window); samples past them don't count.
- **C1 and C2** are (0.01·L)² and (0.03·L)² with L = 255 at 8 bits and 1023 at 10 bits; the
  10-bit copies matched as closely as the 8-bit ones.
- **All** is the planes' scores weighed by their samples: at 64×36, (4·Y + U + V) / 6; at
  45×31, (1395·Y + 368·(U + V)) / 2131, with chroma planes of 23×16.
- **The summary line's** scores are the means of the frames' scores.
- **Identical frames** score exactly 1.000000.

What is left between ffmpeg's scores and Pieria's 8×8 ones is up to 1.38e-6 on the test files,
6.9e-7 over 60 frames of a 1920×1080 8-bit x264 encode (240 scores) and 1.03e-6 over 30 frames
of a 10-bit x265 one (120 scores). Printing to 6 decimals accounts for 5e-7 of it. Pieria's sums
are exact whole numbers and its formula is in 64-bit floats, so the rest comes from ffmpeg's
arithmetic: the Y scores ran high by about 1e-6 more often than not. Working the formula in
32-bit floats instead, or rounding C1 and C2 to whole numbers at the sums' scale, didn't close
the gap, so which step of ffmpeg's it is wasn't found. Tests compare with ffmpeg to within 2e-6.
