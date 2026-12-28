# Every job of a media server, Pieria against ffmpeg, 2026-12-27

`bench/compare.py`'s first full run (`docs/decisions/whole-comparison.md` says how it works and
what counts as right). Pieria meets the target, no more wall time and no more peak memory than
ffmpeg with a right answer, in most jobs. This note lists where it doesn't.

| Machine | Jobs | Meets the target | Slower | Heavier | Not handled | Status 5 | Not measured |
|---|---|---|---|---|---|---|---|
| Low-power x86-64, processor | 96 | 77 | 6 | 0 | 10 | 3 | 0 |
| arm64 desktop, processor | 96 | 74 | 5 | 2 | 10 | 3 | 2 |
| Low-power x86-64, VA-API | 10 | 6 | 1 | 0 | 3 | 0 | 0 |
| x86-64 with an NVIDIA card | 11 | 3 | 3 | 1 | 1 | 0 | 3 |

Every job Pieria finished passed its check.

## Method

- **Pieria** is main after #668 (`aacd3c18`): for x86-64 a release build against glibc.
- **ffmpeg** is 9.1 on the low-power machine, 9.0.2 on arm64 and 6.1.1 beside the NVIDIA card,
  each the system's own build.
- **The low-power machine** has 4 cores, SSE4.2 and no AVX; the arm64 desktop has 16 cores.
- **The files** are 30-second clips of Sintel, a freely licensed film, made by
  `bench/compare_files.py`, some damaged or cut short on purpose, and the whole film for the jobs
  that say so.
- **Runs:** three of each side, taking turns. The tables give the median wall time, Pieria's first,
  and the largest peak memory. A ratio above 1 means Pieria is slower. What misses the target by
  more than 3 % is in bold.
- **On NVIDIA** Pieria decodes through Vulkan Video and ffmpeg through CUDA; both encode with
  NVENC. On the low-power GPU both use VA-API. That GPU has no AV1 decoder, so ffmpeg decodes AV1
  on the processor there.

## Where Pieria is behind

- **AV1 on the processor:** decoding is 1.10 to 1.20 times ffmpeg's time, the credits search 1.23
  to 1.46, and a transcode on the low-power machine 1.08.
- **ALAC** took over twice ffmpeg's time to decode to raw samples. #671 decodes it on several
  threads.
- **H.264 decoded alone** on the low-power machine takes 1.22 times ffmpeg's time, 1.11 in 10 bits.
  The whole transcodes are still faster there.
- **MPEG-2 on arm64:** 1.08 in the transcode and 1.03 in the credits search.
- **10-bit H.264 on arm64** needs more memory for seek previews (128 MiB against 81) and the credits
  search (201 against 177).
- **On NVIDIA** H.264 to 720 lines takes 1.13 times ffmpeg's time, and the jobs at the source's own
  size 1.09 and 1.10. AV1 needs 327 MiB against 255. These runs last about a second.
- **One late segment through VA-API** takes 0.91 s against 0.81.

## What Pieria doesn't handle

- Describing WMV files and MPEG-1 program streams.
- VP9 and MPEG-4 Part 2 decoded on the processor.
- H.265 encoded on the processor, or at a bit rate through VA-API.
- VP9 scaled on the low-power GPU, MPEG-2 through Vulkan Video, and AV1 decoded on the processor
  and encoded by the GPU.
- Copying video out of a transport stream.
- **Files cut short** end with status 5, where ffmpeg plays to the cut.

## Limits

- Not measured: burned-in subtitles and tone mapping on arm64, whose ffmpeg lacks the filters;
  tone mapping, a late segment and three jobs at once on NVIDIA. That machine's driver logged
  allocation failures during the first job, where the two programs took turns, so it isn't known
  which one caused them, and the run was ended early.
- One film. Grain, animation and interlaced video may give other ratios.
- Jobs under 20 ms are timed no better than to a few milliseconds.

## Results

