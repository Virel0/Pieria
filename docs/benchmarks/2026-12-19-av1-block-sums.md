# AV1 encoder: block sums a size at a time, 2026-12-19

The fast motion search's sums of absolute differences were the largest single share of
preset 5's time: 16 % of the samples of a 20 Mbit/s encode of clip A on four threads on
x86-64, and 20 % on one thread on aarch64. A block's sum went row by row, each row found
in its plane and bounded, summed by the row's own function and its sum taken out of the
register (`2026-12-19-av1-hot-loops.md`).

A first version that only summed 8-bit samples as bytes, row by row as before, was no
faster on x86-64: the time was in finding and bounding the rows and in taking each row's
sum out of its register, not in the differences. So the block sizes the search measures,
8, 16, 32 and 64 samples a side, now have code of their own for each size
(`docs/decisions/av1-encoder.md`):

- a row is a fixed number of registers, read from its plane's row as an array of the
  block's width, with one check a row and no loop to count;
- the sums stay in a register from one look at the bound to the next, four rows;
- on x86-64, a reference the encoder reconstructed itself from an 8-bit picture is summed
  from bytes: sixteen samples packed into a register and summed with `PSADBW`;
- aarch64 gets NEON code of the same shape, where it had the compiler's code for the plain
  loop.

Blocks of other sizes, planes whose rows overlap and references a caller hands in go the
way they went. Every stream is the same byte for byte.

On one thread on aarch64 an encode of 60 frames of clip A at 20 Mbit/s retires 97.2
billion instructions against 104.7 (7 % fewer) and takes 4.93 s of processor time against
5.30; 20 frames at quantizer 100 retire 26.4 against 28.8 billion (clip A), 8.76 against
9.10 (B) and 13.1 against 13.7 (C, 10 bits).

## Results

Measured as `2026-12-18-av1-speed-rule.md` lays down, with `bench/av1_speed.py --presets 5
--tools deblock,cdef --tiles u:1:1`, 60 frames of 1080p, against ffmpeg's `libsvtav1` at
preset 10 on the same machine.

x86-64, 4 cores without AVX, 4 threads, the build linked against glibc, the 10 and
20 Mbit/s encodes eight times each, before and after in turn:

| Clip | Asked, Mbit/s | Before: median (least) wall, s | After | Saved (medians) | Processor s before, after | Peak MiB before, after |
|---|---|---|---|---|---|---|
| A | 10 | 4.06 (4.03) | 3.83 (3.79) | 5.8 % | 12.8, 11.9 | 252, 252 |
| A | 20 | 5.42 (5.40) | 5.16 (5.14) | 4.8 % | 16.8, 15.8 | 253, 253 |
| B | 10 | 2.02 (2.01) | 1.97 (1.96) | 2.5 % | 6.1, 5.9 | 246, 246 |
| B | 20 | 3.25 (3.24) | 3.18 (3.16) | 2.2 % | 9.5, 9.2 | 247, 247 |
| C | 10 | 2.11 (2.09) | 2.08 (2.08) | 1.2 % | 6.1, 6.1 | 415, 415 |
| C | 20 | 2.91 (2.90) | 2.89 (2.87) | 0.7 % | 8.6, 8.5 | 425, 425 |

The six take 19.77 s before and 19.12 s after by their medians, 3.3 % less. Clip C has 10
bits and is summed in 16-bit lanes. The whole table, each encode once, a load average of
0.92 at the start (ffmpeg 9.1 with SVT-AV1, dav1d 1.5.5):

