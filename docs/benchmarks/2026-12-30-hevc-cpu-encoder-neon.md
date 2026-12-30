# H.265 encoding on the processor with NEON, 2026-12-30

`pieria-hevcenc` on aarch64, in two steps. Every stream has the same bytes as before.

1. Scaling and the inverse transform have NEON code, which x86-64 already had with SSE4.1: 7 to 8 %
   fewer cycles at a constant quality and 12 to 19 % fewer to a bit rate.
2. Interpolation and the sums over blocks have NEON code, and the bits of levels are counted a
   context at a time: 19 to 22 % fewer cycles again at a constant quality, and 23 to 25 % to a bit
   rate.

After both, Pieria takes 0.5 to 0.75 times the cycles of libx265 at `-preset medium` at a constant
quality. To a bit rate it takes 0.65 to 0.76 times those of `-preset veryfast` at 10 bits, and 0.96
and 1.01 times at 8 bits, where it took 1.3 times after the first step.

## Step 1: scaling and the inverse transform

### The loops by themselves

Nanoseconds a call at 8 bits, from the `kernels` example, the least of three runs of it. The
coefficients fill the square of the size named in the block's first corner; the rest is zeros.

| Block | Coefficients | Twin | NEON | |
|---|---|---:|---:|---:|
| 4x4 | 1x1 | 20.4 | 13.9 | 1.5 x |
| 4x4 | 4x4 | 48.4 | 13.9 | 3.5 x |
| 8x8 | 1x1 | 36.4 | 8.4 | 4.3 x |
| 8x8 | 2x2 | 63.0 | 25.9 | 2.4 x |
| 8x8 | 4x4 | 94.5 | 28.9 | 3.3 x |
| 8x8 | 8x8 | 163.4 | 34.0 | 4.8 x |
| 16x16 | 1x1 | 103.4 | 24.9 | 4.2 x |
| 16x16 | 2x2 | 151.7 | 59.2 | 2.6 x |
| 16x16 | 4x4 | 223.9 | 74.6 | 3.0 x |
| 16x16 | 16x16 | 735.8 | 147.6 | 5.0 x |
| 32x32 | 1x1 | 474.8 | 82.9 | 5.7 x |
| 32x32 | 2x2 | 711.0 | 196.2 | 3.6 x |
| 32x32 | 4x4 | 1,122.1 | 215.2 | 5.2 x |
| 32x32 | 32x32 | 7,337.5 | 830.8 | 8.8 x |

Lines and columns after the last coefficient aren't multiplied, in steps of 1, 2, 4, 8, 16 and 32,
and a block that holds its mean alone is filled with one value.

| Scaling | Twin | NEON | |
|---|---:|---:|---:|
| 4x4 | 5.9 | 4.4 | 1.3 x |
| 8x8 | 8.4 | 5.6 | 1.5 x |
| 16x16 | 26.3 | 17.6 | 1.5 x |
| 32x32 | 113.9 | 77.2 | 1.5 x |

The example gave scaling fixed numbers before, for which the compiler made the twin a loop of its own
that was as fast as NEON. The encoder's numbers aren't known when it is compiled, so the example hides
them now.

### Whole encodes

Four threads each, the programs in turn, medians of seven runs. The machine was busy with other work,
so cycles say the most, and wall time isn't given: it varied up to twofold for the same program. The
jobs are a quality of 20 against `-preset medium -crf 20`, and 3 Mbit/s (5 at 1920x816) with a cap of
1.5 times that and a buffer of two seconds of the cap, against `-preset veryfast`. Clips A to D have
144, 96, 72 and 96 pictures.

