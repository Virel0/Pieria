# Vulkan Video against NVENC on one NVIDIA GPU, 2026-12-09

Stage 3's first milestone: Pieria's two H.264 encoders, `pieria gpu-encode` (Vulkan Video,
`docs/observations/vulkan-h264-encode.md`) and `pieria nvenc-encode` (NVENC,
`docs/decisions/nvenc.md`), compared on the same GPU for quality per bit and for speed. The
result is meant to show where Pieria should use each on NVIDIA. Both ran from main at `7f34450`.

In short: at the same quality, NVENC's presets P4 and P7 spend 4 to 5 % fewer bits than Vulkan
at its default quality level, and 7 to 8 % fewer with lookahead and adaptive quantisation, on
SSIM of the luma. On a smooth, cheap source they spend as much or slightly more. At equal
speed (NVENC P1 against Vulkan level 0) the two are 1.5 % apart on average. Vulkan's whole run
is shorter and uses about half the processor time of NVENC's fastest preset.

## Method

**Machine.** The AVX-512 x86-64 machine (8 cores, 16 threads) and its discrete NVIDIA GPU,
NVIDIA's driver 580.196.07, Vulkan 1.4.312 on the device, NVENC through API 12.1. Pieria was
built for `x86_64-unknown-linux-gnu`, release, in `rust:1.99-slim-trixie` (Rust 1.99); it needs
symbol versions up to GLIBC_2.35. Before each batch the script waited until the 1-minute load
was under 1.0, no ffmpeg and no other `pieria` process ran, and the GPU's encoder was idle and
had no sessions. It looked for ffmpeg again after every run, and after the batch it compared
the processor time `/proc/stat` counted with its own and its children's, and redid the batch if
others had used more than 0.15 of a processor on average. 44 batches were kept; 6 were redone
for other processes' use of the processor (0.18 to 0.73 of one), none for ffmpeg. In the kept
batches others used 0.044 to 0.067 of a processor.

**Inputs.** Four synthetic sources, 1920x1080, 30 pictures per second, 300 pictures (10 s),
NV12, made with ffmpeg 9.0.2 as a black box and not committed. No natural footage was used:
getting public-domain clips would have meant downloading files, which this work doesn't do.

| Input | Made from | What it stands for |
|---|---|---|
| `testsrc2` | `testsrc2=size=1920x1080:rate=30` | moving test pattern: flat colour, sharp edges, text |
| `grain` | `mandelbrot=size=1920x1080:rate=30,gblur=sigma=2,noise=alls=12:allf=t+u:all_seed=1234` | soft zooming detail under moving grain, standing in for camera noise |
| `motion` | one 2400x2400 `mandelbrot` picture (`start_scale=0.02:end_scale=0.02:maxiter=1024`), looped, then `scroll=horizontal=0.004:vertical=0.002,rotate=a=PI/8*sin(2*PI*t/5):ow=1920:oh=1080` | fine detail and smooth regions under fast panning and rotation |
| `gradients` | `gradients=size=1920x1080:rate=30:nb_colors=4:speed=0.03:seed=7` | slowly turning smooth gradients, as in animation; very few bits |

**Encodes.** Both encoders ran with `--width 1920 --height 1080 --fps 30 --codec h264 --gop
60`: segments of 2 s, each a closed group of an IDR picture then P pictures, no B pictures. Each
input was encoded at constant QP 18, 23, 28, 33 and 38, at CBR 3, 6 and 12 Mbit/s and at VBR 3,
6 and 12 Mbit/s (peaking at twice that), in eight configurations:

