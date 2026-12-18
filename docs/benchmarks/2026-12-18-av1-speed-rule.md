# The comparison for AV1 encoding on the processor, 2026-12-18

What `pieria-av1enc` has to match before an app moves its AV1 encoding on the processor from
ffmpeg to Pieria (`docs/decisions/speed-and-memory.md`, `docs/decisions/av1-encoder.md`), and
where it stands before any work on speed. In short: at the fastest preset and default threads
Pieria takes 24 to 59 times SVT-AV1's wall time on aarch64 and 24 to 40 times on x86-64, with
a third to two thirds of its memory, for 16 to 45 % fewer bits at the same luma SSIM. The rule is
far from met; the bits and the memory are what there is to trade for time.

## What it is compared with

Melete's transcode for HLS, when no GPU encodes, runs ffmpeg's `libsvtav1` at preset 10 with
a target bit rate and a key frame every 6 seconds, on ffmpeg's default threads:

    ffmpeg -i SOURCE -c:v libsvtav1 -preset 10 -dolbyvision 0 -b:v RATE \
        -force_key_frames "expr:gte(t,n_forced*6)" ...

RATE is 10 Mbit/s for a picture 1080 lines high (25 at 2160, 16 at 1440, 5 at 720, 2.5 below),
or less where the viewer's limit is lower; the picture keeps the source's 8 or 10 bits. That
command, on raw video in and an IVF file out, is the comparison. Earlier numbers in the
decision used preset 8 with a fixed quantizer, which is slower than what the app runs.

## Method

`bench/av1_speed.py` makes three synthetic clips of 60 frames at 1920 × 1080 and 30 frames a
second with ffmpeg's sources, of the kinds the encoder's presets were measured on:

| Clip | Source | Samples |
|---|---|---|
| A | `testsrc2` with `noise=alls=8:allf=t` | 8 bits |
| B | `mandelbrot` | 8 bits |
| C | `mandelbrot` with `start_scale=1.5` | 10 bits |

Each is encoded at 2.5, 5, 10 and 20 Mbit/s by the command above and by the example
`av1_encode` with the same target, a key frame every 180 frames, all three in-loop filters and
a named preset and thread count. Every stream is decoded by dav1d and scored against its source
with ffmpeg's `psnr` and `ssim` filters; Pieria's reconstruction must equal dav1d's frames,
or the run stops. Wall time, processor time and peak memory are those of the encoding process
alone. `bench/bd_rate.py` turns the four points of each clip into the bits Pieria spends for
the same luma SSIM (BD-rate, SVT-AV1 as the anchor).

Speed counts only at comparable quality and size. The two encoders land on different sizes for
the same target (SVT-AV1 spends up to three times the target on clips this short, Pieria
within 7 % of it), so the tables give each one's own bit rate and scores, and the BD-rate says
how the curves compare. An encoder that is faster but needs more bits than SVT-AV1 for the same
SSIM does not meet the rule.

The limits of this method: the clips are synthetic, since the repository holds no camera or
film material, and 2 seconds long, so neither encoder's rate control settles and SVT-AV1's
start-up weighs on its time. Each encode ran once. The example reads the whole clip into
memory, 178 MiB for clips A and B and 356 MiB for clip C, which ffmpeg
does not; Pieria's peak memory below includes that.

The comparison runs on two machines, both encoders on the same one each time. A third, with
AVX2 and AVX-512, has no SVT-AV1 to compare with and is used only to time Pieria's own vector
code.

## Results before any work on speed

Pieria at preset 4, its fastest, on as many threads as the machine has processors; commit
9c73a3c5.

aarch64, 16 cores (12 fast, 4 efficient), ffmpeg 9.0.2 with SVT-AV1 4.2.0, dav1d 1.5.4, under
other load:

| Clip | Asked | SVT-AV1: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Pieria: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak |
|---|---|---|---|---|---|
| A | 2.5 | 2.4, 33.01 dB, 0.7619 | 0.30 s (1.7), 882 MiB | 2.6, 34.16 dB, 0.7647 | 10.34 s (32.2), 309 MiB |
| A | 5 | 7.6, 34.76 dB, 0.7708 | 0.28 s (1.9), 905 MiB | 5.2, 34.90 dB, 0.7728 | 11.64 s (35.3), 312 MiB |
| A | 10 | 16.7, 34.80 dB, 0.7860 | 0.36 s (2.4), 957 MiB | 10.3, 34.96 dB, 0.7765 | 12.43 s (42.7), 320 MiB |
| A | 20 | 50.2, 36.27 dB, 0.8388 | 0.50 s (3.0), 1009 MiB | 21.1, 35.57 dB, 0.7909 | 14.78 s (55.2), 324 MiB |
| B | 2.5 | 5.8, 37.85 dB, 0.9852 | 0.24 s (1.3), 869 MiB | 2.6, 36.27 dB, 0.9792 | 11.31 s (40.1), 327 MiB |
| B | 5 | 13.3, 42.03 dB, 0.9907 | 0.88 s (1.9), 920 MiB | 5.2, 39.22 dB, 0.9865 | 21.14 s (52.8), 334 MiB |
| B | 10 | 22.6, 44.81 dB, 0.9939 | 0.30 s (1.5), 908 MiB | 10.3, 43.70 dB, 0.9932 | 17.55 s (54.5), 324 MiB |
| B | 20 | 37.4, 46.71 dB, 0.9957 | 0.33 s (1.8), 910 MiB | 20.7, 50.23 dB, 0.9967 | 16.21 s (58.7), 324 MiB |
| C | 2.5 | 5.6, 33.51 dB, 0.9719 | 0.39 s (2.0), 1153 MiB | 2.7, 32.04 dB, 0.9528 | 11.67 s (44.5), 494 MiB |
| C | 5 | 12.5, 35.49 dB, 0.9782 | 0.61 s (2.4), 1166 MiB | 5.2, 34.11 dB, 0.9692 | 14.45 s (49.1), 503 MiB |
| C | 10 | 29.9, 41.47 dB, 0.9895 | 0.52 s (2.6), 1159 MiB | 10.3, 37.39 dB, 0.9825 | 16.02 s (58.3), 489 MiB |
| C | 20 | 47.6, 43.73 dB, 0.9936 | 0.49 s (2.6), 1150 MiB | 20.6, 42.72 dB, 0.9931 | 17.88 s (66.1), 487 MiB |

