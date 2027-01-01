# Every job of a media server, Pieria against ffmpeg, 2026-12-31

`bench/compare.py`'s full run before v0.1.0 (`docs/decisions/whole-comparison.md` says how it
works and what counts as right). The first was `2026-12-27-whole-comparison.md`. Every job that
both sides could do gave a right answer, and all but one meet the target: no more wall time than
ffmpeg, within 3 %, and no more peak memory.

| Machine | Jobs | Meets the target | Slower | Heavier | Not measured | Median ratio |
|---|---|---|---|---|---|---|
| Low-power x86-64, processor | 107 | 106 | 1 | 0 | 0 | 0.61 |
| arm64 desktop, processor | 107 | 105 | 0 | 0 | 2 | 0.56 |
| Low-power x86-64, VA-API | 10 | 10 | 0 | 0 | 0 | 0.94 |
| x86-64 with an NVIDIA card | 10 | 10 | 0 | 0 | 0 | 0.77 |

Peak memory is at most 0.91 of ffmpeg's in any job.

## Method

- **Pieria** is main after #775, in a build a little older than the last fixes from review in #773
  and #774. They change one line of a playlist and what happens after a refused picture. For
  x86-64 it is a release build against glibc.
- **ffmpeg** is 9.1 on the low-power machine, 9.0.2 on arm64 and 6.1.1 beside the NVIDIA card,
  each the system's own build. On the low-power machine SVT-AV1 runs with `asm=sse4_1`: left to
  itself it uses no SIMD on a processor without AVX and takes several times as long.
- **The low-power machine** has 4 cores, SSE4.2 and no AVX; the arm64 desktop has 16 cores.
- **The files** are 30-second clips of Sintel, a freely licensed film, made by
  `bench/compare_files.py`, some damaged or cut short on purpose, and the whole film for the jobs
  that say so.
- **Runs:** three of each side, taking turns. The tables give the median wall time, Pieria's first,
  and the largest peak memory. A ratio above 1 means Pieria is slower. What misses the target by
  more than 3 % is in bold.
- **Measured again:** 10-bit H.264 decoded alone on arm64 gave 1.06 over three runs in which both
  sides took far longer than usual. Nine runs gave 0.86, which the table has.
- **On NVIDIA** both sides decode with NVDEC and encode with NVENC. On the low-power GPU both use
  VA-API. That GPU has no AV1 decoder, so both decode AV1 on the processor there.

## Where Pieria is behind

- **8-bit H.264 decoded alone** on the low-power machine takes 1.03 times ffmpeg's time. That is
  v0.1.0's exception in `docs/decisions/speed-and-memory.md`, followed up in #730. The whole
  transcodes of the same file are faster than ffmpeg's.
- **Level, not ahead:** VP8 decoded alone and AV1 to H.264 on the low-power machine, 1.01 each, and
  AV1 through VA-API, 1.02.
- **Processor time.** Some jobs end sooner by using more threads and take more processor time in
  all. On the low-power machine: the credits search of AV1 1.46 times ffmpeg's, AV1 and VP9 decoded
  alone 1.15, 8-bit H.264 1.07. On arm64: H.265 decoded alone 1.48, VP9 1.14, AV1 1.11. No whole
  transcode here takes over 1.05 times ffmpeg's, but to AV1 on a processor with AVX-512 they do
  (`2026-12-31-av1-live-speed.md`).
- **ffmpeg with a faster NVENC preset.** The table compares the same preset on both sides. With
  `p1` or `p2` ffmpeg takes less time than Pieria in three of the ten NVIDIA jobs: Pieria takes
  1.08 times as long for H.264 at its own size, 1.25 for 10-bit H.265 to H.265 and 1.26 for three
  jobs at once. In the first two ffmpeg's pictures are about as good.

## Limits

- Not measured: burned-in subtitles and tone mapping on arm64, whose ffmpeg lacks the filters.
- One film. Grain, animation and interlaced video may give other ratios;
  `2026-12-31-av1-live-speed.md` has other films and a machine with AVX-512 for AV1.
- The ffmpeg beside the NVIDIA card is older than the others.
- Jobs under 20 ms are timed no better than to a few milliseconds.

## Results

