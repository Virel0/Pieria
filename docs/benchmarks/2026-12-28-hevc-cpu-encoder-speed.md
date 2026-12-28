# H.265 encoding on the processor: trying less, 2026-12-28

`pieria-hevcenc` at a constant quantiser against ffmpeg's libx265 at `-preset veryfast -crf`, on
the four film excerpts of `2026-12-28-hevc-cpu-encoder.md`, before and after three changes: the
transforms rewritten as sums compilers turn into vector code, a block of 16 searched once for
its units of 16 and 8, and no second prediction of a P picture's vector. Every stream decoded in
ffmpeg to the encoder's reconstruction, and two streams made on both machines were the same.

The speed rule isn't met: Pieria needs 0.7 to 1.6 times libx265's wall time on aarch64 with 12
threads, and 2.7 to 3.3 times on a low-power x86-64 machine with 4.

## Before and after

BD-rate by SSIM of all planes against libx265 over quantisers 24 to 36; instructions for the
excerpts from 330, 560 and 700 s at quantiser 28 together, in thousand millions:

| | Before | After |
|---|---:|---:|
| BD-rate, 100 s | -17.6 % | -17.5 % |
| 330 s | -1.8 % | +0.3 % |
| 560 s | -5.8 % | -4.4 % |
| 700 s | +22.1 % | +24.2 % |
| mean | -0.8 % | +0.6 % |
| Instructions | 378 | 259 |

x86-64, 4 cores, SSE4.2 and no AVX, glibc build, the machine reserved, the fastest of two runs:
wall time, processor time and peak memory.

| Job | Before | After | libx265 | Wall |
|---|---|---|---|---:|
| 330 s, 28 and CRF 26 | 8.85 s, 34.7 s, 27 MiB | 6.63 s, 26.1 s, 27 MiB | 2.16 s, 7.5 s, 241 MiB | 3.1 x |
| 330 s, 34 and CRF 32 | 6.23 s, 24.4 s, 27 MiB | 4.77 s, 18.7 s, 28 MiB | 1.80 s, 6.2 s, 241 MiB | 2.7 x |
| 560 s, 28 and CRF 26 | 13.84 s, 54.5 s, 27 MiB | 9.96 s, 39.2 s, 27 MiB | 3.05 s, 10.9 s, 240 MiB | 3.3 x |
| 560 s, 34 and CRF 32 | 10.01 s, 39.2 s, 26 MiB | 7.36 s, 28.9 s, 27 MiB | 2.52 s, 8.8 s, 239 MiB | 2.9 x |
| 560 s at 1920x816, 30 and CRF 28 | 26.33 s, 104.1 s, 46 MiB | 19.22 s, 76.1 s, 48 MiB | 6.08 s, 22.9 s, 392 MiB | 3.2 x |

aarch64, 16 cores, Pieria on 12 threads, both encoders timed in turn at a load average of 9 to
13 from other work, so provisional; quantiser 28 against CRF 26:

| Excerpt | Pieria | libx265 | Wall |
|---|---|---|---:|
| 100 s | 0.14 s, 1.1 s, 45 MiB | 0.21 s, 1.0 s, 335 MiB | 0.7 x |
| 330 s | 0.53 s, 4.4 s, 52 MiB | 0.37 s, 2.0 s, 355 MiB | 1.4 x |
| 560 s | 0.70 s, 7.3 s, 46 MiB | 0.47 s, 2.9 s, 350 MiB | 1.5 x |
| 700 s | 0.32 s, 2.8 s, 46 MiB | 0.31 s, 1.4 s, 364 MiB | 1.0 x |
| 560 s at 1920x816, 26 and CRF 24 | 1.32 s, 15.2 s, 91 MiB | 0.83 s, 8.0 s, 540 MiB | 1.6 x |
| the same, 32 and CRF 30 | 0.97 s, 11.0 s, 90 MiB | 0.68 s, 6.2 s, 539 MiB | 1.4 x |

## What each step was measured at

Instructions as above, and bits against the step before:

| Step | Instructions | Bits |
|---|---:|---|
| as it was | 378 | |
| transforms as sums of lines and of 16-bit products | 300 | the same bytes |
| a block of 16 searched once for its units of 16 and 8 | 263 | +1.4 % BD-rate |
| units of 32 and 64 by their corners' vectors too (not taken) | 252 | +2.1 % more |
| no second prediction of a P picture's vector | 259 | the same bytes |
| choosing by Hadamard sums, coding once (not taken) | 124 | +75 % BD-rate |
| the same, merged blocks held to a quarter of the sum (not taken) | 416 | +16 % BD-rate |
| sums of differences 8 or 16 bytes at a time (not taken) | +8 | the same bytes |
| Hadamard sums in 16-bit numbers (not taken) | +57 | the same bytes |
| interpolation a tap at a time (not taken) | +30 | the same bytes |

After the steps taken, a profile of one thread on the excerpt from 560 s has interpolation at
26 % of its samples, the search at whole samples with the means and differences around it at
22 %, Hadamard sums at 11 %, angular intra prediction at 7 % and the forward transform at 7 %.
