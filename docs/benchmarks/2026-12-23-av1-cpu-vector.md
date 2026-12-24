# AV1 decoding on the processor, vector code, 2026-12-23

`pieria-av1dec` on one thread before and after its first vector code
(`docs/decisions/simd.md`), against dav1d and ffmpeg's AV1 decoding (which is dav1d). The
streams, the programs and the machines are those of `2026-12-23-av1-cpu-one-thread.md`, whose
last column, "Bytes", is where this starts.

Two things changed, and the tables keep them apart:

1. **Loops:** plain Rust laid out so that the compiler finds the vector instructions itself:
   the search for CDEF's direction, the average of a compound's two predictions, film grain in
   stripes of 32 rows, the Wiener filter, and the last pass of the inverse transforms.
2. **Kernels:** the CDEF filter in SSE4.1 and in NEON, and the interpolation filters and the
   Wiener filter in SSE4.1.

"Loops" is the finished decoder with every kernel left to its twin in plain Rust.

## Results

x86-64 (SSE4.2, no AVX), medians of three runs taking turns, load average at most 1, seconds
and peak MB:

| | Bytes | Loops | Kernels | dav1d | ffmpeg |
|---|---|---|---|---|---|
| Flat | 1.88, 47 MB | 1.53, 47 MB | 1.42, 47 MB | 0.46, 34 MB | 0.52, 88 MB |
| Noisy | 3.09, 47 MB | 2.02, 47 MB | 1.84, 47 MB | 0.57, 34 MB | 0.63, 88 MB |
| Zoom | 3.06, 47 MB | 2.28, 47 MB | 1.89, 47 MB | 0.61, 34 MB | 0.69, 89 MB |
| Intra | 2.39, 23 MB | 1.66, 23 MB | 1.57, 23 MB | 0.46, 14 MB | 0.55, 65 MB |
| Zoom, 10 bits | 4.05, 80 MB | 2.84, 80 MB | 2.35, 80 MB | 0.84, 63 MB | 0.89, 118 MB |
| Grain, 10 bits | 3.23, 79 MB | 1.77, 78 MB | 1.67, 78 MB | 0.55, 69 MB | 0.64, 127 MB |
| High rate | 6.23, 68 MB | 6.00, 68 MB | 5.93, 68 MB | 2.12, 36 MB | 2.27, 96 MB |

aarch64, medians of five. These times are provisional: other work kept the load average between
3 and 5.

| | Bytes | Loops | Kernels | dav1d |
|---|---|---|---|---|
| Flat | 0.53 | 0.40 | 0.37 | 0.19 |
| Noisy | 0.83 | 0.51 | 0.49 | 0.21 |
| Zoom | 0.90 | 0.64 | 0.53 | 0.22 |
| Intra | 1.07 | 0.79 | 0.40 | 0.16 |
| Zoom, 10 bits | 1.05 | 0.69 | 0.63 | 0.32 |
| Grain, 10 bits | 0.91 | 0.50 | 0.48 | 0.20 |
| High rate | 1.88 | 1.80 | 1.80 | 1.15 |

## What each kernel gains

x86-64, seconds, with one kernel at a time left to its twin (medians of three, a run of its
own):

| | All kernels | No CDEF | No interpolation from 8 bits | No interpolation from 16 bits | No Wiener | None |
|---|---|---|---|---|---|---|
| Flat | 1.40 | 1.41 | 1.44 | 1.44 | 1.44 | 1.53 |
| Noisy | 1.82 | 1.85 | 1.87 | 1.88 | 1.87 | 2.01 |
| Zoom | 1.87 | 1.90 | 2.02 | 2.06 | 1.91 | 2.27 |
| Intra | 1.55 | 1.62 | 1.54 | 1.54 | 1.56 | 1.66 |
| Zoom, 10 bits | 2.33 | 2.36 | 2.33 | 2.77 | 2.37 | 2.85 |
| Together | 8.96 | 9.15 | 9.21 | 9.67 | 9.15 | 10.32 |

On aarch64 the only kernel is CDEF's, so the "Loops" and "Kernels" columns above are its gain:
49 % on the intra stream, 3 to 18 % on the others but the high rate, where it gains nothing.

Tried and dropped: turning a block of eight rows into its columns with SSE2 or NEON gained 1 %
on x86-64 and nothing on aarch64, so it stayed plain Rust.

## What this says

On x86-64 the decoder takes 24 to 48 % less time than before, and 5 % less at the high rate; the
loops give more of that than the kernels. It still takes 2.6 to 2.9 times ffmpeg's time there
and 2.8 to 3.4 times dav1d's, with less memory than ffmpeg on every stream and more than
dav1d. The speed rule (`docs/decisions/speed-and-memory.md`) isn't met.

What is left, from a profile on x86-64: at the high rate, reading coefficients takes 70 % of the
time, and on the noisy stream 19 %. On the intra stream the CDEF filter still takes 16 %, the
inverse transforms and adding their result 23 %, the loop filter 12 % and the search for
CDEF's direction 5 to 7 %. The rest is spread thinly over the parsing and the bookkeeping of
blocks. Threads come next.
