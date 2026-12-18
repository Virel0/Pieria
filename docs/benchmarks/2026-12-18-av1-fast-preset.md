# AV1 encoder preset 5 against SVT-AV1, 2026-12-18

The first step towards the speed rule for AV1 encoding on the processor: preset 5, the fast
search (`docs/decisions/av1-encoder.md`), measured as `2026-12-18-av1-speed-rule.md` lays
down, against ffmpeg's `libsvtav1` at preset 10 on the same machine. In short: Pieria's wall
time falls from 24 to 59 times SVT-AV1's to 4.7 to 7.4 times on aarch64, and from 24 to 40
times to 3.3 to 6.3 times on x86-64, still with fewer bits at the same luma SSIM on clips B
and C, but more on clip A. The rule is not met.

## Method

As the earlier document, with `bench/av1_speed.py --presets 5 --tools deblock`: preset 5 with
the deblocking filter alone, since CDEF and loop restoration still choose their parameters as
preset 4 does and take longer than the search. Twelve encodes by each encoder on each machine,
once each; every Pieria stream decoded by dav1d to the encoder's reconstruction, bit for bit,
and the streams of 16 threads and of one have the same sizes and scores.

## Results

aarch64, 16 cores (12 fast, 4 efficient), 16 threads, under other load:

| Clip | Asked | SVT-AV1: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Pieria: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak |
|---|---|---|---|---|---|
| A | 2.5 | 2.4, 32.99 dB, 0.7618 | 0.27 s (1.6), 885 MiB | 2.6, 33.30 dB, 0.7573 | 1.86 s (4.6), 274 MiB |
| A | 5 | 7.4, 34.72 dB, 0.7703 | 0.32 s (2.0), 926 MiB | 5.2, 34.42 dB, 0.7671 | 1.98 s (5.8), 284 MiB |
| A | 10 | 17.5, 34.94 dB, 0.7879 | 0.40 s (2.5), 972 MiB | 10.3, 33.77 dB, 0.7537 | 2.86 s (9.4), 297 MiB |
| A | 20 | 48.5, 36.17 dB, 0.8345 | 0.63 s (3.0), 1043 MiB | 20.7, 34.80 dB, 0.7711 | 3.75 s (12.4), 295 MiB |
| B | 2.5 | 5.8, 37.84 dB, 0.9853 | 0.26 s (1.3), 882 MiB | 2.6, 35.20 dB, 0.9759 | 1.49 s (3.0), 267 MiB |
| B | 5 | 11.7, 40.47 dB, 0.9894 | 0.27 s (1.4), 895 MiB | 5.2, 37.72 dB, 0.9825 | 2.00 s (3.5), 276 MiB |
| B | 10 | 22.5, 44.73 dB, 0.9938 | 0.50 s (1.9), 899 MiB | 10.3, 42.05 dB, 0.9905 | 3.08 s (6.0), 292 MiB |
| B | 20 | 37.3, 46.71 dB, 0.9957 | 0.51 s (2.1), 923 MiB | 20.7, 48.52 dB, 0.9953 | 2.90 s (6.9), 291 MiB |
| C | 2.5 | 5.6, 33.52 dB, 0.9719 | 0.37 s (1.9), 1113 MiB | 2.6, 31.25 dB, 0.9482 | 1.86 s (4.3), 453 MiB |
| C | 5 | 13.0, 35.55 dB, 0.9786 | 0.40 s (2.0), 1136 MiB | 5.2, 33.03 dB, 0.9634 | 1.86 s (4.2), 451 MiB |
| C | 10 | 28.6, 40.96 dB, 0.9888 | 0.43 s (2.3), 1152 MiB | 10.3, 35.98 dB, 0.9767 | 2.13 s (4.8), 451 MiB |
| C | 20 | 48.0, 43.74 dB, 0.9937 | 0.48 s (2.5), 1158 MiB | 20.6, 41.02 dB, 0.9895 | 2.88 s (6.6), 456 MiB |

x86-64, 4 cores without AVX, 4 threads, partly under other load; four of the points run again
on the idle machine took the same time within 1 %:

