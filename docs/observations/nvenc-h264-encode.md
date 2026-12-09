# H.264 encoding with NVENC, as observed

`pieria nvenc-encode` was run on 2026-12-09 on the AVX-512 x86-64 (NVIDIA) machine, with NVIDIA's
driver 580.196.07 and its discrete GPU, the build made for x86-64 against glibc (it needs symbol
versions up to GLIBC_2.35). Every output was checked with ffmpeg and ffprobe as black boxes on
another machine.

## Inputs

Two 1080p sources of 180 pictures at 30 per second, made with ffmpeg's `lavfi` as raw NV12, 560 MB
each:

- `testsrc2`, ffmpeg's moving test pattern: flat colours, sharp edges, text.
- A zooming Mandelbrot set softened with `gblur=sigma=2` and given moving grain with
  `noise=alls=12:allf=t+u`, standing in for camera footage: soft detail, motion and noise that
  can't be predicted.

Each was encoded in segments of 60 pictures (`--gop 60`), so each output holds three.

## What every output was checked for

All 19 outputs (nine settings for each source, and `testsrc2` once more from planar `yuv420p`):

- ffmpeg decodes each with no message at `-v error`, and ffprobe counts 180 pictures.
- Pictures 0, 60 and 120, and only those, are IDR pictures (NAL type 5) and key frames; every other
  picture is a P picture. ffprobe reports High profile, level 4.0 and no B pictures.
- Each segment, cut from the file at its parameter sets, decodes alone: 60 pictures, no message.
  So nothing refers across a segment's start.
- The NAL unit types in the files are 1, 5, 7 and 8 only: each IDR picture is led by one sequence
  and one picture parameter set, and the driver adds no SEI or access unit delimiters.
- Encoding `testsrc2` from planar `yuv420p`, converted to NV12 on the CPU, gave the same bytes as
  encoding the NV12 file.

## Sizes, speed and quality

The command was run as `pieria gpu-encode` is, with the same options (`--fps 30 --codec h264 --gop
60`, then `--qp 23`, or `--bitrate 6M` with `--rate-control cbr` or VBR's default, peaking at 12
Mbit/s, with a one-second buffer starting half full), and NVENC's own preset, tuning, lookahead and
AQ options. Speed is the median of three runs. Encode-only time is the time spent in the encoder,
as `gpu-encode` counts it: copying pictures into CUDA memory, encoding them and copying the
bitstream out, with up to four pictures beyond the lookahead in flight, and without reading the
input, converting it or writing the output. So it measures how long the encoder held the run up,
not how long the GPU was busy. The wall time adds about 0.11 s of setup (loading the driver,
opening the session and its buffers) and reading the input from the page cache. SSIM is the mean
over the pictures from `pieria ssim`, each output decoded to raw NV12 by ffmpeg and scored against
the raw input: with `--window 8x8`, which gave ffmpeg's `ssim` filter's figures to within
0.000001 on every output here, and with its default Gaussian window.

`testsrc2`:

| Settings | Bytes | Mbit/s | Encode-only pictures/s | Wall s | SSIM Y, 8x8 | SSIM all, 8x8 | SSIM all, Gaussian |
|---|---:|---:|---:|---:|---:|---:|---:|
| QP 23, P4 | 7,833,824 | 10.45 | 776 | 0.65 | 0.9983 | 0.9985 | 0.9984 |
| QP 23, P1 | 7,712,171 | 10.28 | 937 | 0.39 | 0.9982 | 0.9984 | 0.9983 |
| QP 23, P7 | 7,923,645 | 10.56 | 346 | 0.89 | 0.9984 | 0.9986 | 0.9985 |
| QP 23, P4, low-latency | 7,833,824 | 10.45 | 734 | 0.64 | 0.9983 | 0.9985 | 0.9984 |
| CBR 6 Mbit/s, P4 | 4,488,913 | 5.99 | 753 | 0.64 | 0.9950 | 0.9954 | 0.9952 |
| VBR 6 Mbit/s, P4 | 4,937,374 | 6.58 | 752 | 0.64 | 0.9956 | 0.9959 | 0.9958 |
| VBR, lookahead 16 | 4,898,012 | 6.53 | 632 | 0.64 | 0.9956 | 0.9959 | 0.9958 |
| VBR, AQ | 4,801,609 | 6.40 | 748 | 0.64 | 0.9955 | 0.9959 | 0.9957 |
| VBR, lookahead 16, AQ | 4,759,526 | 6.35 | 624 | 0.64 | 0.9955 | 0.9959 | 0.9957 |
| QP 23, P4, from `yuv420p` | 7,833,824 | 10.45 | 1369 | 0.64 | 0.9983 | 0.9985 | 0.9984 |