| Clip | Asked | SVT-AV1: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Pieria: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Before: wall (processor), peak |
|---|---|---|---|---|---|---|
| A | 2.5 | 2.6, 34.01 dB, 0.7621 | 2.38 s (6.9), 860 MiB | 2.6, 33.70 dB, 0.7601 | 2.07 s (6.4), 237 MiB | 2.14 s (6.7), 236 MiB |
| A | 5 | 7.2, 34.61 dB, 0.7687 | 2.81 s (7.7), 858 MiB | 5.2, 34.66 dB, 0.7698 | 2.48 s (7.6), 373 MiB | 2.59 s (8.1), 372 MiB |
| A | 10 | 15.1, 34.95 dB, 0.7837 | 3.10 s (8.9), 897 MiB | 10.3, 35.20 dB, 0.7752 | 3.85 s (12.1), 375 MiB | 4.09 s (13.0), 373 MiB |
| A | 20 | 46.8, 36.22 dB, 0.8365 | 3.82 s (10.9), 914 MiB | 20.6, 35.65 dB, 0.7850 | 5.18 s (16.0), 378 MiB | 5.40 s (16.9), 374 MiB |
| B | 2.5 | 5.7, 37.78 dB, 0.9850 | 2.18 s (5.5), 883 MiB | 2.6, 34.89 dB, 0.9739 | 1.33 s (4.1), 383 MiB | 1.36 s (4.2), 375 MiB |
| B | 5 | 11.6, 40.18 dB, 0.9893 | 2.22 s (5.6), 883 MiB | 5.2, 37.76 dB, 0.9831 | 1.50 s (4.6), 383 MiB | 1.54 s (4.8), 378 MiB |
| B | 10 | 22.1, 44.48 dB, 0.9937 | 2.18 s (5.8), 902 MiB | 10.3, 42.16 dB, 0.9907 | 1.99 s (6.1), 383 MiB | 2.02 s (6.3), 378 MiB |
| B | 20 | 37.7, 46.71 dB, 0.9957 | 2.40 s (6.5), 911 MiB | 20.7, 48.51 dB, 0.9954 | 3.26 s (9.4), 383 MiB | 3.24 s (9.7), 378 MiB |
| C | 2.5 | 5.5, 33.51 dB, 0.9714 | 2.85 s (8.4), 1105 MiB | 2.6, 31.10 dB, 0.9415 | 1.69 s (5.1), 423 MiB | 1.71 s (5.2), 423 MiB |
| C | 5 | 12.4, 35.53 dB, 0.9781 | 2.92 s (8.6), 1157 MiB | 5.2, 32.88 dB, 0.9608 | 1.77 s (5.3), 739 MiB | 1.78 s (5.3), 734 MiB |
| C | 10 | 25.5, 39.48 dB, 0.9865 | 3.10 s (9.0), 1181 MiB | 10.3, 36.00 dB, 0.9770 | 2.09 s (6.3), 739 MiB | 2.11 s (6.4), 734 MiB |
| C | 20 | 45.7, 43.57 dB, 0.9933 | 3.38 s (9.7), 1156 MiB | 20.6, 41.14 dB, 0.9899 | 2.86 s (8.7), 739 MiB | 2.91 s (8.8), 734 MiB |

aarch64, 16 cores (12 fast, 4 efficient), 16 threads, ffmpeg 9.0.2 with SVT-AV1, dav1d
1.5.4, under other load (load averages of 5 to 12), each cell the run of median wall time
of three:

