# NVENC H.265 and AV1 against NVENC H.264, 2026-12-13

Pieria's NVENC encoder in its three codecs, `pieria nvenc-encode --codec h264|h265|av1`, on one
NVIDIA GPU, for quality per bit and speed. The anchor is H.264 at preset P4, what stored copies
use since the 2026-12-09 decision. In short: at P4, H.265 spends 16 to 47 % fewer bits than
H.264 at the same luma SSIM on three of the four sources at constant QP, and the same bits on the
flat test pattern; AV1 spends 30 to 74 % fewer on those three and 10 % fewer on the test pattern.
On the test pattern AV1 does worse once chroma is counted. Both run at about H.264's speed at P4,
AV1 a little faster.

The plan was to compare against ffmpeg's `hevc_nvenc` and `av1_nvenc` at the same presets. That
wasn't possible here: the only ffmpeg on the machine with the GPU (a static 7.0.2 build) has no
NVENC encoders, and nothing may be downloaded or installed for this work. So the comparison is
between Pieria's own codecs on the same hardware.

## Method

**Machine.** The AVX-512 x86-64 machine (8 cores, 16 threads) and its discrete NVIDIA GPU,
driver 580.196.07, NVENC through API 12.1. Pieria was built for `x86_64-unknown-linux-gnu`,
release, in `rust:1.99-slim-trixie`; it needs symbol versions up to GLIBC_2.35. Batches ran one
at a time, the first (`testsrc2`, 168 encodes) and then at most 16 encodes each; before each the
machine's 1-minute load was under 1.0 and no ffmpeg ran, and the script stopped if one appeared.

**Inputs.** Four synthetic 1920x1080 sources at 30 pictures per second, 150 pictures (5 s) each,
made with ffmpeg 9.0.2 as a black box as in `2026-12-09-vulkan-vs-nvenc.md` (`testsrc2`,
`grain`, `motion`, `gradients`), as NV12; `grain` and `gradients` again as P010 for the 10-bit
codecs. They aren't committed.

**Encodes.** `--width 1920 --height 1080 --fps 30 --gop 60` throughout: segments of 2 s, each an
IDR picture (an AV1 key frame) then P pictures, no B pictures, high-quality tuning, no lookahead
or adaptive quantisation. Each config was run at five constant QPs (18, 23, 28, 33, 38 for H.264
and H.265; quantiser indexes 50, 90, 130, 170, 210 for AV1) and at VBR 3, 6 and 12 Mbit/s
(peaking at twice that, a one-second buffer starting half full).

| Config | Codec and preset | Inputs |
|---|---|---|
| `nv-h264-p4` | H.264 High, P4 (the anchor) | all four |
| `nv-hevc-p1`, `nv-av1-p1` | H.265 Main, AV1 8-bit, P1 | `testsrc2` |
| `nv-hevc-p4`, `nv-av1-p4` | P4 | all four |
| `nv-hevc-p7`, `nv-av1-p7` | P7 | all four |
| `nv-hevc10-p4`, `nv-av110-p4` | H.265 Main 10, AV1 10-bit, P4 | `grain`, `gradients` as P010 |

`testsrc2` ran each encode three times, the others twice; the tables give medians. Every run of
an encode gave a stream of the same size.

**Checks.** Every output (208) was copied back to the arm64 desktop and decoded by ffmpeg 9.0.2:
each to 150 pictures, key pictures at 0, 60 and 120 only, and each segment, cut from the file at
its parameter sets or at a temporal delimiter followed by a sequence header, decoded alone to its
60 or 30 pictures. At `-v warning`, 195 decoded with no message. The other 13 (H.264 and H.265
Annex B streams of 6 to 18 MB, the anchor's among them) got one message from ffmpeg's raw stream
reader, `not enough frames to estimate rate; consider increasing probesize`: an elementary stream
has no timestamps, and the reader probes only 5 MB by default. With `-probesize 100M` all 13
decode with no message, to every picture. No AV1 stream drew a message.

**Quality.** `pieria ssim --window 8x8` (which gives ffmpeg's `ssim` filter's figures) of each
decoded output against its source, mean over pictures, for luma and for the three planes.
`bench/bd_rate.py` gives the BD-rate of each config against the anchor per input and curve (the
QPs, the VBR rates), on SSIM in dB.

## Quality per bit

BD-rate against `nv-h264-p4`, luma SSIM (negative is fewer bits for the same quality). "No
overlap" means the two curves reach no common quality range (on `gradients` every VBR encode is
near-lossless):

