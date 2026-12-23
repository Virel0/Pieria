# AV1 encoder: coefficient contexts a block at a time, 2026-12-21

Writing a block's coefficients worked out the `coeff_base` and `coeff_br` contexts (8.3.2)
of one position after another, each from up to eight levels coded before it. Now both are
worked out for the whole block first, from its levels as bytes, a row at a time, in code the
compiler turns into vector instructions; and the CDFs of the block's size and plane type are
looked up once (`docs/decisions/av1-encoder.md`). Every stream is the same byte for byte.

## Results

60 frames of 1080p at preset 5, tools `deblock,cdef`, tiles `u:1:1`, x86-64, 4 cores without
AVX, 4 threads, the build linked against glibc, eight runs each, before and after in turn:

| Clip | Asked, Mbit/s | Before: median (least) wall, s | After | Saved (medians) | Processor s before, after | Peak MiB before, after |
|---|---|---|---|---|---|---|
| A | 10 | 3.14 (3.12) | 3.10 (3.08) | 1.3 % | 10.6, 10.4 | 240, 240 |
| A | 20 | 4.37 (4.34) | 4.29 (4.27) | 1.6 % | 14.6, 14.2 | 241, 241 |
| B | 10 | 1.73 (1.72) | 1.68 (1.67) | 3.2 % | 5.5, 5.4 | 234, 234 |
| B | 20 | 2.72 (2.70) | 2.64 (2.63) | 2.9 % | 8.7, 8.5 | 235, 235 |
| C | 10 | 1.83 (1.82) | 1.77 (1.77) | 3.3 % | 5.7, 5.6 | 411, 411 |
| C | 20 | 2.50 (2.50) | 2.43 (2.42) | 3.0 % | 8.1, 7.8 | 413, 413 |

The six take 16.30 s before and 15.91 s after by their medians, 2.3 % less; the three
slowest against SVT-AV1 (clip A at both rates, clip B at 20 Mbit/s) 2.0 % less together. The
encodes at 2.5 and 5 Mbit/s, which write fewer coefficients, and SVT-AV1 were not timed for
this change alone.

aarch64, 16 cores (12 fast, 4 efficient), 20 frames at 20 Mbit/s, eight runs each in turn,
under other load, median wall time before and after:

| Clip | 1 thread | 16 threads |
|---|---|---|
| A | 1.58, 1.55 s | 0.28, 0.28 s |
| B | 1.10, 1.08 s | 0.22, 0.22 s |
| C | 1.00, 0.97 s | 0.22, 0.22 s |

At 16 threads the gain is below what these runs can tell.

On x86-64, 20 frames of each clip wrote the encoder before's stream on 1, 2, 3, 4 and 16
threads, and dav1d 1.5.5 decoded each to the encoder's reconstruction.

## How it is checked

The code before is kept as the tests' reference: every context of random blocks of the four
sizes, with levels from -1 to 1 up to a million, ending early, half way or at the last
position, equals the one worked out position after position from the levels coded so far.
Another test holds the scans to what this rests on, that a context reads only positions
coded before its own. Both pass on aarch64 and x86-64.
