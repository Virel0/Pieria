# H.265 encoding on the processor, 2026-12-28

`pieria-hevcenc` at a constant quantiser, in plain Rust without vector code of its own, against
ffmpeg's libx265 at `-preset veryfast -crf`, made and measured by `bench/hevc_speed.py`. The
clips are four excerpts of 48 pictures from Sintel (Blender Foundation, CC BY 3.0), from 100,
330, 560 and 700 seconds in, scaled to 1280x544 by ffmpeg. Every stream Pieria wrote decoded in
ffmpeg to its own reconstruction, byte for byte, and three streams made on both machines, on 1
thread and on more, were the same on each.

The speed rule isn't met: Pieria needs 0.9 to 2.0 times libx265's wall time on aarch64 with 12
threads, 3.3 to 3.8 times at 1920x816, and 3.5 to 4.5 times on a low-power x86-64 machine with 4
threads, with about a seventh of its memory.

## Bits at the same quality

BD-rate over four quantisers (24, 28, 32 and 36, against CRF 22, 26, 30 and 34); negative is fewer
bits for the same SSIM. libx265 chooses its quantisers picture by picture and block by block, and
Pieria doesn't yet.

| Excerpt | SSIM luma | SSIM all |
|---|---:|---:|
| 100 s | -17.1 % | -17.6 % |
| 330 s | -3.8 % | -1.8 % |
| 560 s | -3.4 % | -5.8 % |
| 700 s | +16.3 % | +22.1 % |
| mean | -2.0 % | -0.8 % |

## Time and memory

Wall time, processor time and peak memory at default threads, the fastest of two runs, at
quantiser 28 against CRF 26, which come to about the same bits.

aarch64, 16 cores, Pieria on 12 threads, the load average at 8 from other work, so provisional:

| Excerpt | Pieria | libx265 | Wall |
|---|---|---|---:|
| 100 s | 0.17 s, 1.5 s, 43 MiB | 0.20 s, 1.0 s, 331 MiB | 0.9 x |
| 330 s | 0.62 s, 5.8 s, 53 MiB | 0.37 s, 2.0 s, 354 MiB | 1.7 x |
| 560 s | 0.94 s, 9.8 s, 53 MiB | 0.47 s, 2.9 s, 351 MiB | 2.0 x |
| 700 s | 0.41 s, 3.5 s, 56 MiB | 0.30 s, 1.4 s, 358 MiB | 1.4 x |
| 560 s at 1920x816, 26 and CRF 24 | 2.94 s, 27.5 s, 110 MiB | 0.77 s, 7.4 s, 539 MiB | 3.8 x |
| the same, 32 and CRF 30 | 2.08 s, 19.3 s, 98 MiB | 0.64 s, 5.8 s, 541 MiB | 3.3 x |

x86-64, 4 cores, SSE4.2 and no AVX, glibc build, the machine reserved, the load average under
0.2 before:

| Excerpt | Pieria | libx265 | Wall |
|---|---|---|---:|
| 330 s | 8.85 s, 34.7 s, 27 MiB | 2.16 s, 7.5 s, 241 MiB | 4.1 x |
| 330 s, 34 and CRF 32 | 6.23 s, 24.4 s, 27 MiB | 1.80 s, 6.2 s, 241 MiB | 3.5 x |
| 560 s | 13.84 s, 54.5 s, 27 MiB | 3.05 s, 10.9 s, 240 MiB | 4.5 x |
| 560 s, 34 and CRF 32 | 10.01 s, 39.2 s, 26 MiB | 2.52 s, 8.8 s, 239 MiB | 4.0 x |
| 560 s at 1920x816, 30 and CRF 28 | 26.33 s, 104.1 s, 46 MiB | 6.04 s, 22.9 s, 391 MiB | 4.4 x |

One thread took 99.8 s for the last row there, so four threads do 3.8 times one's work. On
aarch64 the excerpt from 560 s took 9.8 s on one thread, 5.9 on two, 2.8 on four, 1.7 on eight,
1.5 on twelve and 1.4 on sixteen.

## Ten bits

48 pictures of a 10-bit rendition of the same film at 1920x818, which needs a conformance window,
on aarch64. libx265 `medium -crf 20` is the job that shrinks files; Pieria has one speed so far.

| Encoder | kbit/s | SSIM all | Wall, processor, memory |
|---|---:|---:|---|
| Pieria, 22 | 767 | 0.99430 | 0.62 s, 6.5 s, 144 MiB |
| Pieria, 28 | 343 | 0.98867 | 0.40 s, 3.9 s, 142 MiB |
| libx265 veryfast, CRF 24 | 715 | 0.99450 | 0.46 s, 3.5 s, 836 MiB |
| libx265 medium, CRF 20 | 1220 | 0.99679 | 0.66 s, 5.5 s, 916 MiB |

## Where the time goes

A profile of one thread on the excerpt from 560 s at quantiser 28, by samples: Hadamard sums 21 %,
interpolation 16 %, the forward transform 16 %, building and comparing trials 13 %, the search at
whole samples 12 %, the inverse transform 8 %, angular intra prediction 5 %, counting and writing
bins 5 %. Hadamard sums a line at a time came after it and took an eighth off the whole. libx265
ran the same excerpt in 44 thousand million instructions and Pieria in 210.

Two rewrites of the forward transform that halve its products, by the symmetry of its basis
functions, were slower than the plain sums the compiler turns into vector code, by 12 to 24 % of
the whole, and were left out.

## What each choice was measured at

BD-rate by SSIM of all planes against libx265, the mean of the four excerpts, and the wall time
of the sixteen encodes on 4 threads, in the order the choices were made:

| Choice | BD-rate | Time |
|---|---:|---:|
| Coding tree blocks of 16 | +19.7 % | 37.6 s |
| of 32, three B pictures | +2.2 % | 36.2 s |
| of 32, two | +6.5 % | 36.1 s |
| of 32, one | +7.1 % | 33.3 s |
| of 32, none | +22.6 % | 30.3 s |
| of 64, three B pictures | -2.5 % | 39.7 s |
| no intra units in predicted pictures | +53.7 % | 45.4 s |
| no search where a merged prediction leaves no levels | -2.1 % | 32.0 s |
| no search at any skipped unit | +2.2 % | 26.0 s |
| fractional search on planes made once | -1.8 % | 22.5 s |
| nothing more tried once a unit has no levels, one intra mode in full | -0.8 % | 17.8 s |

Each row from blocks of 64 on has the choices above it that were taken; two weren't: no intra
units, and no search at any skipped unit. libx265 took 5.2 s for its sixteen on all cores.

## The H.264 encoder with the shared parts

`pieria-h264enc` takes its bit writer and its chain of rows from `pieria-videnc` now. Its example
wrote the same bytes before and after for two of the excerpts at quantiser 26 and at 3 Mbit/s
with a buffer of two seconds, and ran the excerpt from 560 s at that rate in 6.42 thousand million
instructions both before and after, three runs each within 0.2 % of each other, and on one thread
at quantiser 26 in 5.85 both times.
