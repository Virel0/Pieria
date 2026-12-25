# `transcode` with pictures kept on the GPU, 2026-12-25

`pieria transcode` through VA-API before and after the encoder took the decoder's surfaces
(`docs/decisions/gpu-vaapi.md`), against ffmpeg on the same files. Jobs that change size or bit
depth are now as fast as ffmpeg's or faster. Jobs that keep both take from 0.6 % less time to 1.5 %
more, where they took 12 to 147 % more. All of these use less memory than ffmpeg, on the GPU too.
MPEG-2, decoded on the processor, is as it was: slower than ffmpeg, and at its own size with more
memory. It was decoded through VA-API after this (`2026-12-25-mpeg2-vaapi.md`).

## Method

**Machine.** The low-power x86-64 machine (4 cores) of `docs/observations/vaapi-encode.md`, whose
integrated GPU decodes, scales and encodes through the iHD driver 26.3.5. Pieria built for
`x86_64-unknown-linux-gnu`, release, in `rust:1.99-slim-trixie`. ffmpeg is n9.1. One job ran at a
time, with nothing else on the machine and its load under 1.0 at the start.

**Jobs.** H.264, or H.265 where it says so, at a constant QP of 23, in MPEG-TS segments of 6 s. Both
used the same VA-API encoder at its default quality level, the same sizes and segment starts, and
their own default threads. Audio, where there is any, was AAC at 192 kbit/s in stereo, or copied.
Both wrote the same number of pictures in every job but the AVI one, where ffmpeg wrote one more
than the 14,315 in the file. ffmpeg kept its pictures on the GPU (`-hwaccel vaapi
-hwaccel_output_format vaapi`, `scale_vaapi`). "Before" is `main` at 67b60e7c.

**Figures.** Wall time and processor time (user plus system) are the fastest of three runs, and
memory is the highest peak of the three. GPU memory is what the kernel counts for the process
(`drm-total-*` in `/proc/PID/fdinfo`), read ten times a second. The three walls were within 1.0 % of
each other. "Refused" jobs ended with status 4 before. The order of waits and of destruction was
changed after these were measured (`docs/decisions/gpu-vaapi.md`). Nine of the jobs timed again,
six of them with changes of size or depth, took from 0.1 % less time to 0.6 % more, with the same GPU
memory.

## Results

