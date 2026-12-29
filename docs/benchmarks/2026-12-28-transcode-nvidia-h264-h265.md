# H.264, H.265 and VC-1 from NVDEC to NVENC, pictures kept on the GPU, 2026-12-28

`pieria transcode --api nvdec --encoder nvenc` now takes H.264 and H.265, and keeps their pictures and
VC-1's on the GPU, as it did AV1's and VP9's (`2026-12-28-transcode-nvidia-kept.md`). Every job takes
ffmpeg's time or less, but for the first run on an idle GPU, in 45 to 70 % of its memory.

## Method

The machine, driver, builds and ffmpeg options are those of `2026-12-28-transcode-nvidia-kept.md`. The
H.264 and H.265 clips are 30 s of Sintel (Blender Foundation, CC BY), 1920x818 at 24 a second; the VC-1
clip is 29 s, 1920x1080, interlaced, Advanced profile, 25 a second, from Matroska. H.264 out is at
3 Mbit/s (VC-1: 8), H.265 out at 10 bits and 3 Mbit/s, constant rate, a keyframe every 6 s, no audio.
One process at a time, three rounds in turn. "Before" is Vulkan Video's decoder for H.264 and H.265, and
NVDEC through host memory for VC-1.

## Time and memory

| Job | Kept on the GPU | Before | ffmpeg |
|---|---|---|---|
| H.264 to 720 rows | 0.90 to 0.98 s, 156 MB | 1.05 s, 320 MB | 0.93 s, 318 MB |
| H.264 at its size | 1.15 s, 158 MB | 1.28 to 1.29 s, 324 MB | 1.18 to 1.19 s, 336 MB |
| H.265 to 720 rows | 0.90 s, 156 MB | 1.05 to 1.06 s, 319 MB | 0.93 s, 333 MB |
| H.265 at its size | 1.15 s, 159 MB | 1.28 to 1.29 s, 322 MB | 1.18 s, 351 MB |
| 10-bit H.265 to 720 rows, H.264 | 0.90 s, 156 MB | 1.05 to 1.06 s, 333 MB | 0.93 to 0.94 s, 333 MB |
| 10-bit H.265 at its size, H.264 | 1.15 s, 158 MB | 1.30 to 1.31 s, 339 MB | 1.18 s, 351 MB |
| 10-bit H.265 to 10-bit H.265 | 1.40 to 1.48 s, 170 MB | 1.54 s, 364 MB | 1.43 s, 346 MB |
| The same, its last segment alone | 0.65 to 0.66 s, 166 MB | 0.54 to 0.55 s, 357 MB | 0.68 to 0.69 s, 348 MB |
| VC-1 to 720 rows | 1.15 to 1.16 s, 183 MB | 1.94 s, 344 MB | 1.44 s, 261 MB |
| VC-1 at its size | 1.41 to 1.49 s, 188 MB | 1.65 to 1.66 s, 201 MB | 1.69 s, 316 MB |

Memory is the most of the three rounds. Processor time is 0.2 to 0.4 s, ffmpeg's 0.25 to 0.4.

**The first run.** The slowest H.264 and 10-bit figures are each the first run after the GPU was idle.
With 12 s of rest before each pair, H.264 to 720 rows took 0.98 and 0.99 s when it went first and
ffmpeg 1.02 and 1.26 s; going second, 0.90 s both times and ffmpeg 0.93 and 0.94 s.

**A late segment** starts sooner through Vulkan Video, in twice the memory: CUDA takes longer to start.

## The same files

At their own size and depth, H.264, H.265 and 10-bit H.265 give byte for byte what Vulkan Video's
decoder gives, and VC-1 what it gave through host memory. The others differ, their pictures being
scaled or narrowed elsewhere. 10-bit H.265 to 8-bit H.264 at a constant QP of 12 is as near the source
either way: 53.95 dB (luma PSNR, first 200 pictures) kept on the GPU, 53.98 dB through the shader. How
near the scaled ones are was measured for AV1 and VP9 (`2026-12-28-transcode-nvidia-kept.md`), not again
here.

## A late segment through VA-API

The whole comparison (`2026-12-27-whole-comparison.md`) had the last segment after a seek at 0.91 s
against ffmpeg's 0.81 on a low-power x86-64 machine with an Intel GPU. The same job on the same clip, H.264
to 720 rows at 3 Mbit/s, wall time as the median of seven runs, in two batches:

| Sound | Pieria | ffmpeg |
|---|---|---|
| to AAC | 0.75 and 0.75 s | 0.79 and 0.81 s |
| none (one batch) | 0.76 s | 0.81 s |

## What `auto` does

`--encoder nvenc` without `--api` on the same NVIDIA GPU, to 720 rows, one run each. With `auto` the
files are byte for byte those of `--api nvdec`.

| Clip | `auto` | `--api vulkan` |
|---|---|---|
| H.264 (the first run) | NVDEC, 0.98 s, 156 MB | 1.05 s, 320 MB |
| 10-bit H.265 | NVDEC, 0.89 s, 156 MB | 1.05 s, 333 MB |
| AV1 | NVDEC, 0.90 s, 155 MB | 1.05 s, 333 MB |
| VP9 | NVDEC, 0.90 s, 211 MB | 1.05 s, 320 MB |
| H.264 to 240 rows, smaller than NVDEC's scaler is used for | Vulkan Video, 0.85 s | 0.79 s |
| H.265 of 176x136, below NVDEC's smallest | Vulkan Video after NVDEC refused it, 0.99 s | 0.55 s |

In the last two the files are those of `--api vulkan`.