| Input | Curve | H.265 P4 | H.265 P7 | AV1 P4 | AV1 P7 |
|---|---|---:|---:|---:|---:|
| `testsrc2` | QP | +0.8 % | -5.5 % | -9.6 % | -12.1 % |
| `testsrc2` | VBR | -1.3 % | -7.8 % | -10.2 % | -13.7 % |
| `grain` | QP | -29.9 % | -31.1 % | -57.1 % | -57.9 % |
| `grain` | VBR | -7.8 % | -12.2 % | -21.9 % | -24.5 % |
| `motion` | QP | -16.0 % | -19.4 % | -29.7 % | -32.3 % |
| `motion` | VBR | -30.4 % | -31.6 % | -42.8 % | -45.5 % |
| `gradients` | QP | -47.0 % | -46.0 % | -73.9 % | -72.6 % |
| `gradients` | VBR | no overlap | no overlap | no overlap | no overlap |

At P1 on `testsrc2`, H.265 is +2.6 % (QP) and +2.2 % (VBR), AV1 +1.1 %
and -1.4 %.

With all three planes weighed together the order holds except on `testsrc2`, where AV1 is worse
than the anchor (P4 +31.7 % at QP, +32.1 % at VBR; P7 +17.1 %, +15.9 %) and H.265 the same
(-0.1 %, -0.9 % at P4). On `gradients` at VBR, which reaches no common range on luma, AV1 at P4
is +41.2 % and H.265 -23.0 % on all planes. On `grain` at VBR, H.265 P4 is +1.7 %.

At 10 bits, AV1 against H.265 Main 10 at P4, luma SSIM: `grain` -20.2 % (QP), -19.1 % (VBR);
`gradients` -45.4 % (QP), no overlap at VBR.

## Speed and memory

Medians over every encode of the config. Encode-only time is `encode_seconds` from the summary:
time in the encoder, copying pictures in and bitstreams out, without reading the input or
writing the output, with up to four pictures in flight. The whole run is the process's time
from start to exit, and CPU its user and system time, from GNU time, as is the peak resident set.

| Config | Encodes | Encode-only pictures/s (range) | Whole run, s | CPU, s | Peak memory, MiB |
|---|---:|---:|---:|---:|---:|
| `nv-h264-p4` | 32 | 735 (548 to 1,228) | 0.40 | 0.38 | 129 |
| `nv-hevc-p1` | 8 | 1,503 (1,357 to 1,668) | 0.41 | 0.28 | 138 |
| `nv-hevc-p4` | 32 | 613 (513 to 633) | 0.65 | 0.42 | 138 |
| `nv-hevc-p7` | 32 | 194 (188 to 199) | 1.15 | 0.94 | 138 |
| `nv-av1-p1` | 8 | 1,542 (1,449 to 1,655) | 0.41 | 0.28 | 139 |
| `nv-av1-p4` | 32 | 876 (704 to 893) | 0.40 | 0.35 | 139 |
| `nv-av1-p7` | 32 | 469 (447 to 479) | 0.65 | 0.49 | 139 |
| `nv-hevc10-p4` | 16 | 691 (646 to 1,032) | 0.65 | 0.42 | 146 |
| `nv-av110-p4` | 16 | 1,002 (937 to 1,127) | 0.40 | 0.35 | 147 |

Whole runs fall on steps a quarter of a second apart, as NVENC's teardown did for H.264
(`2026-12-09-vulkan-vs-nvenc.md`), so they say little about speed at this length.

## What this doesn't show

- ffmpeg's `hevc_nvenc` and `av1_nvenc` weren't run (above). Their defaults at P4 may differ from
  Pieria's segments (no B pictures, fixed segment length), so the comparison still has to be
  made where an ffmpeg with NVENC can run.
- Synthetic sources only; no natural footage, as nothing was downloaded.
- Lookahead and adaptive quantisation, which helped H.264 by 2 to 3 % in the earlier comparison,
  weren't measured for the new codecs.