### Probe

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| h264.mkv | 0.006 / 0.098 | 0.06 | 13 / 59 | 0.005 / 0.029 | 0.17 | 4 / 22 |
| h264.mp4 | 0.007 / 0.100 | 0.07 | 13 / 59 | 0.004 / 0.026 | 0.15 | 4 / 22 |
| h264.ts | 0.007 / 0.106 | 0.06 | 13 / 63 | 0.004 / 0.029 | 0.15 | 4 / 26 |
| h264.m2ts | 0.008 / 0.106 | 0.08 | 13 / 63 | 0.004 / 0.029 | 0.15 | 4 / 26 |
| mpeg2.mpg | 0.008 / 0.091 | 0.09 | 11 / 54 | 0.004 / 0.023 | 0.20 | 3 / 16 |
| mpeg4.avi | 0.005 / 0.090 | 0.06 | 10 / 57 | 0.004 / 0.022 | 0.17 | 3 / 14 |
| vp9.webm | 0.007 / 0.100 | 0.07 | 12 / 54 | 0.004 / 0.027 | 0.14 | 3 / 16 |
| music.flac | 0.007 / 0.088 | 0.08 | 11 / 51 | 0.004 / 0.021 | 0.17 | 2 / 13 |
| music.mp3 | 0.005 / 0.089 | 0.06 | 11 / 54 | 0.004 / 0.022 | 0.17 | 3 / 13 |
| music-aac.m4a | 0.005 / 0.088 | 0.06 | 13 / 53 | 0.004 / 0.022 | 0.17 | 3 / 15 |
| music.opus | 0.009 / 0.089 | 0.10 | 11 / 52 | 0.004 / 0.022 | 0.18 | 3 / 13 |
| music.wav | 0.005 / 0.124 | 0.04 | 10 / 52 | 0.004 / 0.044 | 0.09 | 2 / 14 |
| wmv.wmv | 0.006 / 0.087 | 0.07 | 11 / 57 | 0.004 / 0.022 | 0.18 | 3 / 16 |
| mpeg1.mpg | 0.010 / 0.090 | 0.11 | 11 / 57 | 0.004 / 0.022 | 0.18 | 3 / 15 |
| damaged.mkv | 0.008 / 0.098 | 0.08 | 13 / 59 | 0.004 / 0.026 | 0.15 | 4 / 22 |
| damaged.ts | 0.009 / 0.103 | 0.08 | 13 / 63 | 0.004 / 0.029 | 0.15 | 4 / 26 |
| cut-short.mkv | 0.006 / 0.099 | 0.06 | 12 / 59 | 0.004 / 0.026 | 0.15 | 4 / 22 |
| a whole film | 0.006 / 0.094 | 0.06 | 12 / 59 | 0.004 / 0.024 | 0.16 | 3 / 22 |

### Keyframes

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| h264.mkv | 0.006 / 0.192 | 0.03 | 12 / 59 | 0.004 / 0.052 | 0.07 | 4 / 23 |
| h264.mp4 | 0.006 / 0.192 | 0.03 | 13 / 59 | 0.004 / 0.054 | 0.07 | 4 / 23 |
| h264.ts | 0.013 / 0.209 | 0.06 | 14 / 63 | 0.006 / 0.060 | 0.10 | 4 / 27 |
| hevc.mkv | 0.007 / 0.167 | 0.04 | 11 / 53 | 0.004 / 0.042 | 0.09 | 3 / 14 |
| a whole film | 0.005 / 0.196 | 0.03 | 12 / 61 | 0.004 / 0.053 | 0.08 | 4 / 23 |

### Subtitles

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| to webvtt | 0.009 / 0.108 | 0.08 | 13 / 65 | 0.006 / 0.030 | 0.19 | 4 / 28 |
| to ass | 0.009 / 0.103 | 0.09 | 13 / 64 | 0.005 / 0.030 | 0.18 | 4 / 28 |
| attached fonts | 0.006 / 0.157 | 0.04 | 13 / 89 | 0.005 / 0.052 | 0.09 | 4 / 85 |

### Loudness

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| music.flac | 0.649 / 8.10 | 0.08 | 19 / 97 | 0.260 / 4.88 | 0.05 | 10 / 72 |
| music-aac.m4a | 0.653 / 7.86 | 0.08 | 19 / 96 | 0.263 / 4.81 | 0.05 | 7 / 68 |
| music.mp3 | 0.642 / 7.83 | 0.08 | 16 / 97 | 0.292 / 4.79 | 0.06 | 7 / 68 |
| sound-ac3.mka | 1.83 / 32.73 | 0.06 | 19 / 184 | 0.707 / 12.61 | 0.06 | 10 / 170 |
| sound-truehd.mka | 1.82 / 34.57 | 0.05 | 15 / 207 | 0.708 / 13.04 | 0.05 | 5 / 194 |

### Sound

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| analysis: samples and loudness | 0.716 / 8.14 | 0.09 | 16 / 97 | 0.280 / 4.95 | 0.06 | 6 / 72 |
| fingerprint window | 0.809 / 0.846 | 0.96 | 19 / 62 | 0.246 / 0.415 | 0.59 | 7 / 24 |

