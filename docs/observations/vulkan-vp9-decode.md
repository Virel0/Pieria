# Decoding VP9 through Vulkan Video, as observed

`pieria gpu-decode --api vulkan` was run on 2026-12-17 on an NVIDIA GPU with driver 580.196.07,
the only Vulkan driver the loader was given (`VK_DRIVER_FILES`), the binary built for x86-64
against glibc. Each stream's frames were written raw (NV12, or P010 at 10 bits) and compared,
frame by frame in output order, by MD5 with what ffmpeg's software VP9 decoder puts out
(`-f framemd5`), and by CRC-32 with the `.crc` files beside the streams, ffmpeg used as a black
box both times.

The driver listed `VK_KHR_video_decode_vp9`, and for profile 0, 4:2:0 at 8, 10 and 12 bits
among others, answered pictures from 128x128 to 8192x8192, 16 DPB slots and 16 active
references, decoding into the reference picture itself (`coincide`).

The streams are the decoder's GPU test streams, `crates/pieria-gpu/tests/files/vp9-*.ivf`, made
by that folder's `make.sh`:

| Stream | Frames | Exact |
|---|---|---|
| 256x144, two passes, hidden alternate reference frames in superframes, compound prediction, `-frame-parallel 0` | 24 | 24 |
| The same as profile 2, 10 bits | 12 | 12 |
| 256x144, segmentation (`-aq-mode` 1) | 8 | 8 |
| 256x144, error resilient | 8 | 8 |
| 512x256, two tile columns | 3 | 3 |
| 256x256, four tile rows | 2 | 2 |
| 201x145 (odd) | 6 | 6 |

Every frame matched, 63 of 63, by both MD5 and CRC-32, and none was dropped. The 128x96 stream
of `pieria-headers`' tests was refused before a session was made (exit status 4): the driver's
smallest VP9 picture is 128x128, as NVDEC's is, so none of those streams, all smaller, could be
used. The health check before and after each batch found nothing, and the kernel log showed no
GPU error.

## What wasn't covered

The streams had no intra-only frames, `show_existing_frame`, frames of different sizes, or
quantizer deltas: libvpx, run through ffmpeg, writes none of these
(`vaapi-vp9-decode.md`). Intel's and AMD's Vulkan drivers weren't tried: neither offers VP9
decoding by default (`vulkan-video-capabilities.md`).