### Probe

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| h264.mkv | 0.006 / 0.099 | 0.06 | 8 / 59 | 0.004 / 0.028 | 0.15 | 3 / 22 |
| h264.mp4 | 0.005 / 0.100 | 0.05 | 8 / 59 | 0.004 / 0.028 | 0.15 | 3 / 22 |
| h264.ts | 0.006 / 0.106 | 0.06 | 9 / 63 | 0.004 / 0.030 | 0.14 | 4 / 26 |
| h264.m2ts | 0.007 / 0.105 | 0.06 | 9 / 63 | 0.004 / 0.030 | 0.15 | 4 / 26 |
| mpeg2.mpg | 0.007 / 0.089 | 0.08 | 7 / 55 | 0.004 / 0.024 | 0.19 | 3 / 16 |
| mpeg4.avi | 0.005 / 0.090 | 0.06 | 6 / 57 | 0.004 / 0.023 | 0.17 | 3 / 14 |
| vp9.webm | 0.005 / 0.101 | 0.05 | 7 / 54 | 0.004 / 0.028 | 0.13 | 3 / 16 |
| music.flac | 0.006 / 0.085 | 0.07 | 6 / 51 | 0.004 / 0.022 | 0.17 | 2 / 13 |
| music.mp3 | 0.005 / 0.087 | 0.06 | 7 / 54 | 0.004 / 0.023 | 0.16 | 2 / 13 |
| music-aac.m4a | 0.007 / 0.088 | 0.08 | 8 / 53 | 0.004 / 0.024 | 0.17 | 3 / 15 |
| music.opus | 0.008 / 0.085 | 0.10 | 7 / 52 | 0.004 / 0.023 | 0.16 | 3 / 13 |
| music.wav | 0.006 / 0.123 | 0.05 | 6 / 52 | 0.004 / 0.046 | 0.08 | 2 / 14 |
| wmv.wmv | not handled |  |  | not handled |  |  |
| mpeg1.mpg | not handled |  |  | not handled |  |  |
| damaged.mkv | 0.007 / 0.099 | 0.07 | 8 / 59 | 0.004 / 0.028 | 0.16 | 3 / 22 |
| damaged.ts | 0.008 / 0.103 | 0.08 | 9 / 63 | 0.004 / 0.030 | 0.15 | 4 / 26 |
| cut-short.mkv | status 5 |  |  | status 5 |  |  |
| a whole film | 0.007 / 0.094 | 0.07 | 8 / 59 | 0.004 / 0.025 | 0.16 | 3 / 22 |

### Keyframes

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| h264.mkv | 0.007 / 0.191 | 0.04 | 9 / 59 | 0.004 / 0.058 | 0.07 | 3 / 24 |
| h264.mp4 | 0.005 / 0.191 | 0.03 | 9 / 59 | 0.004 / 0.057 | 0.07 | 3 / 23 |
| h264.ts | 0.012 / 0.209 | 0.06 | 9 / 63 | 0.006 / 0.064 | 0.10 | 4 / 28 |
| hevc.mkv | 0.006 / 0.167 | 0.04 | 8 / 53 | 0.004 / 0.047 | 0.09 | 3 / 14 |
| a whole film | 0.005 / 0.194 | 0.03 | 9 / 61 | 0.004 / 0.054 | 0.08 | 3 / 23 |

### Subtitles

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| to webvtt | 0.009 / 0.106 | 0.08 | 9 / 65 | 0.005 / 0.031 | 0.16 | 4 / 28 |
| to ass | 0.007 / 0.106 | 0.07 | 9 / 64 | 0.005 / 0.031 | 0.16 | 4 / 28 |
| attached fonts | 0.008 / 0.156 | 0.05 | 9 / 89 | 0.004 / 0.053 | 0.08 | 4 / 85 |

