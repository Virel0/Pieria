# SBR's filter banks, 2026-12-08

SBR's QMF banks took 39 % of HE-AAC stereo's decode on the low-power x86-64 machine (gdb
sampling a release build with line tables, a longer HE-AAC stereo file), and less than a third
of that was their FFTs. The rest was the work around them: each of a slot's 32 values turned by
its own cosine and sine and stored at its bit-reversed place in the FFT's input, one at a time,
and the outputs turned and stored at every other subband through iterators the compiler didn't
vectorize.

- **Reorder, then turn:** each FFT input first takes the values it needs (bit reversal is its
  own inverse, so input t reads the values of pair t reversed), and the turns' tables are kept
  in that order, cosines and sines apart. The turns then run over arrays of 32, which vectorize.
- **Turn, then store:** the outputs are turned as arrays too, the second half of the analysis's
  conjugated first, and stored to their subbands in pairs.

Each value meets the same operations in the same order, so the same bits.

## Method

As `2026-12-08-aac-tns.md`: the same files and commands, one thread, 7 runs each taking turns,
the first not counted; median wall time, processor time in brackets. Main is `a019975`, built
the same way (static `x86_64-unknown-linux-musl`, release, no `target-cpu`). This change doesn't
include the one to inverse filtering (`2026-12-08-sbr-inverse-filtering.md`); they touch
different files.

| Machine | Row | Main | This | ffmpeg, 1 thread | Ratio, main → this |
|---|---|---|---|---|---|
| Low-power x86-64 | HE-AAC stereo | 1.17 s (1.17 s) | 1.13 s (1.13 s) | 1.19 s (1.38 s) | 0.98 → 0.94 |
| Low-power x86-64 | HE-AAC mono | 583 ms (590 ms) | 563 ms (570 ms) | 788 ms (960 ms) | 0.74 → 0.71 |
| Low-power x86-64 | HE-AACv2 | 1.52 s (1.52 s) | 1.49 s (1.49 s) | 1.13 s (1.32 s) | 1.34 → 1.32 |
| AVX-512 x86-64 | HE-AAC stereo | 327 ms (320 ms) | 306 ms (305 ms) | 172 ms (230 ms) | 1.91 → 1.78 |
| AVX-512 x86-64 | HE-AAC mono | 156 ms (150 ms) | 149 ms (140 ms) | 107 ms (160 ms) | 1.46 → 1.39 |
| AVX-512 x86-64 | HE-AACv2 | 359 ms (360 ms) | 351 ms (350 ms) | 175 ms (230 ms) | 2.05 → 2.01 |

Peak memory is unchanged (3.0 to 3.1 MiB; ffmpeg 16 to 56 MiB).

## Same output

Main and this change write the same bytes (SHA-256) for the four files on both x86-64 machines,
and on the arm64 desktop for those files and each ADTS file in `pieria-aac`'s tests. A test
runs both banks' modulation and the old one, kept beside the tests, on 2,000 slots of noise at
four levels with zeros of both signs, very small and very large values, infinities and values
that aren't numbers mixed in: the same bits, any NaN taken as equal to any NaN.

## What is left

On the low-power machine after this change, the banks take 32 % of HE-AAC stereo's decode: the
FFTs 12 %, the synthesis window's 640 taps 5 %, the analysis window's 320 taps 3 %, all of it
arithmetic that wider vector instructions would speed up.