| Clip | Job | Cycles, thousand millions | | Processor time | libx265 |
|---|---|---|---:|---|---|
| A, 1280x544, 8 bits | quality | 18.8 to 17.3 | -8 % | 5.70 s to 5.08 | 21.8, 6.55 s |
| B, 1920x816, 8 bits | quality | 36.0 to 33.4 | -7 % | 10.24 s to 9.28 | 35.0, 9.75 s |
| C, 1280x544, 10 bits | quality | 9.0 to 8.3 | -7 % | 2.83 s to 2.62 | 15.4, 4.99 s |
| D, 1280x544, 10 bits | quality | 24.7 to 23.1 | -7 % | 7.58 s to 7.09 | 31.2, 9.79 s |
| A | rate | 36.2 to 29.1 | -19 % | 9.99 s to 8.04 | 22.9, 6.37 s |
| B | rate | 47.9 to 41.6 | -13 % | 14.72 s to 12.54 | 31.2, 9.70 s |
| C | rate | 19.5 to 16.7 | -14 % | 5.99 s to 5.14 | 20.2, 6.52 s |
| D | rate | 32.2 to 28.4 | -12 % | 9.67 s to 8.53 | 28.4, 8.85 s |

| Clip | Bytes at a quality | libx265's | Bytes to a rate | libx265's |
|---|---:|---:|---:|---:|
| A | 651,139 | 868,298 | 2,504,563 | 2,297,433 |
| B | 1,360,703 | 1,411,692 | 2,620,039 | about 2,158,000 |
| C | 210,923 | 303,044 | 903,173 | about 939,000 |
| D | 516,600 | 674,049 | 1,561,687 | about 1,548,000 |

The streams weren't made to match libx265's quality here, only to run the same jobs. Peak memory
was 57 to 159 MiB for Pieria, before and after alike, and 249 to 431 for libx265.

### Where the time went after step 1

Samples of one thread with the new transform, clip A to a rate and at a quality, and clip C to a
rate:

| | A, rate | A, quality | C, rate |
|---|---:|---:|---:|
| interpolation (plain Rust) | 18 % | 24 % | 19 % |
| counting the bits of levels | 17 % | 4 % | 11 % |
| Hadamard sums (NEON) | 15 % | 13 % | 16 % |
| forward transform and levels (NEON) | 8 % | 7 % | 8 % |
| search at whole samples (plain Rust) | 7 % | 7 % | 13 % |
| inverse transform (NEON) | 4 % | 2 % | 3 % |

Interpolation is the largest part that was still the twin's on aarch64 then. NEON a line at a time
had lost to it (`2026-12-28-hevc-cpu-encoder-kernels.md`); step 2 takes a whole block at a time.

## Step 2: interpolation, sums over blocks and counting

### Interpolation by itself

Cycles a block, twin and NEON, for the filter half a sample off. "Down again" is the second filter of
two, on the 16-bit numbers the first one left; it is the same at 8 and 10 bits.

| Luma | 8 bits, across | 8 bits, down | 10 bits, across | 10 bits, down | Down again |
|---|---:|---:|---:|---:|---:|
| 8x8 | 76, 45 | 132, 48 | 77, 47 | 119, 56 | 174, 54 |
| 16x16 | 136, 90 | 235, 103 | 295, 137 | 365, 154 | 477, 167 |
| 32x32 | 537, 310 | 729, 342 | 1,145, 515 | 1,295, 529 | 1,508, 609 |
| 64x64 | 2,110, 1,203 | 2,481, 1,283 | 4,448, 2,032 | 4,700, 1,993 | 5,177, 2,387 |

| Chroma | 8 bits, across | 8 bits, down | 10 bits, across | 10 bits, down | Down again |
|---|---:|---:|---:|---:|---:|
| 4x4 | 28, 30 | 54, 33 | 34, 26 | 119, 34 | 192, 20 |
| 8x8 | 76, 37 | 132, 39 | 77, 41 | 119, 47 | 174, 38 |
| 16x16 | 136, 71 | 235, 83 | 295, 102 | 364, 121 | 477, 106 |
| 32x32 | 536, 246 | 729, 264 | 1,145, 347 | 1,297, 409 | 1,511, 359 |

That is 1.5 to 4.6 times as fast on blocks of 8 and up, and level with the twin for 4x4 chroma across
at 8 bits. The filter a quarter off, whose taps differ from end to end, takes 1.4 to 3.3 times.

### Sums over blocks by themselves