### Loudness

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| music.flac | 0.670 / 8.13 | 0.08 | 15 / 97 | 0.269 / 5.00 | 0.05 | 9 / 72 |
| music-aac.m4a | 0.651 / 7.85 | 0.08 | 14 / 96 | 0.268 / 5.00 | 0.05 | 7 / 68 |
| music.mp3 | 0.644 / 7.86 | 0.08 | 12 / 97 | 0.269 / 5.02 | 0.05 | 7 / 68 |
| sound-ac3.mka | 1.83 / 32.90 | 0.06 | 15 / 184 | 0.727 / 12.93 | 0.06 | 10 / 170 |
| sound-truehd.mka | 1.83 / 34.57 | 0.05 | 11 / 207 | 0.714 / 13.67 | 0.05 | 5 / 193 |

### Sound

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| analysis: samples and loudness | 0.763 / 8.13 | 0.09 | 11 / 97 | 0.296 / 5.17 | 0.06 | 6 / 72 |
| fingerprint window | 0.790 / 0.849 | 0.93 | 14 / 62 | 0.247 / 0.423 | 0.59 | 7 / 24 |

### Decode sound

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| music.flac | 0.198 / 0.353 | 0.56 | 10 / 53 | 0.064 / 0.212 | 0.30 | 5 / 16 |
| music-alac.m4a | 0.731 / 0.344 | **2.12** | 10 / 54 | 0.195 / 0.072 | **2.72** | 5 / 19 |
| music.wav | 0.088 / 0.157 | 0.56 | 13 / 54 | 0.026 / 0.079 | 0.32 | 8 / 16 |
| music.wv | 0.441 / 0.440 | 1.00 | 9 / 54 | 0.157 / 0.227 | 0.69 | 4 / 17 |
| music-aac.m4a | 0.275 / 0.353 | 0.78 | 11 / 55 | 0.096 / 0.155 | 0.62 | 5 / 16 |
| music.mp3 | 0.264 / 0.338 | 0.78 | 9 / 56 | 0.107 / 0.189 | 0.56 | 5 / 15 |
| music.opus | 0.688 / 0.796 | 0.86 | 13 / 54 | 0.266 / 0.395 | 0.67 | 9 / 15 |
| music.ogg | 0.274 / 0.373 | 0.73 | 13 / 54 | 0.090 / 0.165 | 0.54 | 9 / 16 |
| sound-ac3.mka | 0.586 / 0.748 | 0.78 | 12 / 54 | 0.180 / 0.223 | 0.81 | 6 / 16 |
| sound-eac3.mka | 0.574 / 0.749 | 0.77 | 11 / 54 | 0.178 / 0.225 | 0.79 | 6 / 16 |
| sound-dts.mka | 0.918 / 1.06 | 0.87 | 12 / 56 | 0.353 / 0.432 | 0.82 | 6 / 16 |
| sound-truehd.mka | 1.50 / 2.20 | 0.68 | 10 / 56 | 0.467 / 1.68 | 0.28 | 4 / 15 |

### Convert music

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| to alac | 0.604 / 1.01 | 0.60 | 19 / 54 | 0.115 / 0.536 | 0.22 | 12 / 17 |
| to flac | 0.367 / 0.581 | 0.63 | 19 / 59 | 0.076 / 0.378 | 0.20 | 13 / 23 |
| to aac | 1.30 / 6.56 | 0.20 | 18 / 55 | 0.281 / 2.86 | 0.10 | 12 / 18 |
| to opus | 2.45 / 2.93 | 0.84 | 17 / 55 | 0.944 / 1.48 | 0.64 | 11 / 17 |
| to mp3 | 1.35 / 4.17 | 0.32 | 18 / 54 | 0.356 / 1.60 | 0.22 | 12 / 16 |