### Decode sound

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| music.flac | 0.202 / 0.333 | 0.61 | 14 / 53 | 0.060 / 0.200 | 0.30 | 5 / 16 |
| music-alac.m4a | 0.219 / 0.343 | 0.64 | 18 / 54 | 0.053 / 0.066 | 0.80 | 6 / 19 |
| music.wav | 0.090 / 0.154 | 0.58 | 18 / 54 | 0.025 / 0.065 | 0.38 | 8 / 16 |
| music.wv | 0.446 / 0.461 | 0.97 | 13 / 54 | 0.150 / 0.217 | 0.69 | 4 / 17 |
| music-aac.m4a | 0.277 / 0.353 | 0.78 | 17 / 55 | 0.091 / 0.143 | 0.63 | 5 / 16 |
| music.mp3 | 0.265 / 0.340 | 0.78 | 14 / 55 | 0.104 / 0.184 | 0.56 | 6 / 15 |
| music.opus | 0.681 / 0.797 | 0.86 | 18 / 53 | 0.261 / 0.392 | 0.67 | 9 / 15 |
| music.ogg | 0.275 / 0.375 | 0.73 | 18 / 54 | 0.088 / 0.145 | 0.61 | 9 / 16 |
| sound-ac3.mka | 0.589 / 0.748 | 0.79 | 15 / 54 | 0.173 / 0.219 | 0.79 | 6 / 16 |
| sound-eac3.mka | 0.591 / 0.751 | 0.79 | 16 / 54 | 0.172 / 0.219 | 0.79 | 6 / 16 |
| sound-dts.mka | 0.931 / 1.06 | 0.88 | 16 / 56 | 0.348 / 0.428 | 0.81 | 5 / 16 |
| sound-truehd.mka | 1.70 / 2.22 | 0.77 | 14 / 55 | 0.513 / 1.57 | 0.33 | 4 / 15 |

### Convert music

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| to alac | 0.565 / 1.01 | 0.56 | 23 / 54 | 0.113 / 0.520 | 0.22 | 12 / 17 |
| to flac | 0.324 / 0.561 | 0.58 | 25 / 59 | 0.071 / 0.368 | 0.19 | 13 / 23 |
| to aac | 1.34 / 6.58 | 0.20 | 23 / 55 | 0.256 / 2.80 | 0.09 | 12 / 18 |
| to opus | 2.48 / 2.93 | 0.84 | 23 / 55 | 0.922 / 1.46 | 0.63 | 11 / 17 |
| to mp3 | 1.33 / 4.17 | 0.32 | 23 / 53 | 0.360 / 1.62 | 0.22 | 12 / 16 |

### Seek previews

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| h264.mkv | 0.151 / 0.281 | 0.54 | 52 / 89 | 0.062 / 0.138 | 0.45 | 53 / 74 |
| h264-10.mkv | 0.161 / 0.292 | 0.55 | 70 / 95 | 0.063 / 0.147 | 0.43 | 63 / 81 |
| hevc.mkv | 0.154 / 0.356 | 0.43 | 50 / 123 | 0.056 / 0.145 | 0.38 | 50 / 114 |
| hevc-10.mkv | 0.163 / 0.397 | 0.41 | 73 / 147 | 0.058 / 0.185 | 0.31 | 77 / 136 |
| av1.mkv | 0.127 / 0.173 | 0.74 | 47 / 103 | 0.044 / 0.055 | 0.80 | 42 / 121 |
| mpeg2.ts | 0.116 / 0.263 | 0.44 | 32 / 84 | 0.042 / 0.071 | 0.60 | 25 / 51 |
| mpeg2.mpg | 0.101 / 0.168 | 0.60 | 21 / 86 | 0.039 / 0.057 | 0.68 | 18 / 52 |
| vp9.webm | 0.116 / 2.36 | 0.05 | 37 / 87 | 0.044 / 0.776 | 0.06 | 33 / 92 |
| vp8.webm | 0.119 / 0.185 | 0.64 | 31 / 77 | 0.044 / 0.080 | 0.55 | 24 / 46 |
| mpeg4.avi | 0.073 / 0.179 | 0.41 | 22 / 78 | 0.031 / 0.054 | 0.57 | 15 / 45 |

