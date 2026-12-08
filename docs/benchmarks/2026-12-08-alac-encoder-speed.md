# ALAC encoding on one thread, 2026-12-08

`2026-12-07-matrix.md` had `pieria convert --threads 1` to ALAC at 1.60 and 1.61 times ffmpeg's
wall time on the two x86-64 machines, and the 5.1-to-stereo downmix, which also ends in ALAC, at
2.22 and 2.18. A profile of the one-thread ALAC conversion (stacks sampled on the low-power
machine) put 61% of the time in the encoder's predictor search: each channel of each frame runs
the adaptive filter three times, at orders 2, 4 and 8, to keep the cheapest, and the filter's
coefficients move after every sample, one at a time, until the error is used up.

The search now runs the three orders side by side in one pass over the samples, so that each
filter's wait for its own last result overlaps the other two's work, and moves each filter's
coefficients all at once instead of one by one with a branch after each. Where no sum can wrap,
which holds for samples below 2^24 in size (ALAC's are 16 to 21 bits once low bytes and mixing
are accounted for), the error only shrinks as it goes, so coefficient `j` moves exactly where
the error less the amounts taken before `j` still has its sign; those running amounts depend on
the samples alone. Larger samples, and a channel whose analysis stops below order 8, take the old
path. The frames are the same bytes.

## Method

The matrix's files and commands: `cd.flac` (5 minutes of 44.1 kHz 16-bit stereo) to ALAC, and
`surround.flac` (3 minutes of 48 kHz 16-bit 5.1) to stereo ALAC with `--channels 2`, against
ffmpeg with `-threads 1` before and after `-i` and Melete's arguments (`-c:a alac -movflags
+faststart -f ipod`, with `-ac 2` for the downmix). Each command started through GNU time on Linux
(`os.wait4` on the desktop), the commands taking turns, 7 runs each, the first not counted; the
median wall time, with the median processor time in brackets, and the largest peak memory of the
other six. "Main" is `pieria` at `f7718db`, built the same way as the new one: static
`x86_64-unknown-linux-musl`, release, no `target-cpu` for the Linux machines, the native release
build on the desktop. On the AVX-512 machine each row ran only while the 1-minute load was under
1.0 and no other ffmpeg ran.

Main's and the new build's files were the same bytes in every run. On the desktop, 18 more
conversions gave the same bytes from both: 24-bit stereo at 96 kHz, 32-bit stereo, 16-bit mono,
alternating full-scale extremes with a chirp, and the 5.1 file, each as it is and folded to stereo,
on 1 and 3 threads (the two mono-to-stereo requests were refused by both alike).

## Results

Low-power x86-64 (4 cores, SSE4.2), ffmpeg 9.1:

| | To ALAC | Downmix | Peak memory |
|---|---|---|---|
| Pieria main, 1 thread | 2.78 s (2.75 s) | 2.31 s (2.28 s) | 4.4, 4.3 MiB |
| Pieria new, 1 thread | 2.55 s (2.53 s) | 2.26 s (2.23 s) | 4.4 MiB |
| ffmpeg, `-threads 1` | 1.75 s (2.32 s) | 1.05 s (2.08 s) | 52.9, 53.2 MiB |
| Pieria main, default (4 threads) | 1.07 s (3.17 s) | 915 ms (2.67 s) | 17.0, 16.6 MiB |
| Pieria new, default | 921 ms (2.83 s) | 897 ms (2.62 s) | 17.7, 16.8 MiB |

AVX-512 x86-64 (16 logical cores), ffmpeg 7.0.2:

| | To ALAC | Downmix | Peak memory |
|---|---|---|---|
| Pieria main, 1 thread | 894 ms (860 ms) | 734 ms (720 ms) | 3.8, 3.6 MiB |
| Pieria new, 1 thread | 584 ms (550 ms) | 533 ms (520 ms) | 3.8 MiB |
| ffmpeg, `-threads 1` | 570 ms (760 ms) | 334 ms (760 ms) | 14.9, 15.0 MiB |
| Pieria main, default (4 threads) | 272 ms (955 ms) | 236 ms (840 ms) | 14.1, 13.8 MiB |
| Pieria new, default | 188 ms (640 ms) | 183 ms (640 ms) | 14.1, 14.0 MiB |

arm64 desktop, ffmpeg 9.0.2 (its 1-minute load was about 4 from other processes; no builds ran):

| | To ALAC | Downmix | Peak memory |
|---|---|---|---|
| Pieria main, 1 thread | 797 ms (757 ms) | 663 ms (660 ms) | 4.0, 5.0 MiB |
| Pieria new, 1 thread | 582 ms (530 ms) | 497 ms (493 ms) | 4.0 MiB |
| ffmpeg, `-threads 1` | 756 ms (1.07 s) | 512 ms (1.16 s) | 15.9, 16.2 MiB |
| Pieria main, default (4 threads) | 246 ms (840 ms) | 184 ms (763 ms) | 14.0, 15.1 MiB |
| Pieria new, default | 186 ms (612 ms) | 140 ms (592 ms) | 14.3, 15.2 MiB |

On one thread the conversion to ALAC takes 0.92 of main's wall time on the low-power machine,
0.65 on the AVX-512 one and 0.73 on the desktop; the downmix 0.98, 0.73 and 0.75. The wide
processors gain most, as they have room to run the three filters' work at once; the low-power
one gains least, and the downmix least of all there, as the predictor search is a smaller part
of it (22%, beside 18% decoding six FLAC channels).

Against ffmpeg with `-threads 1`, ALAC is now at 1.46 of its wall time on the low-power machine
(from 1.59), 1.02 on the AVX-512 one (from 1.57) and 0.77 on the desktop (from 1.05); the
downmix at 2.15, 1.60 and 0.97 (from 2.20, 2.20 and 1.29). Pieria's processor time on one thread
is now below ffmpeg's on the AVX-512 machine and the desktop, and above it on the low-power
machine (2.53 s against 2.32 s for ALAC, 2.23 s against 2.08 s for the downmix). The rest of the
gap is ffmpeg decoding, encoding and writing on separate threads with `-threads 1`.