### Seek previews

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| h264.mkv | 0.148 / 0.280 | 0.53 | 58 / 89 | 0.055 / 0.138 | 0.40 | 78 / 78 |
| h264-10.mkv | 0.167 / 0.290 | 0.57 | 82 / 96 | 0.058 / 0.146 | 0.39 | **128 / 81** |
| hevc.mkv | 0.158 / 0.357 | 0.44 | 42 / 123 | 0.054 / 0.145 | 0.37 | 49 / 119 |
| hevc-10.mkv | 0.160 / 0.396 | 0.40 | 68 / 147 | 0.055 / 0.186 | 0.30 | 77 / 141 |
| av1.mkv | 0.132 / 0.176 | 0.75 | 42 / 103 | 0.046 / 0.055 | 0.84 | 42 / 121 |
| mpeg2.ts | 0.120 / 0.262 | 0.46 | 24 / 85 | 0.043 / 0.070 | 0.61 | 24 / 57 |
| mpeg2.mpg | 0.106 / 0.174 | 0.61 | 16 / 85 | 0.039 / 0.055 | 0.70 | 17 / 52 |
| vp9.webm | not handled |  |  | not handled |  |  |
| mpeg4.avi | not handled |  |  | not handled |  |  |

### Credits search

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| h264.mkv | 1.26 / 1.48 | 0.85 | 56 / 102 | 0.170 / 0.276 | 0.62 | 123 / 125 |
| h264-10.mkv | 1.65 / 1.88 | 0.88 | 82 / 127 | 0.204 / 0.386 | 0.53 | **201 / 177** |
| hevc.mkv | 1.18 / 2.45 | 0.48 | 44 / 107 | 0.283 / 0.469 | 0.60 | 84 / 138 |
| av1.mkv | 3.98 / 2.73 | **1.46** | 114 / 137 | 0.741 / 0.603 | **1.23** | 137 / 144 |
| mpeg2.ts | 0.677 / 0.940 | 0.72 | 22 / 74 | 0.159 / 0.153 | **1.03** | 21 / 39 |

### Decode video

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| h264.mkv | 2.30 / 1.89 | **1.22** | 56 / 139 | 0.273 / 0.286 | 0.95 | 113 / 165 |
| h264-10.mkv | 3.11 / 2.81 | **1.11** | 85 / 223 | 0.351 / 0.419 | 0.84 | 197 / 254 |
| hevc.mkv | 2.28 / 2.73 | 0.83 | 44 / 140 | 0.373 / 0.472 | 0.79 | 76 / 162 |
| hevc-10.mkv | 2.91 / 3.78 | 0.77 | 79 / 202 | 0.412 / 0.986 | 0.42 | 135 / 290 |
| av1.mkv | 3.95 / 3.58 | **1.10** | 104 / 188 | 0.736 / 0.614 | **1.20** | 139 / 177 |
| vp9.webm | not handled |  |  | not handled |  |  |
| mpeg4.avi | not handled |  |  | not handled |  |  |

### Copy video

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| H.264, sound to AAC | 0.618 / 1.10 | 0.56 | 21 / 68 | 0.155 / 0.409 | 0.38 | 18 / 31 |
| H.264, sound kept | 0.020 / 0.127 | 0.16 | 18 / 63 | 0.013 / 0.043 | 0.30 | 16 / 26 |
| H.265, sound kept | 0.014 / 0.105 | 0.13 | 14 / 54 | 0.010 / 0.036 | 0.29 | 11 / 18 |
| H.264 in a transport stream | not handled |  |  | not handled |  |  |
| H.264, a file cut short | status 5 |  |  | status 5 |  |  |
| a whole film | 0.363 / 0.688 | 0.53 | 42 / 84 | 0.182 / 0.287 | 0.63 | 58 / 121 |

### Transcode, processor