Cycles a block, twin and NEON. The Hadamard sums are of what a prediction leaves of a block; they had
NEON code before that checked every row, so the last column gives that code and the new one.

| Block | Absolute, 8 bits | Absolute, 10 bits | Squared, 8 bits | Squared, 10 bits | Hadamard, 8 bits |
|---|---:|---:|---:|---:|---:|
| 8x8 | 53, 21 | 55, 22 | 52, 12 | 63, 12 | 68, 54 |
| 16x16 | 104, 31 | 166, 50 | 93, 38 | 175, 35 | 188, 137 |
| 32x32 | 347, 72 | 269, 118 | 317, 142 | 247, 106 | 621, 445 |
| 64x64 | 506, 213 | 785, 402 | 812, 529 | 556, 394 | 2,260, 1,664 |

### Whole encodes after step 2

The same jobs and clips as in step 1, again four threads and medians of seven runs, with the encoder
as step 1 left it, the new one and libx265 in turn. The machine was busy with other work again, and
the numbers of one table are from one run.

| Clip | Job | Cycles, thousand millions | | libx265 | Pieria to libx265 |
|---|---|---|---:|---:|---:|
| A, 1280x544, 8 bits | quality | 17.9 to 14.1 | -21 % | 21.8 | 0.65 |
| B, 1920x816, 8 bits | quality | 33.2 to 25.7 | -22 % | 35.0 | 0.74 |
| C, 1280x544, 10 bits | quality | 8.1 to 6.5 | -19 % | 14.1 | 0.47 |
| D, 1280x544, 10 bits | quality | 23.6 to 18.6 | -21 % | 30.5 | 0.61 |
| A | rate | 29.5 to 22.3 | -25 % | 23.3 | 0.96 |
| B | rate | 40.6 to 30.4 | -25 % | 30.0 | 1.01 |
| C | rate | 17.0 to 12.9 | -24 % | 19.8 | 0.65 |
| D | rate | 29.1 to 22.2 | -23 % | 29.2 | 0.76 |

The sizes are those of the table in step 1: to a rate at 8 bits Pieria spends 9 and 21 % more bytes
than libx265 here, and quality wasn't compared. Peak memory was 75 to 140 MiB, and 246 to 431 for
libx265.

What each part brought to a rate at 8 bits, on clips A and B, each from its own three runs of the
encoder before and after it:

| Part | A | B |
|---|---:|---:|
| Interpolation with NEON | -7 % | -11 % |
| Sums over blocks with NEON | -8 % | -8 % |
| Counting a context at a time | -4 % | -3 % |
| Small loops: intra angles, and rows checked once for a band | -5 % | -4 % |

Counting is plain Rust, so x86-64 has it too, where it makes no difference: 30 seconds of 1920x818 to
3 Mbit/s take 52.9 s on a low-power processor with four cores, from 52.8 (medians of three).

### Where the time goes after step 2

Samples of one thread:

| | A, rate | B, rate | A, quality | C, rate |
|---|---:|---:|---:|---:|
| Hadamard sums (NEON) | 15 % | 17 % | 11 % | 13 % |
| forward transform and levels (NEON) | 13 % | 13 % | 7 % | 12 % |
| choosing levels by their cost (plain Rust) | 0 % | 0 % | 14 % | 0 % |
| counting the bits of levels | 13 % | 8 % | 3 % | 8 % |
| interpolation (NEON, and the plain Rust around it) | 12 % | 17 % | 17 % | 14 % |
| intra prediction | 6 % | 5 % | 3 % | 6 % |
| inverse transform (NEON) | 6 % | 4 % | 3 % | 5 % |
| sums of absolute differences (NEON) | 3 % | 3 % | 4 % | 8 % |

### What was tried and not kept

- Copying blocks at whole-sample vectors with the width known when compiled: 0.4 % fewer
  instructions, and cycles from 0.7 % fewer to 1 % more between runs.
- Counting levels past 1 with a mask built over all sixteen at once: 1.4 % more instructions.
- Squares and levels of 4x4 blocks in functions of their own: 0.7 to 0.9 % more instructions.
