# H.265 encoding on the processor: inner loops, 2026-12-28

`pieria-hevcenc` at a constant quantiser against ffmpeg's libx265 at `-preset veryfast -crf`, on
the four film excerpts of `2026-12-28-hevc-cpu-encoder.md`, before and after its inner loops
were timed one by one (the `kernels` example), reshaped or given vector code, and two ways of
trying less were taken. Every stream decoded in ffmpeg to the encoder's reconstruction, and two
streams made on both machines were the same.

Pieria now needs 0.4 to 1.1 times libx265's wall time on aarch64 with 12 threads at 1280x544
and 1.4 times at 1920x816, and 1.4 to 1.9 times on a low-power x86-64 machine with 4 threads,
where the speed rule isn't met.

## Before and after

BD-rate by SSIM of all planes against libx265 over quantisers 24 to 36; instructions for the
excerpts from 330, 560 and 700 s at quantiser 28 together, in thousand millions:

| | Before | After |
|---|---:|---:|
| BD-rate, 100 s | -17.5 % | -16.5 % |
| 330 s | +0.3 % | +4.2 % |
| 560 s | -4.4 % | -2.4 % |
| 700 s | +24.2 % | +24.9 % |
| mean | +0.6 % | +2.6 % |
| Instructions | 259 | 197 |

x86-64, 4 cores, SSE4.2 and no AVX, glibc build, the machine reserved, the fastest of two runs:
wall time, processor time and peak memory.

| Job | Before | After | libx265 | Wall |
|---|---|---|---|---:|
| 330 s, 28 and CRF 26 | 6.63 s, 26.1 s, 27 MiB | 3.42 s, 13.4 s, 27 MiB | 2.16 s, 7.5 s, 241 MiB | 1.6 x |
| 330 s, 34 and CRF 32 | 4.77 s, 18.7 s, 28 MiB | 2.44 s, 9.4 s, 27 MiB | 1.80 s, 6.2 s, 241 MiB | 1.4 x |
| 560 s, 28 and CRF 26 | 9.96 s, 39.2 s, 27 MiB | 5.72 s, 22.5 s, 27 MiB | 3.05 s, 10.9 s, 240 MiB | 1.9 x |
| 560 s, 34 and CRF 32 | 7.36 s, 28.9 s, 27 MiB | 3.84 s, 15.1 s, 27 MiB | 2.52 s, 8.8 s, 239 MiB | 1.5 x |
| 560 s at 1920x816, 30 and CRF 28 | 19.22 s, 76.1 s, 48 MiB | 10.28 s, 40.6 s, 49 MiB | 6.04 s, 22.9 s, 392 MiB | 1.7 x |

aarch64, 16 cores, Pieria on 12 threads, both encoders timed in turn at a load average of 5 to
7 from other work, so provisional, the fastest of three runs; quantiser 28 against CRF 26:

| Excerpt | Before | After | libx265 | Wall |
|---|---|---|---|---:|
| 100 s | 0.14 s, 1.1 s | 0.08 s, 0.7 s, 50 MiB | 0.21 s, 1.0 s, 331 MiB | 0.4 x |
| 330 s | 0.53 s, 4.4 s | 0.32 s, 3.0 s, 48 MiB | 0.38 s, 2.0 s, 355 MiB | 0.8 x |
| 560 s | 0.70 s, 7.3 s | 0.53 s, 5.4 s, 51 MiB | 0.47 s, 2.9 s, 349 MiB | 1.1 x |
| 700 s | 0.32 s, 2.8 s | 0.22 s, 1.9 s, 46 MiB | 0.30 s, 1.4 s, 364 MiB | 0.7 x |
| 560 s at 1920x816, 26 and CRF 24 | 1.32 s, 15.2 s | 1.16 s, 13.3 s, 99 MiB | 0.82 s, 7.9 s, 541 MiB | 1.4 x |

The sixteen encodes at 1280x544 took Pieria 4.3 s together and libx265 5.2 s. The excerpt from
560 s took 4.39 s on one thread, 1.17 on four and 0.50 on twelve, so twelve do 8.8 times one's
work.

## What each step was measured at

Instructions as above; time on the low-power x86-64 machine for the excerpt from 560 s at
quantiser 28; bits against the step before.

| Step | Instructions | x86-64 | Bits |
|---|---:|---:|---|
| as it was | 259 | 9.96 s | |
| interpolation down a block: eight lines summed place by place | 241 | | the same bytes |
| Hadamard sums with NEON and SSE4.1; on x86-64 sums of differences and the forward transform along lines | 231 | 7.83 s | the same bytes |
| the plane half a sample both ways only when needed | 222 | | +0.8 % BD-rate |
| no quarters tried where a prediction's worst 8x8 part is good | 206 | 7.06 s | +1.2 % BD-rate |
| predictions rounded in 16 bits, reference lines looked up once | 202 | 6.00 s | the same bytes |
| levels in 32 bits, adding and squaring within 16 | 197 | 5.72 s | the same bytes |

Not taken:

| Step | Instructions | Bits |
|---|---:|---|
| interpolation by hand with NEON and SSE4.1 | +28 | the same bytes |
| the worst-part threshold half as high again | -14 | +1.5 % more |
| twice | -27 | +3.5 % more |
| no intra mode where the worst part is good, at four times the threshold | -19 | +7.1 % |
| no vector search where it is, at twice | -19 | +2.7 % |
| the intra mode in full only if its Hadamard cost is under the inter one's | -8 | +0.6 % |
| on x86-64, a block's differences summed inside one function | 5.70 s from 5.72 | the same bytes |
| on x86-64, the plain transforms compiled for SSE4.1 | 24.0 us a block of 32 from 24.8 | the same bytes |

## The inner loops by themselves

Nanoseconds a call, from the `kernels` example, the twin in plain Rust and the vector code:

| Loop | aarch64 twin | NEON | x86-64 twin | SSE4.1 |
|---|---:|---:|---:|---:|
| Hadamard sum of 8x8 | 15.5 | 6.1 | 139 | 22 |
| differences of a line of 64 | 1.1 | | 19.7 | 7.9 |
| forward transform along the lines of 32x32 | | | 11 600 | 3 600 |
| interpolation across a line of 64 | 6.4 | 21 | 33 | 104 |
| interpolation down, a line of 64, before and after its rewrite | 37.9, 7.8 | 25 | 125, 34 | 124 |

A stack sampled 152 times on the low-power machine after these steps has interpolation at
28 %, the search at whole samples with its sums at 20 %, the transforms and quantiser at 17 %,
Hadamard sums at 5 % and angular intra prediction at 5 %.
