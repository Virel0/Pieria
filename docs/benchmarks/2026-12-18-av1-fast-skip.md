# AV1 encoder preset 5: blocks predicted well go without residual, 2026-12-18

At preset 5 a block of an inter frame was coded with its residual or without, whichever cost
less by squared error plus the multiplier times a guess at the bits. A block whose motion
search leaves at most a third of the quantizer's step a sample now goes without residual and
its transform is not tried (`docs/decisions/av1-encoder.md`). Measured as
`2026-12-18-av1-speed-rule.md` lays down, with `bench/av1_speed.py --presets 5 --tools
deblock`, against ffmpeg's `libsvtav1` at preset 10 on the same machine. In short: fewer
bits than SVT-AV1 at the same luma SSIM on all three clips on both machines, where clip A took
more before, and 13 % less wall time on x86-64. The speed rule is not met: preset 5 takes 2.6
to 6.3 times SVT-AV1's wall time.

## Choosing the threshold

On aarch64, 16 threads, bits at the same luma SSIM against SVT-AV1 preset 10 on clips A, B
and C, with the sum of the twelve encodes' processor time:

| A block goes without residual at | A | B | C | Processor time |
|---|---|---|---|---|
| never by this rule | +20.2 % | -22.6 % | -16.2 % | 63.4 s |
| a quarter of the step a sample | +4.9 % | -24.1 % | -18.2 % | 58.2 s |
| a third | -1.4 % | -26.5 % | -19.6 % | 56.3 s |
| a half | +16.9 % | -26.2 % | -19.9 % | 72.3 s |
| the whole step | +59.1 % | -19.9 % | -9.3 % | 67.9 s |

Each row ran once under other load, so the times are rough; a second run of the first row
took 62.1 s and of the fourth 59.8 s. Clip A's figures move most: its curve is nearly flat
and the two encoders share under 0.3 dB of SSIM.

## Results at a third

aarch64, 16 cores (12 fast, 4 efficient), 16 threads, under other load:

| Clip | Asked | SVT-AV1: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Pieria: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak |
|---|---|---|---|---|---|
| A | 2.5 | 2.4, 32.99 dB, 0.7619 | 0.23 s (1.6), 862 MiB | 2.6, 33.53 dB, 0.7602 | 1.38 s (3.6), 284 MiB |
| A | 5 | 7.7, 34.75 dB, 0.7707 | 0.34 s (1.9), 980 MiB | 5.2, 34.53 dB, 0.7688 | 1.33 s (4.4), 285 MiB |
| A | 10 | 17.4, 34.93 dB, 0.7876 | 0.39 s (2.4), 1005 MiB | 10.4, 33.96 dB, 0.7569 | 1.80 s (7.0), 298 MiB |
| A | 20 | 50.3, 36.24 dB, 0.8389 | 0.49 s (3.0), 1020 MiB | 20.7, 34.90 dB, 0.7739 | 2.26 s (8.6), 295 MiB |
| B | 2.5 | 5.8, 37.84 dB, 0.9852 | 0.24 s (1.3), 858 MiB | 2.7, 35.29 dB, 0.9765 | 1.02 s (2.6), 268 MiB |
| B | 5 | 11.7, 40.47 dB, 0.9894 | 0.25 s (1.4), 878 MiB | 5.2, 37.84 dB, 0.9830 | 1.14 s (2.8), 274 MiB |
| B | 10 | 22.6, 44.73 dB, 0.9938 | 0.28 s (1.5), 886 MiB | 10.3, 42.16 dB, 0.9910 | 1.40 s (3.8), 279 MiB |
| B | 20 | 37.2, 46.70 dB, 0.9957 | 0.32 s (1.7), 891 MiB | 20.7, 48.59 dB, 0.9954 | 2.03 s (5.5), 288 MiB |
| C | 2.5 | 5.8, 33.58 dB, 0.9719 | 0.31 s (1.9), 1128 MiB | 2.7, 31.29 dB, 0.9480 | 1.30 s (3.7), 448 MiB |
| C | 5 | 12.8, 35.40 dB, 0.9783 | 0.35 s (2.0), 1143 MiB | 5.2, 33.07 dB, 0.9636 | 1.28 s (3.4), 447 MiB |
| C | 10 | 27.2, 40.43 dB, 0.9879 | 0.40 s (2.2), 1152 MiB | 10.3, 36.04 dB, 0.9774 | 1.53 s (3.9), 443 MiB |
| C | 20 | 47.7, 43.75 dB, 0.9936 | 0.44 s (2.4), 1155 MiB | 20.6, 41.03 dB, 0.9899 | 2.00 s (5.6), 459 MiB |