### Credits search

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| h264.mkv | 1.17 / 1.48 | 0.79 | 65 / 102 | 0.192 / 0.277 | 0.69 | 100 / 124 |
| h264-10.mkv | 1.57 / 1.88 | 0.84 | 83 / 127 | 0.233 / 0.393 | 0.59 | 153 / 176 |
| hevc.mkv | 1.20 / 2.42 | 0.49 | 50 / 107 | 0.282 / 0.471 | 0.60 | 83 / 138 |
| av1.mkv | 2.55 / 2.72 | 0.94 | 109 / 137 | 0.506 / 0.601 | 0.84 | 129 / 149 |
| mpeg2.ts | 0.681 / 0.945 | 0.72 | 32 / 74 | 0.119 / 0.148 | 0.80 | 26 / 39 |
| vp9.webm | 1.70 / 2.34 | 0.73 | 59 / 85 | 0.497 / 0.771 | 0.64 | 77 / 85 |
| vp8.webm | 1.37 / 1.50 | 0.91 | 40 / 79 | 0.226 / 0.287 | 0.79 | 55 / 73 |

### Decode video

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| h264.mkv | 1.94 / 1.88 | **1.03** | 60 / 135 | 0.286 / 0.286 | 1.00 | 109 / 166 |
| h264-10.mkv | 2.74 / 2.80 | 0.98 | 87 / 210 | 0.325 / 0.376 | 0.86 | 197 / 269 |
| hevc.mkv | 2.30 / 2.71 | 0.85 | 51 / 138 | 0.501 / 0.499 | 1.00 | 76 / 164 |
| hevc-10.mkv | 2.92 / 3.79 | 0.77 | 85 / 199 | 0.409 / 0.979 | 0.42 | 135 / 287 |
| av1.mkv | 3.16 / 3.60 | 0.88 | 109 / 179 | 0.553 / 0.617 | 0.90 | 132 / 178 |
| vp9.webm | 2.53 / 2.66 | 0.95 | 65 / 122 | 0.520 / 0.767 | 0.68 | 88 / 122 |
| vp8.webm | 1.86 / 1.83 | 1.01 | 42 / 115 | 0.259 / 0.284 | 0.91 | 59 / 117 |

### Copy video

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| H.264, sound to AAC | 0.617 / 1.10 | 0.56 | 26 / 69 | 0.154 / 0.406 | 0.38 | 19 / 30 |
| H.264, sound kept | 0.021 / 0.129 | 0.16 | 24 / 64 | 0.014 / 0.045 | 0.30 | 17 / 26 |
| H.265, sound kept | 0.015 / 0.105 | 0.14 | 18 / 54 | 0.015 / 0.038 | 0.41 | 11 / 19 |
| H.264 in a transport stream | 0.028 / 0.136 | 0.20 | 23 / 69 | 0.016 / 0.054 | 0.31 | 16 / 32 |
| H.264, a file cut short | 0.017 / 0.117 | 0.14 | 23 / 63 | 0.015 / 0.041 | 0.36 | 15 / 26 |
| a whole film | 0.346 / 0.705 | 0.49 | 47 / 85 | 0.251 / 0.327 | 0.77 | 59 / 120 |