| Clip | Asked | SVT-AV1: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Pieria: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Before: wall (processor), peak |
|---|---|---|---|---|---|---|
| A | 2.5 | 2.4, 32.99 dB, 0.7619 | 0.23 s (1.5), 866 MiB | 2.6, 33.70 dB, 0.7601 | 0.39 s (2.6), 244 MiB | 0.39 s (2.6), 249 MiB |
| A | 5 | 7.6, 34.75 dB, 0.7707 | 0.26 s (1.9), 911 MiB | 5.2, 34.66 dB, 0.7698 | 0.48 s (3.1), 245 MiB | 0.51 s (3.2), 248 MiB |
| A | 10 | 16.9, 34.84 dB, 0.7864 | 0.34 s (2.3), 952 MiB | 10.3, 35.20 dB, 0.7752 | 0.74 s (5.0), 263 MiB | 0.80 s (5.5), 266 MiB |
| A | 20 | 50.2, 36.26 dB, 0.8388 | 0.49 s (3.0), 1036 MiB | 20.6, 35.65 dB, 0.7850 | 1.06 s (6.6), 264 MiB | 1.10 s (6.8), 268 MiB |
| B | 2.5 | 5.8, 37.85 dB, 0.9852 | 0.24 s (1.3), 878 MiB | 2.6, 34.87 dB, 0.9739 | 0.29 s (1.8), 242 MiB | 0.29 s (1.8), 243 MiB |
| B | 5 | 11.8, 40.16 dB, 0.9894 | 0.23 s (1.4), 862 MiB | 5.2, 37.76 dB, 0.9831 | 0.34 s (2.1), 243 MiB | 0.33 s (2.0), 244 MiB |
| B | 10 | 22.1, 44.51 dB, 0.9936 | 0.26 s (1.5), 882 MiB | 10.3, 42.18 dB, 0.9907 | 0.45 s (2.7), 255 MiB | 0.44 s (2.8), 252 MiB |
| B | 20 | 37.3, 46.70 dB, 0.9957 | 0.30 s (1.7), 900 MiB | 20.7, 48.50 dB, 0.9953 | 0.69 s (4.1), 253 MiB | 0.71 s (4.1), 252 MiB |
| C | 2.5 | 5.8, 33.59 dB, 0.9719 | 0.31 s (1.9), 1129 MiB | 2.6, 31.13 dB, 0.9421 | 0.35 s (2.1), 428 MiB | 0.37 s (2.2), 430 MiB |
| C | 5 | 13.0, 35.52 dB, 0.9786 | 0.33 s (2.0), 1134 MiB | 5.1, 32.87 dB, 0.9608 | 0.39 s (2.2), 420 MiB | 0.39 s (2.3), 423 MiB |
| C | 10 | 28.7, 40.96 dB, 0.9888 | 0.39 s (2.2), 1151 MiB | 10.3, 35.97 dB, 0.9768 | 0.46 s (2.7), 428 MiB | 0.48 s (2.8), 424 MiB |
| C | 20 | 47.9, 43.73 dB, 0.9936 | 0.44 s (2.5), 1161 MiB | 20.6, 41.16 dB, 0.9899 | 0.65 s (3.7), 432 MiB | 0.66 s (3.9), 430 MiB |

| | aarch64, 16 threads | x86-64, 4 threads, glibc |
|---|---|---|
| Wall time over SVT-AV1's | 1.1 to 2.3 | 0.6 to 1.4 |
| The same before | 1.2 to 2.4 | 0.6 to 1.4 |
| Encodes of the twelve under SVT-AV1's wall time | 0 | 9 |
| The twelve encodes, wall (processor) | 6.29 s (38.6) | 30.07 s (91.9), again 29.97 s |
| The same before | 6.47 s (39.9) | 30.89 s (95.2) |
| SVT-AV1's twelve | 3.82 s (23.0) | 33.34 s (93.5) |
| Peak memory, Pieria | 242 to 432 MiB | 237 to 739 MiB |
| The same before | 243 to 430 MiB | 236 to 734 MiB |
| Peak memory, SVT-AV1 | 862 to 1,161 MiB | 858 to 1,181 MiB |
| Bits at the same luma SSIM, clips A, B, C | -2.6 %, -25.7 %, -18.7 % | -8.6 %, -25.1 %, -21.3 % |

The streams, and so the sizes and scores, are those of the encoder before on both
machines; every stream decoded with dav1d to the encoder's reconstruction, and a second run
wrote the same stream. On x86-64, 20 frames of each clip at 10 Mbit/s wrote one stream on 1,
2, 3, 4 and 16 threads. The speed rule is not met: on x86-64 clip A at 10 and 20 Mbit/s and
clip B at 20 Mbit/s take 1.2 to 1.4 times SVT-AV1's wall time, and on aarch64 every encode
takes more.

## How the vector code is checked

The tests compare each size's code with the twin at 8, 10 and 16 bits, with rows apart and
end to end, against the plane and against its means, to every bound, and a reference
marked as 8 bits with an unmarked one. They pass on aarch64 and, built for x86-64 and run
on the x86-64 machine above, on SSE4.1. Under Miri they pass for aarch64 and for x86-64
with `-C target-feature=+sse4.1` (sizes 8, 16 and 32 and one size without code of its
own). The differential fuzz target ran 1,375,828 inputs in three minutes on aarch64.

## What is left

On one thread on aarch64 the sums are still the largest share of a 20 Mbit/s encode of
clip A, 15 % of the samples, before the eight-tap filters (15 %), a block's trial and its
matrix products (17 %) and the writing (9 %). What is left of the sums is how many vectors
are measured, which the streams depend on, and the planes' 16 bits a sample, which cost
aarch64 twice the loads of 8-bit planes whatever the instructions.