The grainy source:

| Settings | Bytes | Mbit/s | Encode-only pictures/s | Wall s | SSIM Y, 8x8 | SSIM all, 8x8 | SSIM all, Gaussian |
|---|---:|---:|---:|---:|---:|---:|---:|
| QP 23, P4 | 4,463,388 | 5.95 | 788 | 0.65 | 0.9433 | 0.9573 | 0.9567 |
| QP 23, P1 | 4,429,643 | 5.91 | 1170 | 0.39 | 0.9431 | 0.9571 | 0.9565 |
| QP 23, P7 | 4,480,487 | 5.97 | 338 | 0.89 | 0.9434 | 0.9574 | 0.9567 |
| QP 23, P4, low-latency | 4,463,388 | 5.95 | 754 | 0.64 | 0.9433 | 0.9573 | 0.9567 |
| CBR 6 Mbit/s, P4 | 4,214,608 | 5.62 | 752 | 0.64 | 0.9430 | 0.9570 | 0.9563 |
| VBR 6 Mbit/s, P4 | 4,816,900 | 6.42 | 750 | 0.64 | 0.9434 | 0.9574 | 0.9567 |
| VBR, lookahead 16 | 4,747,849 | 6.33 | 634 | 0.64 | 0.9434 | 0.9573 | 0.9567 |
| VBR, AQ | 4,767,253 | 6.36 | 738 | 0.64 | 0.9431 | 0.9568 | 0.9559 |
| VBR, lookahead 16, AQ | 4,721,174 | 6.29 | 622 | 0.64 | 0.9430 | 0.9568 | 0.9559 |

What the numbers say, for the comparison with Vulkan Video:

- Each output was the same size on all three runs: NVENC is deterministic for the same settings.
  Encode-only time varied more: the first run at QP 23 and P4 took 0.14 to 0.16 s against 0.23 to
  0.24 s for the next two, on both sources.
- At constant QP, low-latency tuning gave the same bytes as high-quality tuning.
- P7 took 2.2 to 2.3 times as long as P4, for 0.4 to 1.2 % more bytes at the same QP and an SSIM
  higher in the fourth decimal place. P1 was 21 to 48 % faster than P4.
- Lookahead 16 cost 15 to 16 % of speed, spatial AQ under 2 %. At 6 Mbit/s VBR they spent 0.8 to
  3.6 % fewer bytes for the same 8x8 SSIM to within 0.0006; with AQ on the grainy source, SSIM fell
  by 0.0006 (8x8) to 0.0008 (Gaussian). SSIM doesn't measure what AQ aims at, so a perceptual
  measure is needed to judge them.
- The one-second buffer holds CBR to its rate: 5.99 and 5.62 Mbit/s against 6 asked for.
- The grain dominates the second source: its SSIM stays near 0.943 for luma whatever the bits,
  since the noise can't be predicted and is mostly lost.
- From `yuv420p` the encode-only speed was 1,369 pictures a second against 776 from NV12, with the
  same bytes: converting each picture on the CPU gives the GPU time to finish the pictures in
  flight, so the loop waits on it less. Encode-only speeds compare runs that feed pictures the
  same way.

## The driver and lookahead

NVENC's header says that once `nvEncEncodePicture` returns success in synchronous mode, the output
buffers submitted so far can be locked in order. With lookahead on, that isn't what the driver did:
with a depth of 4, the first four submissions returned `NV_ENC_ERR_NEED_MORE_INPUT`, the fifth
returned success, locking the first picture's buffer worked, and locking the second's crashed the
process inside the driver with a segmentation fault. So after each success Pieria never reads the
newest lookahead depth of pictures, and reads the rest after the end-of-stream submission. It
keeps four more pictures in flight beyond those, so it reads even fewer. Depths 1, 4, 16 and 31
ran cleanly with every picture in order when it kept only the lookahead's pictures back, and 4 and
16 again with the four more.

## Not measured here

- ffmpeg's own NVENC encoder, for speed and memory beside Pieria's. Encoding here isn't yet a job
  Melete runs, so the speed rule doesn't apply yet.
- Perceptual quality (VMAF), for judging lookahead and AQ.