| Job | | Wall (s) | Processor (s) | Peak memory (MiB) | GPU memory (MiB) |
|---|---|---:|---:|---:|---:|
| 60 s MPEG-2 1920x1080, to 720 rows | before | 10.41 | 28.2 | 83 | 82 |
|  | now | 10.40 | 28.2 | 83 | 73 |
|  | ffmpeg | 4.65 | 4.2 | 94 | 73 |
|  | ffmpeg, decoding on the processor | 7.07 | 20.9 | 97 | 24 |
| 60 s MPEG-2 1920x1080 | before | 8.21 | 23.0 | 131 | 57 |
|  | now | 8.21 | 23.0 | 131 | 36 |
|  | ffmpeg | 7.13 | 4.0 | 107 | 85 |
|  | ffmpeg, decoding on the processor | 6.72 | 16.7 | 125 | 54 |
| 888 s H.264 2048x872, MPEG-TS, AAC | before | 123.59 | 159.2 | 146 | 69 |
|  | now | 91.07 | 43.9 | 101 | 69 |
|  | ffmpeg | 89.74 | 89.5 | 185 | 86 |
| the same, Matroska | before | 123.49 | 158.7 | 143 | 69 |
|  | now | 90.91 | 43.6 | 100 | 69 |
|  | ffmpeg | 89.58 | 89.9 | 182 | 87 |
| 596 s H.264 640x360, AVI, audio copied | before | 9.29 | 11.9 | 73 | 13 |
|  | now | 7.70 | 4.5 | 62 | 13 |
|  | ffmpeg | 7.65 | 6.5 | 92 | 15 |
| 120 s H.264 2048x872, audio copied | before | 16.40 | 18.3 | 79 | 68 |
|  | now | 11.90 | 3.5 | 41 | 69 |
|  | ffmpeg | 11.94 | 5.1 | 101 | 87 |
| the same to 436 rows, no audio | before | refused | | | |
|  | now | 6.08 | 4.1 | 38 | 56 |
|  | ffmpeg | 6.21 | 3.9 | 104 | 72 |
| 60 s H.265 1920x1080 | before | 8.47 | 9.0 | 79 | 71 |
|  | now | 7.60 | 4.1 | 59 | 72 |
|  | ffmpeg | 7.55 | 2.7 | 101 | 91 |
| the same to 720 rows | before | refused | | | |
|  | now | 4.90 | 2.2 | 41 | 65 |
|  | ffmpeg | 5.10 | 3.6 | 99 | 79 |
| the same to 360 rows | before | refused | | | |
|  | now | 3.29 | 2.2 | 38 | 46 |
|  | ffmpeg | 3.47 | 3.0 | 99 | 62 |
| 60 s H.265 1920x1080, 10 bits to 8 | before | refused | | | |
|  | now | 7.47 | 2.6 | 44 | 117 |
|  | ffmpeg | 8.06 | 4.2 | 108 | 137 |
| the same to 720 rows | before | refused | | | |
|  | now | 5.00 | 2.3 | 42 | 83 |
|  | ffmpeg | 5.21 | 4.3 | 106 | 107 |
| 30 s H.265 3840x2160 in 10 bits, to H.265 | before | 34.58 | 52.9 | 414 | 429 |
|  | now | 13.94 | 2.1 | 181 | 448 |
|  | ffmpeg | 14.02 | 3.0 | 314 | 524 |
| the same to 1080 rows, 8 bits, H.264 | before | refused | | | |
|  | now | 8.09 | 1.7 | 40 | 210 |
|  | ffmpeg | 8.18 | 2.8 | 172 | 297 |

## How many surfaces

GPU memory and wall time by how many spare surfaces the decoder has where its pictures are
processed, and by how many pictures the encoder has in flight, the best of three runs with
the rest as it is now. "Now" is two of each.

| Job | | Wall (s) | GPU memory (MiB) |
|---|---|---:|---:|
| 30 s H.265 3840x2160 in 10 bits, to 1080 rows, 8 bits, H.264 | now | 8.09 | 210 |
| | 3 spare | 8.10 | 237 |
| | 4 spare | 8.08 | 258 |
| | 4 in flight | 8.07 | 224 |
| | ffmpeg | 8.18 | 297 |
| the same source to H.265 as it is | now | 13.95 | 448 |
| | 4 in flight | 13.98 | 531 |
| | ffmpeg | 14.03 | 524 |
| 60 s H.265 1920x1080 | now | 7.62 | 72 |
| | 4 in flight | 7.78 | 87 |
| | ffmpeg | 7.60 | 91 |
| 60 s H.265 1920x1080 in 10 bits, to 720 rows, 8 bits | now | 5.00 | 83 |
| | 4 spare | 5.17 | 97 |
| | ffmpeg | 5.22 | 107 |
| 60 s H.264 1920x1080 with B-frames, to 720 rows | now | 4.63 | 77 |
| | 4 spare | 4.63 | 84 |
| | ffmpeg | 4.75 | 91 |

## What is left

- **MPEG-2** is decoded on the processor, where ffmpeg used the GPU. ffmpeg decoding on the processor
  is faster too.
- **1920x1080 H.265 at its size** has 8 rows below the picture that were never written, and the
  processor fills them (`docs/observations/vaapi-surfaces.md`). It is 0.7 % behind.
- **The long H.264 jobs with AAC** are 1.5 % behind. Why was found later: the encoder stood still while
  a segment was written (`2026-12-25-mpeg2-vaapi.md`).
- **GPU memory** of the 3840x2160 job to H.265 is 19 MiB more than before, and 76 less than ffmpeg's.