| Clip | Asked | SVT-AV1: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Pieria: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak |
|---|---|---|---|---|---|
| A | 2.5 | 2.6, 34.01 dB, 0.7621 | 2.89 s (7.2), 881 MiB | 2.6, 33.30 dB, 0.7573 | 11.24 s (21.9), 232 MiB |
| A | 5 | 7.3, 34.62 dB, 0.7689 | 2.63 s (7.6), 864 MiB | 5.2, 34.42 dB, 0.7671 | 11.36 s (26.7), 372 MiB |
| A | 10 | 14.9, 34.92 dB, 0.7833 | 3.10 s (9.0), 897 MiB | 10.3, 33.77 dB, 0.7537 | 19.38 s (47.5), 374 MiB |
| A | 20 | 46.8, 36.22 dB, 0.8365 | 3.91 s (10.9), 888 MiB | 20.7, 34.80 dB, 0.7711 | 24.73 s (61.5), 374 MiB |
| B | 2.5 | 5.7, 37.76 dB, 0.9850 | 2.23 s (5.6), 867 MiB | 2.7, 35.22 dB, 0.9761 | 7.42 s (13.4), 375 MiB |
| B | 5 | 11.8, 40.31 dB, 0.9895 | 2.06 s (5.6), 867 MiB | 5.2, 37.74 dB, 0.9825 | 8.50 s (15.1), 378 MiB |
| B | 10 | 22.0, 44.47 dB, 0.9937 | 2.18 s (5.8), 868 MiB | 10.3, 42.06 dB, 0.9905 | 10.78 s (20.9), 378 MiB |
| B | 20 | 37.4, 46.71 dB, 0.9957 | 2.40 s (6.5), 880 MiB | 20.7, 48.52 dB, 0.9953 | 14.29 s (30.9), 378 MiB |
| C | 2.5 | 5.5, 33.54 dB, 0.9714 | 2.86 s (8.4), 1133 MiB | 2.6, 31.26 dB, 0.9476 | 10.15 s (19.1), 413 MiB |
| C | 5 | 12.6, 35.62 dB, 0.9784 | 3.14 s (8.8), 1137 MiB | 5.2, 33.00 dB, 0.9631 | 10.73 s (18.8), 738 MiB |
| C | 10 | 25.6, 39.48 dB, 0.9866 | 3.27 s (9.1), 1155 MiB | 10.3, 35.96 dB, 0.9765 | 11.99 s (21.7), 738 MiB |
| C | 20 | 45.9, 43.59 dB, 0.9933 | 3.56 s (9.9), 1148 MiB | 20.6, 41.03 dB, 0.9895 | 15.24 s (30.1), 738 MiB |

| | aarch64 | x86-64 |
|---|---|---|
| Pieria's wall time over SVT-AV1's | 4.7 to 7.4 | 3.3 to 6.3 |
| Pieria's processor time over SVT-AV1's | 2.1 to 4.1 | 2.1 to 5.6 |
| Pieria's peak memory | 267 to 456 MiB | 232 to 738 MiB |
| SVT-AV1's peak memory | 882 to 1,158 MiB | 864 to 1,155 MiB |
| Bits at the same luma SSIM, clips A, B, C | +20.2 %, -22.6 %, -16.2 % | +9.3 %, -22.1 %, -17.9 % |

On one thread on aarch64 preset 5 took 8.5 to 21.3 times SVT-AV1's wall time and 1.7 to 3.4
times its processor time.

## Reading it

- Clip A is where preset 5 falls behind SVT-AV1 in bits. Its curve is nearly flat and not
  monotone (33.77 dB at 10 Mbit/s under 34.42 dB at 5 Mbit/s): temporal noise that neither
  encoder can predict, and the two curves share only 0.17 dB of SSIM, so the figure is rough.
  At a fixed quantizer preset 5 spends about 35 % more bytes than preset 4 on this clip
  for the same PSNR-Y, against about 20 % on clips B and C. The cause was looked for in the
  split thresholds, the motion search's range and rate term, intra blocks and the deblocking
  levels, and not found.
- Threads help little: 16 threads take 1.4 to 2.9 times less wall time than one. On a 1080p frame of clip
  B on one thread, the search takes about 30 ms of an inter frame's 42 ms, the deblocking
  filter 6.5 ms, writing the tile 4 ms and copying the picture in 2 ms; on 16 threads the
  search still takes 16 ms, and the rest runs on one thread. The key frame's search, which is
  preset 4's, takes 310 ms on one thread.
- Next: the wavefront's waiting and copying, the stages that run on one thread, then the
  processor time of the transform, prediction and filters, and the key frame.