| Job | Low-power x86-64, s | Ratio | Peak, MiB | arm64, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| H.264 to 720 lines | 10.13 / 10.80 | 0.94 | 131 / 318 | 1.30 / 1.49 | 0.87 | 216 / 491 |
| 10-bit H.264 to 720 lines | 10.79 / 11.04 | 0.98 | 162 / 337 | 1.27 / 1.52 | 0.84 | 279 / 545 |
| H.265 to 720 lines | 9.75 / 11.30 | 0.86 | 124 / 329 | 1.36 / 1.43 | 0.96 | 174 / 508 |
| 10-bit H.265 to 720 lines | 10.74 / 12.06 | 0.89 | 152 / 368 | 1.44 / 1.79 | 0.80 | 226 / 563 |
| AV1 to 720 lines | 11.85 / 11.02 | **1.08** | 187 / 362 | 1.48 / 1.47 | 1.01 | 238 / 510 |
| MPEG-2 to 720 lines | 9.18 / 10.27 | 0.89 | 101 / 289 | 1.38 / 1.28 | **1.08** | 111 / 404 |
| VP9 to 720 lines | not handled |  |  | not handled |  |  |
| MPEG-4 Part 2 to 720 lines | not handled |  |  | not handled |  |  |
| H.264 in a transport stream, to 720 lines | 10.14 / 10.90 | 0.93 | 133 / 320 | 1.33 / 1.63 | 0.82 | 213 / 491 |
| a damaged transport stream, to 720 lines | 10.12 / 10.87 | 0.93 | 131 / 322 | 1.39 / 1.68 | 0.83 | 211 / 493 |
| a damaged Matroska file, to 720 lines | 9.85 / 10.49 | 0.94 | 134 / 321 | 1.31 / 1.62 | 0.81 | 210 / 490 |
| a Matroska file cut short, to 720 lines | status 5 |  |  | status 5 |  |  |
| H.264 at its own size | 12.07 / 12.82 | 0.94 | 161 / 375 | 1.36 / 1.63 | 0.83 | 262 / 625 |
| H.264 with subtitles burned in | 10.34 / 10.93 | 0.95 | 141 / 320 | not measured |  |  |
| HDR10 to SDR, 720 lines | 12.10 / 23.26 | 0.52 | 161 / 444 | not measured |  |  |
| the last segment, after a seek | 2.09 / 2.23 | 0.93 | 121 / 307 | 0.329 / 0.325 | 1.01 | 184 / 474 |
| two at once | 20.86 / 21.39 | 0.98 | 262 / 642 | 1.88 / 2.30 | 0.82 | 431 / 983 |
| one MP4 file | 10.13 / 10.80 | 0.94 | 128 / 313 | 1.20 / 1.30 | 0.92 | 215 / 485 |
| to H.265 | not handled |  |  | not handled |  |  |

### Transcode on the GPU

| Job | VA-API, s | Ratio | Peak, MiB | NVIDIA, s | Ratio | Peak, MiB |
|---|---|---|---|---|---|---|
| H.264 to 720 lines | 2.90 / 3.06 | 0.95 | 47 / 110 | 1.06 / 0.937 | **1.13** | 314 / 319 |
| H.265 to 720 lines | 2.88 / 3.05 | 0.94 | 50 / 110 | 1.07 / 1.18 | 0.90 | 313 / 331 |
| 10-bit H.265 to 720 lines | 3.01 / 3.28 | 0.92 | 45 / 109 | 1.08 / 1.19 | 0.91 | 326 / 331 |
| H.264 at its own size | 3.24 / 3.27 | 0.99 | 52 / 109 | 1.30 / 1.19 | **1.09** | 324 / 334 |
| 10-bit H.265 to H.265, own size | not handled |  |  | 1.58 / 1.44 | **1.10** | 349 / 353 |
| the last segment, after a seek | 0.911 / 0.807 | **1.13** | 49 / 104 | not measured |  |  |
| three at once | 8.00 / 8.28 | 0.97 | 136 / 320 | not measured |  |  |
| MPEG-2 to 720 lines | 2.69 / 2.88 | 0.93 | 47 / 87 | not handled |  |  |
| VP9 to 720 lines | not handled |  |  | 1.07 / 1.19 | 0.90 | 315 / 325 |
| AV1 to 720 lines | not handled |  |  | 1.08 / 1.18 | 0.91 | **327 / 255** |
| HDR10 to SDR, 720 lines | – |  |  | not measured |  |  |
