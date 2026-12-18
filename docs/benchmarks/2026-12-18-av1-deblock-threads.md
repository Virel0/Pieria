# AV1 encoder: the deblocking filter on threads, 2026-12-18

`pieria-av1enc` applied the deblocking filter on one thread, which at preset 5 was a quarter
of an inter frame's wall time on 16 threads. It now filters each plane's vertical edges by
bands of superblock rows and its horizontal edges by bands of superblock columns, each band
in a copy that is put back (`docs/decisions/av1-encoder.md`). The streams are the same byte
for byte.

Measured at preset 5 as `2026-12-18-av1-encoder-copies.md` was (60 frames at 1920 × 1080, the
deblocking filter alone, targets of 5 and 10 Mbit/s), wall time with processor time in
brackets, before and after.

aarch64, 16 cores (12 fast, 4 efficient), 16 threads, under other load, medians of three runs:

| Clip, target | Before | After |
|---|---|---|
| A, 5 Mbit/s | 2.32 s (5.44) | 2.08 s (5.35) |
| A, 10 Mbit/s | 2.91 s (8.95) | 2.18 s (8.67) |
| B, 5 Mbit/s | 1.66 s (3.19) | 1.44 s (3.58) |
| B, 10 Mbit/s | 1.90 s (4.21) | 1.73 s (4.44) |
| C, 5 Mbit/s | 2.04 s (4.24) | 1.60 s (4.08) |
| C, 10 Mbit/s | 2.08 s (4.21) | 1.97 s (4.46) |

x86-64, 4 cores without AVX, 4 threads, idle, one run:

| Clip, target | Before | After |
|---|---|---|
| A, 5 Mbit/s | 9.44 s (20.98) | 9.21 s (21.82) |
| A, 10 Mbit/s | 16.79 s (40.35) | 16.23 s (41.28) |
| B, 5 Mbit/s | 7.54 s (13.08) | 7.39 s (14.00) |
| B, 10 Mbit/s | 9.74 s (18.52) | 9.44 s (19.37) |
| C, 5 Mbit/s | 9.36 s (16.22) | 9.08 s (17.17) |
| C, 10 Mbit/s | 10.75 s (19.01) | 10.36 s (19.99) |

Wall time falls 5 to 25 % on 16 threads on aarch64, where other load moved single runs by as
much, and 2 to 4 % on 4 threads on x86-64, for 2 to 7 % more processor time there: the copies
of each band, and threads started six times a frame. On one inter frame of clip B at a fixed
quantizer the filter took 5.6 ms on one thread, 2.8 ms on 4 and 2.2 ms on 16.

With one thread nothing is copied and no thread starts.