### Transcode, processor

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| H.264 to 720 lines | 9.89 / 10.72 | 0.92 | 137 / 319 | 0.993 / 1.28 | 0.77 | 223 / 493 |
| 10-bit H.264 to 720 lines | 10.73 / 10.96 | 0.98 | 165 / 339 | 1.03 / 1.38 | 0.75 | 299 / 545 |
| H.265 to 720 lines | 9.76 / 11.23 | 0.87 | 128 / 326 | 1.02 / 1.30 | 0.79 | 183 / 507 |
| 10-bit H.265 to 720 lines | 10.76 / 12.02 | 0.90 | 154 / 367 | 1.13 / 1.69 | 0.67 | 241 / 564 |
| AV1 to 720 lines | 11.12 / 10.99 | 1.01 | 185 / 363 | 1.16 / 1.40 | 0.83 | 248 / 509 |
| MPEG-2 to 720 lines | 9.23 / 10.19 | 0.91 | 111 / 292 | 0.943 / 1.26 | 0.75 | 137 / 404 |
| VP9 to 720 lines | 10.51 / 11.34 | 0.93 | 149 / 312 | 1.12 / 1.42 | 0.79 | 218 / 452 |
| VP8 to 720 lines | 9.97 / 11.09 | 0.90 | 125 / 299 | 1.05 / 1.42 | 0.74 | 206 / 444 |
| MPEG-4 Part 2 to 720 lines | 7.44 / 9.57 | 0.78 | 98 / 281 | 0.804 / 1.18 | 0.68 | 122 / 401 |
| H.264 in a transport stream, to 720 lines | 9.92 / 10.82 | 0.92 | 141 / 321 | 1.05 / 1.33 | 0.79 | 225 / 492 |
| a damaged transport stream, to 720 lines | 9.93 / 10.80 | 0.92 | 138 / 334 | 1.05 / 1.33 | 0.79 | 226 / 493 |
| a damaged Matroska file, to 720 lines | 9.62 / 10.41 | 0.92 | 139 / 316 | 1.01 / 1.30 | 0.77 | 221 / 493 |
| a Matroska file cut short, to 720 lines | 6.48 / 6.92 | 0.94 | 137 / 316 | 0.692 / 0.874 | 0.79 | 220 / 484 |
| H.264 at its own size | 11.86 / 12.71 | 0.93 | 169 / 384 | 1.26 / 1.59 | 0.79 | 258 / 626 |
| H.264 with subtitles burned in | 10.10 / 10.86 | 0.93 | 144 / 327 | not measured |  |  |
| HDR10 to SDR, 720 lines | 12.58 / 23.17 | 0.54 | 180 / 429 | not measured |  |  |
| the last segment, after a seek | 2.04 / 2.22 | 0.92 | 128 / 306 | 0.222 / 0.317 | 0.70 | 201 / 473 |
| two at once | 20.43 / 21.23 | 0.96 | 273 / 643 | 2.12 / 2.48 | 0.86 | 454 / 981 |
| one MP4 file | 9.90 / 10.70 | 0.92 | 137 / 314 | 1.04 / 1.33 | 0.78 | 221 / 484 |
| to H.265 | 40.46 / 48.72 | 0.83 | 161 / 446 | 4.24 / 6.71 | 0.63 | 257 / 796 |
| to H.265, 544 lines | 22.13 / 27.77 | 0.80 | 121 / 338 | 2.71 / 4.86 | 0.56 | 200 / 640 |
| to H.265 at its own size | 43.89 / 56.35 | 0.78 | 182 / 503 | 4.62 / 6.91 | 0.67 | 289 / 857 |
| HDR10 to H.265, 544 lines, kept HDR10 | 25.19 / 35.38 | 0.71 | 179 / 470 | 2.74 / 6.31 | 0.43 | 276 / 818 |
| to AV1 | 8.36 / 11.14 | 0.75 | 185 / 699 | 0.865 / 1.13 | 0.76 | 241 / 909 |
| to AV1 at its own size | 9.56 / 12.22 | 0.78 | 217 / 802 | 1.01 / 1.10 | 0.92 | 251 / 1066 |
| 10-bit H.265 to AV1 | 11.87 / 16.10 | 0.74 | 303 / 953 | 1.10 / 1.61 | 0.69 | 307 / 1229 |
| HDR10 to AV1, 544 lines, kept HDR10 | 8.40 / 11.21 | 0.75 | 205 / 703 | 0.844 / 1.26 | 0.67 | 233 / 850 |

### Transcode, GPU

| Job | Low-power GPU, VA-API, s | Ratio | Peak, MiB | NVIDIA, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| H.264 to 720 lines | 2.89 / 3.04 | 0.95 | 53 / 109 | 0.825 / 0.940 | 0.88 | 157 / 319 |
| H.265 to 720 lines | 2.86 / 3.01 | 0.95 | 52 / 110 | 0.826 / 1.19 | 0.70 | 156 / 331 |
| 10-bit H.265 to 720 lines | 2.99 / 3.27 | 0.92 | 50 / 109 | 0.832 / 1.19 | 0.70 | 184 / 331 |
| AV1 to 720 lines | 5.01 / 4.93 | 1.02 | 157 / 187 | 0.837 / 1.18 | 0.71 | 184 / 255 |
| MPEG-2 to 720 lines | 2.66 / 2.88 | 0.92 | 55 / 89 | 0.922 / 1.18 | 0.78 | 159 / 255 |
| VP9 to 720 lines | 2.67 / 2.85 | 0.94 | 50 / 87 | 0.841 / 1.19 | 0.71 | 211 / 325 |
| H.264 at its own size | 3.24 / 3.29 | 0.99 | 53 / 113 | 1.02 / 1.19 | 0.85 | 165 / 335 |
| 10-bit H.265 to H.265, own size | 2.80 / 3.15 | 0.89 | 88 / 143 | 1.18 / 1.44 | 0.82 | 202 / 353 |
| the last segment, after a seek | 0.749 / 0.802 | 0.93 | 44 / 101 | 0.334 / 0.441 | 0.76 | 152 / 313 |
| three at once | 7.98 / 8.34 | 0.96 | 159 / 323 | 2.34 / 2.60 | 0.90 | 467 / 988 |
