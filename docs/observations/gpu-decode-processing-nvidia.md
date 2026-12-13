# Decoding with processing on an NVIDIA GPU

`pieria gpu-decode` with scaling and subtitle burn-in was first run through Vulkan Video on an
NVIDIA GPU (driver 580.196.07, `VK_DRIVER_FILES` set to NVIDIA's ICD only) on 2026-12-11, from
main at d41ea75. Until then, decoding with processing had only run on a low-power integrated GPU
on Mesa 26.3.1's ANV driver (with its video-decode switch); the same jobs were run there for
comparison. Only the repository's test files were used.

## GPU tests

Each test ran in its own process with `--test-threads=1`. All passed:

| Test | Result on the NVIDIA GPU |
|---|---|
| `vulkan::decoder::tests::processes_pictures_on_their_way_out` | H.265 Main 10 tone-mapped from PQ to 8-bit 97x55: 10 pictures, 0 of 80,790 samples more than 1 off. H.264 with a change of matrix to 97x55: 3 pictures, 0 of 24,237 |
| `vulkan::compute::burn::tests::burns_bitmaps_in_as_the_cpu_does` | 24 pictures, at most 1 off |
| `vulkan::compute::burn::tests::burns_bitmaps_into_pictures_on_their_way_out` | passed |
| `vulkan::compute::burn::tests::hdr::burns_bitmaps_into_hdr_pictures_as_the_cpu_does` | 18 pictures, at most 1 off |
| `vulkan::compute::burn::tests::hdr::burns_bitmaps_into_hdr_pictures_on_their_way_out` | passed |
| `gpu_decode::container::tests::gpu::*` (H.264, H.265 and AV1 files against their streams; burn-in by the file's times) | 4 passed |
| `gpu_decode::burn::tests::offset::*`, `gpu_decode::burn::track::tests::*` | 2 passed |

## Whole jobs against the ANV GPU

Inputs: `h264-pyramid-176x144` and `hevc-open-gop-176x144` (24 pictures each) as elementary
stream, Matroska and MP4, from `crates/pieria-cli/tests/files`; `av1-access-256x144` (16
pictures) as OBU stream, WebM and MP4. Each was decoded four ways: no processing; `--scale
97x55 --filter bicubic`; `--subtitles` with `crates/pieria-gpu/tests/files/burn.ass` and the
fonts in `crates/pieria-ass/tests/files/fonts`; and `--scale 320x180 --filter bilinear` with the
same subtitles. 8-bit NV12 out.

| Job | NVIDIA against ANV |
|---|---|
| H.264 and H.265, no processing | byte-identical; every picture's CRC matches ffmpeg's decode |
| H.264 and H.265, subtitles at the source size | byte-identical |
| H.264 to 97x55 | 84 of 193,896 samples differ, by 1 |
| H.265 to 97x55 | 26 of 193,896 samples differ, by 1 |
| H.264 to 320x180 with subtitles | 554 of 2,073,600 samples differ, by 1 |
| H.265 to 320x180 with subtitles | 1,123 of 2,073,600 samples differ, by 1 |
| AV1, all four | not comparable: the ANV GPU doesn't decode AV1. No processing: every picture's CRC matches ffmpeg's decode |

On each GPU, every job gave the same bytes from Matroska, WebM or MP4 as from the elementary
stream. The differences between the GPUs are within the one code value the scaling tests allow.

An AV1 OBU stream with `--subtitles` is refused with exit status 4, as designed: it carries no
frame rate or timestamps to time the subtitles by. WebM and MP4 give the times.

Tone mapping wasn't run end to end on the NVIDIA GPU. Every PQ test file in the repository is
smaller than NVIDIA's Vulkan Video minimum (144x144 for H.265, 128x128 for AV1), or is H.264 at
10 bits, which the driver doesn't decode. The decoder test above covers tone mapping on the way
out.

## Timing

Whole jobs on the same machine, median of 3 after one warm-up run. ffmpeg 7.0.2 (a static build
without CUDA) decoded on the processor with `scale` and `subtitles` filters, as a black box.
Wall seconds (to 0.01 s, `/usr/bin/time`'s resolution) / peak resident MiB:

| Job | Pieria | ffmpeg |
|---|---|---|
| H.265 Matroska to 97x55 | 0.15 / 144 | 0.00 / 34 |
| H.265 Matroska to 320x180 with subtitles | 0.15 / 148 | 0.01 / 41 |
| H.264 MP4 to 320x180 with subtitles | 0.15 / 148 | 0.01 / 47 |
| AV1 WebM to 320x180 with subtitles | 0.15 / 149 | 0.01 / 31 |

These clips are too small to compare speed: Pieria's own summary puts decoding at 3 to 4 ms and
the shader at under 0.5 ms for the 16 to 24 pictures, with about 0.05 s of setup and the rest in
opening Vulkan; the process spent about 0.12 s in system time. The larger clips of the earlier
whole-job timings on the ANV GPU aren't in the repository, so they weren't run here.