| Config | Encoder and options |
|---|---|
| `vk-q0` | `gpu-encode --quality-level 0` (the driver's default; the anchor) |
| `vk-q4` | `gpu-encode --quality-level 4` (the highest of the driver's five) |
| `nv-p1`, `nv-p4`, `nv-p7` | `nvenc-encode --preset pN --tuning high-quality` |
| `nv-p1-la-aq`, `nv-p4-la-aq`, `nv-p7-la-aq` | the same with `--lookahead 16 --aq` |

That is 352 encodes. Lookahead and adaptive quantisation (AQ) were only measured together.
Both encoders use high-quality tuning, the same one-second video buffer starting half full for
CBR and VBR, and the same segment layout. They differ in references: Pieria's Vulkan encoder
refers each P picture to the one before (`max_num_ref_frames` 1), while NVENC's presets set
`max_num_ref_frames` 3 and use up to three, as ffmpeg's `trace_headers` showed on the outputs.

**Runs.** Each batch was one input at one rate point: the eight configs took turns, four runs
each. The first run of each is a warm-up and not counted; the tables give the median of the
other three. Each output was hashed on every run: all 352 encodes gave the same bytes on all
four runs. Across the three counted runs of an encode, encode-only time spread (largest less
smallest) by a median of 0.7 % of its median, and by 9.1 % at most. Peak memory is the
process's largest resident set, from GNU time.

**Timing.** `encode_seconds` in both summaries is the time spent in the encoder less reading
the input and writing the output, with up to four pictures in flight beyond any lookahead. So
it is how long the encoder held the run up, not how long the GPU was busy, and its pictures per
second are an upper bound that depends on how fast pictures are fed. Setup is loading the
driver and opening the device, session and buffers. The whole run is the process's time from
start to exit, measured outside it; the summaries' own `wall_seconds` isn't used because the
Vulkan command takes it before the encoder is freed and the NVENC command after.

**Quality.** Every output was copied back to the arm64 desktop and decoded to NV12 by ffmpeg
9.0.2 as a black box. All 352 decoded with no message at `-v error`, to 300 pictures, with key
pictures exactly at 0, 60, 120, 180 and 240 and presentation order equal to decoding order.
`pieria ssim` scored each against its source, mean over pictures, for luma (Y) and for the
three planes weighed together (all), with `--window 8x8` (which gives ffmpeg's `ssim`
filter's figures, `docs/observations/ssim.md`) and with its default Gaussian window.

**BD-rate.** `bench/bd_rate.py` gives the Bjøntegaard delta bitrate of each config against
`vk-q0`, per input and per curve (the five QPs, the three CBR rates, the three VBR rates): the
natural log of the bitrate is interpolated against quality with monotone piecewise cubics
(Fritsch and Carlson), both curves are integrated over the quality range they share, and the
mean gap is turned back into a ratio. Negative means fewer bits than Vulkan for the same
quality. Quality is SSIM in decibels, -10·log10(1 - SSIM). BD-rate is usually taken on PSNR or
VMAF; on SSIM it is less standard, and SSIM rewards some things AQ doesn't aim at and misses
others it does. Every figure below can be reproduced from
`2026-12-09-vulkan-vs-nvenc.csv` beside this file:

    python3 bench/bd_rate.py --anchor vk-q0 --metric ssim_y_8x8 \
        docs/benchmarks/2026-12-09-vulkan-vs-nvenc.csv

## Quality per bit

### Constant QP

BD-rate against `vk-q0`, quality SSIM Y with the 8x8 window. The shared range was 16.7 to 32.1
dB on `testsrc2`, 11.1 to 13.3 on `grain`, 11.6 to 25.2 on `motion` and 25.6 to 31.2 on
`gradients`.

| Config | testsrc2 | grain | motion | gradients | Mean |
|---|---:|---:|---:|---:|---:|
| vk-q4 | -1.3 % | -1.9 % | -1.6 % | -0.9 % | -1.4 % |
| nv-p1 | -2.0 % | -1.8 % | -3.9 % | +1.5 % | -1.5 % |
| nv-p4 | -4.7 % | -5.2 % | -8.2 % | +0.8 % | -4.3 % |
| nv-p7 | -5.3 % | -5.5 % | -8.6 % | +0.2 % | -4.8 % |
| nv-p1-la-aq | -6.8 % | +1.0 % | -8.8 % | +4.1 % | -2.6 % |
| nv-p4-la-aq | -9.2 % | -5.3 % | -13.3 % | +0.2 % | -6.9 % |
| nv-p7-la-aq | -10.5 % | -6.7 % | -13.8 % | +0.2 % | -7.7 % |

The same with all three planes and the Gaussian window:

| Config | testsrc2 | grain | motion | gradients | Mean |
|---|---:|---:|---:|---:|---:|
| vk-q4 | -1.3 % | -1.0 % | -1.1 % | -0.6 % | -1.0 % |
| nv-p1 | -2.4 % | -0.4 % | -4.1 % | +1.7 % | -1.3 % |
| nv-p4 | -4.7 % | -2.7 % | -7.5 % | +1.4 % | -3.4 % |
| nv-p7 | -5.2 % | -3.0 % | -7.9 % | +0.7 % | -3.8 % |
| nv-p1-la-aq | -8.1 % | +11.2 % | -7.8 % | +10.0 % | +1.3 % |
| nv-p4-la-aq | -10.2 % | +5.8 % | -11.5 % | +6.6 % | -2.3 % |
| nv-p7-la-aq | -10.9 % | +4.6 % | -11.9 % | +6.0 % | -3.1 % |

AQ was on at constant QP too: it changed the bytes (for example 12,519,183 against 13,044,820
for `testsrc2` at QP 23 and P4), so those encodes vary QP within pictures. Its points are still
points on a rate-quality curve, which is all BD-rate needs.

### CBR and VBR

Quality SSIM Y, 8x8 window. Only `testsrc2` and `motion` give curves worth comparing here. On
`grain` the three rates span 12.1 to 12.6 dB (SSIM 0.939 to 0.945) whatever the encoder, since
the grain can't be predicted, so its BD-rates come from a sliver of quality and swing with any
small difference. `gradients` needs 0.3 to 0.6 Mbit/s at QP 18 to 38; given 3 to 12 Mbit/s,
most of its encodes spent far less than asked (up to 44 % less at CBR and 79 % at VBR) at SSIM
above 0.9996, and most VBR curves didn't overlap Vulkan's at all.

| Config | testsrc2 CBR | testsrc2 VBR | motion CBR | motion VBR | grain CBR | grain VBR |
|---|---:|---:|---:|---:|---:|---:|
| vk-q4 | -1.1 % | -1.1 % | -1.6 % | -1.8 % | -6.6 % | -7.2 % |
| nv-p1 | -2.4 % | -2.8 % | +1.8 % | +2.3 % | -6.6 % | -6.9 % |
| nv-p4 | -4.9 % | -5.2 % | -3.0 % | -2.9 % | -13.1 % | -14.4 % |
| nv-p7 | -5.8 % | -6.0 % | -4.6 % | -3.9 % | -13.8 % | -15.4 % |
| nv-p1-la-aq | -4.3 % | -5.3 % | +6.3 % | -2.2 % | +12.3 % | +10.7 % |
| nv-p4-la-aq | -7.5 % | -8.3 % | +0.8 % | -9.4 % | -2.0 % | -5.3 % |
| nv-p7-la-aq | -10.4 % | -11.3 % | +0.8 % | -9.8 % | -3.8 % | -6.7 % |

Both held CBR within 4.3 % of the rate asked for on `testsrc2`, `grain` and `motion`, except
NVENC with lookahead and AQ on `motion` at 3 Mbit/s, which spent 3.71 to 3.79 Mbit/s (24 to 26 %
over). That overshoot is in the `motion` CBR figures above. VBR came out 1.8 to 7.5 % over
its average on those three, on both encoders.

## Speed

Encode-only pictures per second, the median over the 11 rate points of each point's median, so
higher is faster. Whole run, setup, processor time (user and system) and peak memory are over
all inputs and points.

| Config | testsrc2 | grain | motion | gradients | Whole run (s) | Setup (ms) | Processor time (s) | Peak MiB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| vk-q0 | 938 | 1,075 | 1,036 | 1,212 | 0.43–0.52 | 109 | 0.22–0.24 | 188 |
| vk-q4 | 365 | 360 | 354 | 354 | 1.03–1.06 | 108 | 0.24–0.27 | 188 |
| nv-p1 | 1,018 | 1,113 | 1,068 | 1,235 | 0.65–0.66 | 107 | 0.43–0.50 | 130 |
| nv-p4 | 762 | 747 | 676 | 715 | 0.65–0.67 | 107 | 0.60–0.63 | 129 |
| nv-p7 | 352 | 348 | 299 | 306 | 1.15–1.42 | 107 | 1.05–1.18 | 129 |
| nv-p1-la-aq | 1,040 | 894 | 926 | 998 | 0.65–0.67 | 114 | 0.48–0.53 | 186 |
| nv-p4-la-aq | 633 | 619 | 568 | 602 | 0.90–0.92 | 114 | 0.66–0.70 | 186 |
| nv-p7-la-aq | 316 | 294 | 276 | 280 | 1.40–1.42 | 114 | 1.11–1.22 | 186 |

- **Encoder time:** `vk-q0` and `nv-p1` are level, 940 to 1,240 pictures a second, 31 to 41
  times real time for 1080p30. P4 runs at 0.6 to 0.75 times P1's speed, P7 at a quarter to a
  third of it, and Vulkan's level 4 at 0.3 to 0.4 times level 0's.
- **Lookahead and AQ** cost 16 to 17 % of P4's speed and 8 to 16 % of P7's. P1 was as fast
  with them on `testsrc2` and 13 to 20 % slower on the others.
- **Whole runs of NVENC end in steps of 0.25 s.** Each of the 1,056 NVENC runs took 0.64,
  0.89, 1.14, 1.39, 1.64 or 1.89 s from start to its summary, give or take 0.02 s, never
  between. Run with `--frames`, 1 to 100 pictures
  took 0.40 to 0.48 s and 200 or 300 took 0.65 s, with setup 0.11 to 0.19 s and encoding
  0.002 to 0.23 s: the run waits after its last picture for the next step, inside the driver;
  Pieria's own code has no sleep. Pieria keeps an encoder open across segments
  (`docs/decisions/gpu-encode-segments.md`), so this is paid once per encoder, not per segment.
- **Processor time:** Vulkan's stays at 0.22 to 0.27 s whatever the level; NVENC's grows with
  its encoding time and is 2 to 5.5 times Vulkan level 0's, which suggests the waiting thread
  polls the driver rather than sleeping (not checked further).
- **Memory:** NVENC without lookahead peaked at 129 to 130 MiB, Vulkan and NVENC with lookahead
  at 186 to 188 MiB, mostly the driver's mappings.

## Where each wins

- **NVENC P4 and P7 win on quality per bit** on the three sources with detail: 4.7 to 8.6 %
  fewer bits at constant QP, and 3 to 6 % at CBR and VBR on `testsrc2` and `motion`. P7 gains
  0.3 to 0.6 points over P4 at constant QP for about half P4's speed.
- **Lookahead and AQ add 4.5 to 5 points more** on `testsrc2` and `motion` at constant QP with
  SSIM Y, but turn into a loss of 4.6 to 11.2 % on `grain` and `gradients` when chroma and the
  Gaussian window count. SSIM can't settle whether AQ helps; a perceptual measure is needed.
- **Vulkan holds its own on smooth, cheap pictures:** on `gradients` every NVENC config spent
  0.2 to 4 % more at constant QP.
- **At equal speed they are level:** NVENC P1 against Vulkan level 0 is -1.5 % at constant QP
  (from -3.9 % to +1.5 % per input), and its CBR and VBR figures go both ways.
- **Vulkan wins on the whole run and the processor:** 0.43 to 0.52 s against NVENC's 0.65 s
  for the same work at the same encoder speed, and about half the processor time.
- **Vulkan's level 4 isn't worth its cost:** 1.4 % fewer bits at constant QP for 2.6 to 3.4
  times level 0's encoder time, where NVENC P4 gives 4.3 % for 1.2 to 1.7 times.

## What this decides

A recommendation for the owner, not a decision:

- **Live transcoding** (a player waiting, several streams at once, the processor shared with
  the rest of the server): Vulkan Video at quality level 0. It is as fast as NVENC's fastest
  preset, 1.5 % from it in bits on average, ends its run sooner, uses about half its
  processor time, and is the same code path as the other vendors' GPUs. NVENC P4 is still 22
  to 25 times real time if the 4 % in bits matters more than the processor time.
- **Pre-warming and stored encodes** (no one waiting, bits kept): NVENC P4 with high-quality
  tuning, 3 to 8 % fewer bits than Vulkan on detailed pictures. P7 adds little for 2.1 to 2.3
  times P4's encoder time. Lookahead with AQ should wait for a perceptual comparison before
  it becomes a default.
- **Before settling on NVENC for quality,** try more than one reference picture in the Vulkan
  encoder: NVENC's presets use up to three and Pieria's Vulkan encoder one, and the driver
  offers up to 16 through Vulkan. Some of NVENC's lead may be that, not the interface.

## Caveats

- One GPU, one driver version, one machine. Other NVIDIA generations and drivers may rank
  the two differently, and Vulkan quality levels mean whatever each driver makes of them.
- Synthetic inputs only, four of them, 10 s each; no natural footage. `grain` and `motion`
  stand in for camera noise and camera motion, but aren't them.
- SSIM, not VMAF or PSNR, and BD-rate on SSIM is less standard. The 8x8 and Gaussian windows
  agree on direction except where AQ is involved.
- Three rate points per CBR or VBR curve are few for BD-rate; the QP curves have five.
- Lookahead and AQ were measured only together, with a lookahead of 16 pictures.
- The two encoders aren't configured identically beyond the options above: references (one
  against up to three) and whatever else each driver's tuning chooses differ.
- Encode-only speed is an upper bound that depends on feeding pictures from the page cache.
  The first batch of each input read it from disk; first runs were all discarded.
