Decision: Pieria measures video quality for its own tests and benchmarks with SSIM, in the
`pieria-quality` crate and the `pieria ssim` command, written from its public definition (Wang,
Bovik, Sheikh and Simoncelli, "Image Quality Assessment: From Error Visibility to Structural
Similarity", IEEE Transactions on Image Processing, 2004) with no dependency. It scores raw frames
of a copy, such as a GPU encoder's output decoded by another tool, against their source. VMAF
stays an external tool, run on test machines and never shipped with Pieria.

The index at a place is the paper's equation 13, with K1 = 0.01, K2 = 0.03 and L = 2^bits − 1,
and a plane's score is the mean of the index over the places where the window fits wholly inside
the plane (equation 17). There are two windows:

- **Gaussian, the default:** the paper's 11×11 circular-symmetric Gaussian of standard deviation
  1.5 samples, normalized to sum 1, with the weighted means, variances and covariance of
  equations 14 to 16, at every place. This is the definition. Its weights are the products of
  one 11-tap Gaussian across and one down, so the weighted sums are taken in two passes of 11
  taps, which give the same sums as the 121 weights to within rounding (a test compares them).
- **8×8 blocks (`--window 8x8`):** the paper's equations 4 to 6 over a uniform 8×8 window, means
  over its 64 samples and variances over 63, placed every 4 samples across and down. This is
  what tools commonly report, and ffmpeg's `ssim` filter gives the same scores to within 2e-6,
  found by comparing their output only (`docs/observations/ssim.md`). Its scores run higher
  than the Gaussian's on the same frames, so numbers from the two never mix.

A frame's total (`all`) weighs each plane's score by its number of samples, as ffmpeg's `All`
does: Y counts four times as much as U or V in 4:2:0. The command prints each frame's Y, U, V and
total, and their means over the frames, as one line of JSON.

Input is raw frames only, in 4:2:0: `yuv420p`, `yuv420p10le`, `nv12` and `p010`, with chroma
planes half the size rounded up. Both inputs must hold the same whole number of frames, and
anything else is refused before scoring: different lengths, a partial frame at the end, no
frame at all, a plane smaller than the window. A 10-bit sample above 1023, or a `p010` word whose
low 6 bits aren't zero, is refused where it is found, naming which input it was in. Sizes go
through `Limits`: a frame, its unpacked samples and the Gaussian's working rows must each fit in
one allocation, and the frame count within the elements a list may hold.

Arithmetic is in 64-bit floats; the 8×8 window's sums are whole numbers, exact. Frames are
independent, so with more than one thread each worker scores whole frames, reading them itself
from the two sources, and the calling thread takes the scores in order: every thread count gives
the same numbers, bit for bit. The plane isn't scaled down first, as the paper doesn't, and no
SIMD is used: the Gaussian's sums are written so the compiler vectorizes them.

Why: Decided 2026-12-08 (owner): "SSIM in Pieria's own tooling (written from its public
definition, no dependency, for CI regressions); VMAF as an external tool on test machines … never
shipped". Stage 3 compares GPU encoders (Vulkan Video against a vendor's own API on the same
GPU, then each vendor) by scoring their output against the source, and CI needs a score it can
compute without new dependencies. The Gaussian window is what the paper defines, without the
block artefacts of a square window. The 8×8 blocks are kept beside it because ffmpeg reports
them, so Pieria's results can be checked against ffmpeg's filter and against figures made with
it. 32-bit floats lose too much at 10 bits: the
variance as E[x²] − μ² subtracts two numbers near 10^6, where a 32-bit float keeps steps of about
0.1 against a C2 of 941. Scoring whole frames per thread keeps every thread count's numbers
the same without any sharing between workers.

Date: 2026-12-08
