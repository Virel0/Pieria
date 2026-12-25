# `transcode` with pictures kept on the GPU, 2026-12-25

`pieria transcode` through VA-API before and after the encoder took the decoder's surfaces
(`docs/decisions/gpu-vaapi.md`), against ffmpeg on the same files. Jobs that change size or
bit depth are now as fast as ffmpeg's or faster. Jobs that keep both take 1 to 2 % longer, down from
12 to 37 %. All of these use less memory than ffmpeg. MPEG-2, decoded on the processor, is as it was:
slower than ffmpeg, and at its own size with more memory.

## Method

**Machine.** The low-power x86-64 machine (4 cores) of `docs/observations/vaapi-encode.md`, whose
integrated GPU decodes, scales and encodes through the iHD driver 26.3.5. Pieria built for
`x86_64-unknown-linux-gnu`, release, in `rust:1.99-slim-trixie`. ffmpeg is n9.1. One job ran at a
time, with nothing else on the machine and its load under 1.0 at the start.

**Jobs.** H.264 at a constant QP of 23, in MPEG-TS segments of 6 s. Both used the same VA-API encoder
at its default quality level, the same sizes and segment starts, and their own default threads.
Audio, where there is any, was AAC at 192 kbit/s in stereo, or copied. Both wrote the same number of
pictures in every job. ffmpeg kept its pictures on the GPU (`-hwaccel vaapi
-hwaccel_output_format vaapi`, `scale_vaapi`). "Before" is `main` at 67b60e7c.

**Figures.** Wall time and processor time (user plus system) are the fastest of three runs, and
memory is the highest peak of the three. The three walls were within 3.1 % of each other. "Refused" jobs ended
with status 4 before.

## Results

| Job | | Wall (s) | Processor (s) | Peak memory (MiB) |
|---|---|---:|---:|---:|
| 60 s MPEG-2 1920x1080, to 720 rows | before | 10.35 | 28.0 | 82 |
|  | now | 10.33 | 27.9 | 83 |
|  | ffmpeg | 4.62 | 4.5 | 88 |
|  | ffmpeg, decoding on the processor | 7.01 | 20.7 | 104 |
| 60 s MPEG-2 1920x1080 | before | 8.19 | 23.0 | 130 |
|  | now | 8.23 | 23.0 | 131 |
|  | ffmpeg | 7.07 | 3.9 | 107 |
|  | ffmpeg, decoding on the processor | 6.73 | 16.7 | 125 |
| 888 s H.264 2048x872, MPEG-TS, AAC | before | 123.10 | 158.0 | 146 |
|  | now | 91.60 | 42.6 | 104 |
|  | ffmpeg | 90.03 | 91.3 | 185 |
| the same, Matroska | before | 122.99 | 157.7 | 144 |
|  | now | 91.54 | 42.2 | 102 |
|  | ffmpeg | 89.61 | 89.8 | 180 |
| 596 s H.264 640x360, AVI, audio copied | before | 9.25 | 11.9 | 70 |
|  | now | 7.74 | 4.4 | 59 |
|  | ffmpeg | 7.60 | 6.3 | 91 |
| 120 s H.264 2048x872, audio copied | before | 16.34 | 18.2 | 78 |
|  | now | 12.10 | 3.3 | 41 |
|  | ffmpeg | 11.96 | 5.2 | 99 |
| the same to 436 rows, no audio | before | refused | | |
|  | now | 5.97 | 3.8 | 38 |
|  | ffmpeg | 6.21 | 4.6 | 106 |
| 60 s H.265 1920x1080 | before | 8.42 | 8.9 | 79 |
|  | now | 7.71 | 4.1 | 58 |
|  | ffmpeg | 7.55 | 2.7 | 103 |
| the same to 720 rows | before | refused | | |
|  | now | 5.10 | 2.3 | 40 |
|  | ffmpeg | 5.13 | 3.6 | 99 |
| 60 s H.265 1920x1080, 10 bits to 8 | before | refused | | |
|  | now | 7.64 | 2.9 | 44 |
|  | ffmpeg | 8.00 | 4.1 | 108 |
| the same to 720 rows | before | refused | | |
|  | now | 5.19 | 2.5 | 40 |
|  | ffmpeg | 5.21 | 3.6 | 107 |

## What is left

- **MPEG-2** is decoded on the processor, where ffmpeg used the GPU. ffmpeg decoding on the processor
  is faster too.
- **1920x1080 H.265 at its size** has 8 rows below the picture that were never written, and the
  processor fills them (`docs/observations/vaapi-surfaces.md`). Without that it took 7.56 s, ffmpeg's
  time, and lost quality in the last rows.
- **The other jobs that keep the size** are 1 to 2 % behind. Why wasn't found.
