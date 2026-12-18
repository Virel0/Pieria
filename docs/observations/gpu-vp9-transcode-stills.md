# VP9 through `transcode`, the stills and `auto`, as observed

`pieria gpu-decode`, `transcode`, `trickplay` and `black-frames` were run on VP9 on 2026-12-18,
the binary built for x86-64 against glibc: first through Intel's VA-API driver (iHD 26.3.5,
libva 2.24), then on an NVIDIA GPU (driver 580.196.07) through Vulkan Video, with
`VK_DRIVER_FILES` naming NVIDIA's driver alone, and NVDEC. Every interface was named on the
NVIDIA machine; `auto` ran on the Intel machine only. The inputs were the repository's test
files: `crates/pieria-cli/tests/files/vp9-*` (pieria-gpu's `vp9-altref-256x144.ivf` copied into
WebM and MP4, 24 frames with hidden frames in superframes; 4-frame streams whose headers signal
BT.709 at full range, and 10-bit BT.2020 with PQ in the WebM `Colour` element; the 4:4:4 and
12-bit streams of `pieria-headers`), and `stills/vp9-share-256x144.webm` (12 s at 5 frames a
second, a key frame every 5 frames, frame N with the top 7N mod 100 percent of its rows black).

Pieria's outputs were copied back and compared with ffmpeg 9.0.2 run as a black box on another
machine: its software decode of the source (`-f rawvideo`, or the `.crc` files beside the
streams), its `psnr` filter on each transcode's output decoded by ffmpeg, and the trickplay
times and black-frame shares `make.sh` recorded with Melete's own command lines.

## Through Intel's VA-API driver

`auto` chose VA-API on the iHD node for every unprocessed run (`"api": "vaapi"` in each
summary), and refused processing with status 4, as no NVIDIA Vulkan driver was there.

| Run | Result |
|---|---|
| `gpu-decode`, IVF and WebM, `auto` | 24 of 24 frames match ffmpeg's CRCs |
| `gpu-decode`, 10-bit PQ WebM, `auto` | P010 byte-identical to ffmpeg's decode, 4 frames |
| `gpu-decode --scale 128x72`, `auto` | refused, status 4 (`auto` processes VP9 only on NVIDIA's Vulkan driver) |
| `transcode` WebM and MP4 to H.264 MP4, QP 12, `auto` and `--api vaapi`, VA-API encoder | 24 pictures at the source's times; 53.50 dB PSNR against ffmpeg's decode of the source |
| `transcode` WebM to HLS (two segments from 0 and 0.5 s), both | 2 segments of 12 pictures, each starting with an I picture at its start; 53.68 dB |
| `transcode` 10-bit PQ to H.265 at 10 bits, `--api vaapi` | 4 pictures, 55.80 dB at 10 bits, tagged BT.2020, PQ |
| `transcode` 10-bit to H.264 (8 bits), `--api vaapi` | refused, status 2: the depth changes, which only Vulkan Video's decoders do |
| `transcode` with `--height 72`, `auto` | refused, status 4, as above |
| 4:4:4 and 12-bit: `gpu-decode --api vaapi`; 4:4:4 `transcode --api vaapi` | refused before the driver was opened, status 4 |
| 12-bit `transcode --api vaapi` to H.264 | refused, status 2 (the depth changes) |
| `trickplay --interval 2`, `auto` and `--api vaapi` | times 0, 2, 4, 6, 8 and 10 s, as ffmpeg's `showinfo` gave them |
| `black-frames`, four windows, `auto` and `--api vaapi` | every second's `pblack` equal to ffmpeg's, 25 of 25 each |

The kernel log gained no GPU error and no process was left in a driver.

## On the NVIDIA GPU, through Vulkan Video and NVDEC

| Run | Result |
|---|---|
| The GPU test `decodes_processes_and_burns_in_vp9_on_the_gpu` (`--api vulkan`) | passed: IVF, WebM and MP4 give the same pictures, with ffmpeg's CRCs; scaling to 128x72; burn-in by the files' times, the same from WebM and MP4 |
| `gpu-decode` WebM, `--api vulkan` and `--api nvdec` | 24 of 24 frames match ffmpeg's CRCs |
| `gpu-decode` 10-bit PQ WebM, both | P010 byte-identical to ffmpeg's decode, 4 frames |
| `gpu-decode --scale 128x72 --filter bicubic` | 24 pictures, 40.75 dB PSNR against ffmpeg's `scale=128:72:flags=bicubic` of its own decode |
| `gpu-decode --matrix bt601` on the BT.709 full-range stream | 4 pictures, 37.33 dB against ffmpeg's `scale` to BT.601 at full range |
| `gpu-decode --tonemap sdr` on the PQ stream | tone-mapped: mean luma 216.7 against 117.5 for the same pictures taken to 8 bits untouched; PQ came from the WebM `Colour` element |
| `transcode` WebM and MP4 to H.264 MP4, QP 12, Vulkan Video encoder | 24 pictures at the source's times, 53.07 dB against ffmpeg's decode of the source |
| `transcode` to HLS, two segments | 12 pictures each, each starting with an I picture; 53.26 dB |
| `transcode --height 108` | 192x108, 45.88 dB against ffmpeg's bicubic scale of its decode |
| `transcode` with NVENC, 2 Mbit/s | 24 pictures, 53.52 dB |
| `transcode --tonemap sdr` from PQ | 4 pictures tagged BT.709; 54.20 dB against `gpu-decode --tonemap sdr`'s pictures |
| `transcode` 10-bit PQ to AV1 at 10 bits, quantizer index 20 | 4 pictures tagged BT.2020, PQ; 53.40 dB at 10 bits |
| `transcode --subtitles` | 24 pictures; 52.75 dB against `gpu-decode --subtitles`'s pictures |
| 4:4:4 and 12-bit `transcode --api vulkan` | refused before a session was made, status 4 |
| `trickplay --interval 2`, both | times 0, 2, 4, 6, 8 and 10 s, as ffmpeg's |
| `black-frames`, four windows, both | every second's `pblack` equal to ffmpeg's, 25 of 25 each |

`--height 72` was refused (status 4) because NVIDIA's H.264 encoder takes nothing smaller than
160x64, which is why the scaled run used 108. Vulkan Video encodes no H.265 here, so the 10-bit
run went to AV1. The health check before and after each batch found nothing new, and the
kernel log showed no GPU error.

## What wasn't covered

`auto` wasn't run on the NVIDIA machine, where every interface is named, so its choice of
NVIDIA's Vulkan driver is checked by unit tests against capability reports only. NVDEC isn't
used by `transcode`. Matroska's mastering metadata isn't read for VP9, so tone mapping takes the
defaults it takes for a stream whose headers give no light. No run was timed: the test files
last a second or less (VP9 decoding speed is in `vaapi-vp9-decode.md` and
`nvdec-vp9-decode.md`).