x86-64, 4 cores without AVX, ffmpeg 9.1 with SVT-AV1 4.3.0, dav1d 1.5.5, idle:

| Clip | Asked | SVT-AV1: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Pieria: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak |
|---|---|---|---|---|---|
| A | 2.5 | 2.6, 34.01 dB, 0.7621 | 2.36 s (6.8), 853 MiB | 2.6, 34.16 dB, 0.7647 | 58.01 s (139.8), 250 MiB |
| A | 5 | 7.3, 34.62 dB, 0.7689 | 2.62 s (7.6), 858 MiB | 5.2, 34.90 dB, 0.7728 | 65.02 s (156.0), 373 MiB |
| A | 10 | 14.7, 34.88 dB, 0.7828 | 3.09 s (8.9), 882 MiB | 10.3, 34.96 dB, 0.7765 | 96.39 s (194.8), 373 MiB |
| A | 20 | 47.1, 36.20 dB, 0.8369 | 4.50 s (11.1), 879 MiB | 21.1, 35.57 dB, 0.7909 | 180.21 s (271.2), 374 MiB |
| B | 2.5 | 5.7, 37.75 dB, 0.9850 | 2.98 s (5.8), 861 MiB | 2.6, 36.28 dB, 0.9792 | 74.60 s (171.4), 375 MiB |
| B | 5 | 11.7, 40.38 dB, 0.9895 | 2.18 s (5.6), 885 MiB | 5.2, 39.22 dB, 0.9865 | 71.79 s (184.8), 378 MiB |
| B | 10 | 22.2, 44.56 dB, 0.9937 | 2.17 s (5.8), 868 MiB | 10.3, 43.70 dB, 0.9931 | 81.40 s (211.7), 378 MiB |
| B | 20 | 37.6, 46.70 dB, 0.9957 | 2.56 s (6.5), 879 MiB | 20.7, 50.23 dB, 0.9968 | 95.69 s (249.5), 379 MiB |
| C | 2.5 | 5.5, 33.51 dB, 0.9713 | 2.86 s (8.4), 1141 MiB | 2.7, 32.03 dB, 0.9528 | 69.15 s (176.5), 430 MiB |
| C | 5 | 12.5, 35.54 dB, 0.9782 | 2.95 s (8.6), 1135 MiB | 5.2, 33.96 dB, 0.9690 | 74.91 s (188.3), 738 MiB |
| C | 10 | 25.6, 39.48 dB, 0.9865 | 3.11 s (9.0), 1142 MiB | 10.3, 37.39 dB, 0.9825 | 98.90 s (232.1), 738 MiB |
| C | 20 | 46.0, 43.58 dB, 0.9933 | 4.00 s (10.1), 1157 MiB | 20.6, 42.73 dB, 0.9931 | 134.06 s (302.2), 738 MiB |

| | aarch64 | x86-64 |
|---|---|---|
| Pieria's wall time over SVT-AV1's | 24 to 59 | 24 to 40 |
| Pieria's processor time over SVT-AV1's | 18 to 36 | 20 to 38 |
| Pieria's peak memory | 309 to 503 MiB | 250 to 738 MiB |
| SVT-AV1's peak memory | 869 to 1,166 MiB | 853 to 1,157 MiB |
| Bits at the same luma SSIM, clips A, B, C | -15.8 %, -43.7 %, -41.4 % | -19.0 %, -44.9 %, -44.1 % |

On aarch64, preset 4 on one thread took 64 to 213 times SVT-AV1's wall time, and the default
preset 2 on 16 threads 34 to 165 times, for 21.5 %, 47.0 % and 42.4 % fewer bits.

## What follows from it

- The gap is in the search, not in single routines: SVT-AV1 at preset 10 spends 22 to 50 ms of
  processor time on a frame on aarch64, Pieria at preset 4 from 0.5 to 1.1 s. Presets that try
  each block once come first, then the in-loop filters' choices, threads, and vector code.
- Pieria has bits to give: a faster preset may spend about 19 % more than preset 4 does on
  clip A, and over 70 % more on B and C, before it falls behind SVT-AV1.
- Memory is not the constraint: SVT-AV1 holds about 0.9 to 1.2 GiB at this size.
- Clips B and C are comparable within a machine only: ffmpeg's `mandelbrot` source gives
  different frames on the two machines' ffmpeg builds (`testsrc2` with noise gives the same),
  so Pieria's streams of B and C differ between them too (656,374 against 657,858 bytes for
  clip B at 2.5 Mbit/s), while clip A's are the same.