x86-64, 4 cores without AVX, 4 threads, idle:

| Clip | Asked | SVT-AV1: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Pieria: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak |
|---|---|---|---|---|---|
| A | 2.5 | 2.6, 34.01 dB, 0.7621 | 2.39 s (6.9), 872 MiB | 2.6, 33.53 dB, 0.7602 | 7.02 s (15.8), 233 MiB |
| A | 5 | 7.3, 34.62 dB, 0.7689 | 2.61 s (7.6), 871 MiB | 5.2, 34.53 dB, 0.7688 | 8.33 s (19.4), 373 MiB |
| A | 10 | 15.2, 34.95 dB, 0.7837 | 3.07 s (8.9), 896 MiB | 10.4, 33.96 dB, 0.7569 | 13.61 s (33.9), 373 MiB |
| A | 20 | 47.0, 36.19 dB, 0.8368 | 3.81 s (10.9), 908 MiB | 20.7, 34.90 dB, 0.7739 | 16.67 s (41.5), 374 MiB |
| B | 2.5 | 5.9, 37.93 dB, 0.9855 | 2.25 s (5.5), 868 MiB | 2.6, 35.22 dB, 0.9764 | 5.76 s (11.2), 375 MiB |
| B | 5 | 11.6, 40.29 dB, 0.9893 | 2.08 s (5.6), 864 MiB | 5.2, 37.88 dB, 0.9831 | 6.52 s (12.6), 378 MiB |
| B | 10 | 21.8, 44.38 dB, 0.9936 | 2.17 s (5.8), 885 MiB | 10.3, 42.15 dB, 0.9910 | 8.49 s (17.6), 378 MiB |
| B | 20 | 37.6, 46.70 dB, 0.9957 | 2.40 s (6.5), 876 MiB | 20.7, 48.60 dB, 0.9954 | 11.57 s (25.5), 378 MiB |
| C | 2.5 | 5.5, 33.50 dB, 0.9713 | 2.85 s (8.4), 1124 MiB | 2.6, 31.27 dB, 0.9476 | 7.99 s (15.8), 412 MiB |
| C | 5 | 12.5, 35.55 dB, 0.9782 | 2.95 s (8.6), 1166 MiB | 5.2, 33.08 dB, 0.9640 | 8.01 s (15.0), 738 MiB |
| C | 10 | 25.3, 39.44 dB, 0.9864 | 3.18 s (9.0), 1165 MiB | 10.3, 36.06 dB, 0.9774 | 9.24 s (17.5), 738 MiB |
| C | 20 | 45.7, 43.55 dB, 0.9933 | 3.46 s (9.8), 1114 MiB | 20.6, 41.05 dB, 0.9899 | 12.16 s (25.0), 738 MiB |

| | aarch64 | x86-64 |
|---|---|---|
| Pieria's wall time over SVT-AV1's | 3.7 to 6.3 | 2.6 to 4.8 |
| Pieria's processor time over SVT-AV1's | 1.7 to 3.2 | 1.7 to 3.9 |
| Pieria's peak memory | 268 to 459 MiB | 233 to 738 MiB |
| SVT-AV1's peak memory | 858 to 1,155 MiB | 864 to 1,166 MiB |
| Bits at the same luma SSIM, clips A, B, C | -1.5 %, -26.6 %, -21.0 % | -10.3 %, -27.0 %, -22.0 % |
| The same before the change | +20.4 %, -22.6 %, -17.7 % | +8.9 %, -23.2 %, -18.0 % |

On x86-64 the twelve encodes took 115.4 s of wall time and 250.6 s of processor time, against
132.4 s and 291.0 s before the change on the same idle machine: 13 % and 14 % less.
