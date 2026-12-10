# Decoding through VA-API, as observed

`pieria gpu-decode --api vaapi` was run on 2026-12-10 on the AVX-512 x86-64 machine of
`vulkan-video-capabilities.md`, on its AMD integrated GPU: render node `renderD129`, Mesa 25.2.8's
radeonsi VA-API driver, libva 2.12 (VA-API 1.20). The NVIDIA GPU beside it has no VA-API driver
installed; `pieria gpu` reports its node as `no-driver` (`VA_STATUS_ERROR_UNKNOWN` from
`vaInitialize`) and the decoder passes over it. The binary was built for x86-64 against glibc (it
needs symbol versions up to GLIBC_2.35).

The Intel Gen11 machine couldn't be used: its GPU was hung (the kernel had marked it wedged after
a failed reset), so its VA-API driver didn't start. Nothing here is checked on Intel's driver.

Every picture was compared with ffmpeg 7.0.2's software decoders, used as a black box: ffmpeg
decoded each stream to raw NV12 or P010 (`-fps_mode passthrough -f rawvideo`), Pieria did the
same, and the two were compared picture by picture by MD5, in output order.

## Bit-exactness

1080p streams, 240 pictures each at 30 per second, made by libx264 (preset medium) and libx265
(preset fast) from ffmpeg's `testsrc2` and `mandelbrot`:

| Stream | What it has | Pictures matching |
|---|---|---|
| h264-pyramid | High, B-pyramid of three, four references | 240 of 240 |
| h264-slices | four slices a picture, B-frames, three references | 240 of 240 |
| h264-cavlc | Main with CAVLC, B-frames | 240 of 240 |
| h264-baseline | Constrained Baseline, three references | 240 of 240 |
| h264-weighted | fades, explicit weights in P slices, implicit in B | 240 of 240 |
| h264-cqm | scaling matrices of its own, counting up in raster order, 8x8 transforms | 240 of 240 |
| h264-mbaff | interlaced frames (MBAFF), top field first, B-frames | 240 of 240 |
| h264-odd | 1918x1078, cropped from 1920x1088 | 240 of 240 |
| h264-cut | a stream with an IDR picture every 60, cut at its third | 120 of 120 |
| hevc-open-gop | B-pyramid of four, a CRA picture every 48 with RASL pictures | 240 of 240 |
| hevc-refs | B-pyramid of seven, five references | 240 of 240 |
| hevc-main10 | Main 10, open GOPs | 240 of 240 |
| hevc-main10-weighted | Main 10, fades, explicit weights, the default scaling lists | 240 of 240 |
| hevc-slices | four slices a picture with wavefronts | 240 of 240 |
| hevc-weighted | fades, explicit weights in P and B slices | 240 of 240 |
| hevc-odd | 1918x1078 through the conformance window | 240 of 240 |
| hevc-cut | open GOPs cut at the third CRA picture, its RASL pictures left out | 144 of 144 |

That is 3,984 of 3,984 pictures.

Small streams: the nine of `crates/pieria-gpu/tests/files` (176x144, the GPU crate's H.264 and
H.265 decoder tests), 99 of 99 pictures; the H.265 streams of `crates/pieria-headers/tests/files/hevc`
(64x64), 140 of 140 pictures in the nine that start at an IRAP picture (`mid`, which doesn't,
puts out 12 pictures to ffmpeg's 15, as `vulkan-h265-decode.md` describes); and that folder's
interlaced H.264 streams at 64x64, 14 of 14. Its 64x48 H.264 streams were refused, as below.

The ignored GPU test (`crates/pieria-vaapi/tests/gpu.rs`), run with `--test-threads=1`, passed
its capability and refusal tests; its decode test failed on one of its fourteen streams, and
which one wasn't learnt before the GPU hung (below). Nine of them are the GPU crate's streams,
which matched above; the five of this crate's own are a frame-number gap filled from the last
reference (`h264-gaps-176x144`), matrices of its own, CAVLC with slices, and two crops to 174x142,
whose 1080p kinds matched but for the gap. The test now names every stream that differs.

## What drivers take differently from the headers' wording

- **H.265 scaling lists in raster order.** `va_dec_hevc.h` describes `VAIQMatrixBufferHEVC`'s
  lists as H.265's `ScalingList[ sizeId ][ matrixId ][ i ]`, which the bitstream codes in the
  up-right diagonal scan. Given so, radeonsi decoded every picture of a stream with scaling lists
  wrong (the GPU crate's `hevc-scaling-176x144` and `hevc-main10-176x144`, the latter with the
  default lists); given in raster order, every picture matched. H.264's lists go in raster order
  too, as `va.h` says; the H.264 stream with matrices of its own matched so.
- **Sizes below the driver's smallest** are refused by `vaCreateContext` with
  `VA_STATUS_ERROR_RESOLUTION_NOT_SUPPORTED`, not by any attribute asked before: radeonsi refused
  the 64x48 streams of `crates/pieria-headers/tests/files/h264` there, while the 64x64 H.265 ones
  decoded. Pieria reports such a stream as one no GPU here decodes (exit status 4).

## Speed

Pictures per second of decoder time at 1080p (the summary's `pictures_per_second`: the run less
reading the input, writing the pictures and opening the session), one run each, with the
pictures written to a pipe a hashing process read:

| Stream | Pictures per second |
|---|---|
| h264-baseline | 1,022 |
| h264-pyramid | 889 |
| h264-cavlc | 882 |
| h264-weighted | 852 |
| h264-mbaff | 851 |
| h264-cut | 838 |
| h264-cqm | 697 |
| h264-slices | 673 |
| h264-odd | 663 |
| hevc-weighted | 683 |
| hevc-odd | 687 |
| hevc-slices | 658 |
| hevc-cut | 647 |
| hevc-open-gop | 559 |
| hevc-refs | 454 |
| hevc-main10-weighted | 425 |
| hevc-main10 | 424 |

Each picture is copied out once its decode is waited for, through an image derived from its
surface or, where the driver can't derive one, an image the driver copies into (which of the two
radeonsi took wasn't recorded), so these include the copy (3 MB a picture at 8 bits, 6 MB at 10). ffmpeg's own VA-API decoding wasn't
timed beside them: the GPU hung first (below), and the machine's ffmpeg in its usual place was
built without VA-API.

## AV1

The five AV1 streams of `crates/pieria-gpu/tests/files` (SVT-AV1, 256x144 and 512x256:
hierarchical prediction with frames shown later, the same cut at a key frame, 10 bits with film
grain, superres, four tiles) matched libdav1d's frames without grain, every frame (46 of 46), in
the ignored GPU test. No 1080p AV1 stream was compared: the first tried hung the GPU.

## A GPU hang

Decoding a 1080p 10-bit AV1 stream (SVT-AV1 preset 8 from `mandelbrot`, 240 frames) left
the decode waiting on the GPU, and from then on the GPU answered nothing: the process couldn't be
ended, a `vainfo` on the node hung opening it, and the kernel's memory-manager workers waited
with them. Two of those workers had already been waiting for hours before, so the GPU may have
been unwell before this run. Only a reset with root rights brings it back.
