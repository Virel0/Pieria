# The picture shader, as measured

Measured on 2026-12-10 on three Vulkan implementations: an NVIDIA discrete GPU (driver
580.196.07), an AMD integrated GPU (Mesa 25.2.8, RADV) and Mesa's software rasteriser
(llvmpipe, LLVM 20.1.2) on one machine, and a low-power integrated GPU on Mesa 26.3.1's ANV
driver on another. ffmpeg 9.1 was used as a black box to make the test clips and the
conversions compared with. With the SDR white's default at 203 cd/m2, the GPU tests, the
comparison with ffmpeg and the speed were run again on the NVIDIA, AMD and ANV GPUs, the same
day; llvmpipe wasn't run again.

## Against the CPU's maths

The GPU tests (`vulkan::compute::tests`, `vulkan::decoder::tests`) compare every sample with
`picture::reference`, the same maths in 64-bit floats, on noise pictures (every code value,
colours far outside every gamut).

| What | NVIDIA, AMD, llvmpipe | ANV |
|---|---|---|
| Depth and range, 1x1 to 1921x17 | within 1, a same-depth copy exact | within 1, a copy exact |
| Scaling, 7 cases, 1x1 up to 4K down | within 1 | within 1 |
| Matrix changes, 352x288 and 353x289 to 176x144 | within 1 | within 1 |
| Tone mapping, PQ and HLG, 1080p, 4K to 1080p, 640x360 to 720p, SDR white 100 | 1080p PQ: 8 at most (before the fix below; the rest not run) | 8 at most; 85 of 9,331,200 samples more than 1 off (1080p), 206 of 9,331,200 (4K to 1080p), 31 of 4,147,200 (720p) |
| The same, SDR white 203 | NVIDIA 5 at most; 1, 6 and 16 samples more than 1 off. AMD 7 at most; 96, 235 and 80 | 7 at most; 102, 254 and 31 samples more than 1 off |
| Decoding with processing: H.264, a change of matrix and 176x144 to 97x55 | not run | 3 pictures, every sample within 1 |
| Decoding with processing: H.265 Main 10, tone-mapped to 8 bits and 97x55 | not run | 10 pictures, every sample within 1 |

The tone-mapped samples more than one code value off are colours gamut mapping leaves with a
component near zero in linear light: BT.1886's 1 / 2.4 power is infinitely steep there, so a
32-bit rounding error of 1e-5 moves the encoded component by about two code values. Taking the
luminance for gamut mapping from the BT.2020 light rather than after the change of primaries
(where the components of dark colours far outside BT.709 cancel) didn't change the largest
difference; it stays at 8 on noise pictures, and is 7 with an SDR white of 203 cd/m2.

## Against ffmpeg

Clips from `testsrc2`, 10 pictures each, x265 10-bit: SDR BT.709 at 3840x2160; PQ (BT.2020,
`zscale` from BT.709 with a nominal peak of 203 cd/m2, so SDR white lands on HDR reference white;
mastering display 1,000 to 0.005 cd/m2, `MaxCLL` 1,000) at 1920x1080 and 3840x2160; HLG (nominal
peak 1,000) at 1920x1080; and x264 BT.601 at 720x480. The pictures were decoded by ffmpeg to
P010 or NV12 and put through `Gpu::picture_processor` on the ANV GPU; scores are ffmpeg's PSNR
and Pieria's SSIM (Gaussian window), per plane, against ffmpeg's conversion.

| Conversion | ffmpeg's | PSNR Y / U / V (dB) | SSIM Y / U / V |
|---|---|---|---|
| 4K to 1080p, bicubic | `zscale=f=bicubic:param_a=0:param_b=0.5` | 54.9 / 55.5 / 55.8 | 0.9975 / 0.9986 / 0.9981 |
| 4K to 1080p, bilinear | `zscale=f=bilinear` | 54.9 / 55.5 / 55.8 | 0.9975 / 0.9986 / 0.9981 |
| BT.601 to BT.709, 480p | `zscale=min=170m:m=bt709` | 56.4 / 38.8 / 35.3 | 0.9997 / 0.9912 / 0.9912 |
| PQ 1080p to SDR, white 203 | `libplacebo=tonemapping=bt.2390` | 20.9 / 25.0 / 21.7 | 0.943 / 0.944 / 0.921 |
| PQ 4K to 1080p SDR, white 203 | the same, scaled bicubic | 22.4 / 25.5 / 22.4 | 0.947 / 0.946 / 0.925 |
| PQ 4K to SDR, white 203 | the same | 21.2 / 25.1 / 21.8 | 0.949 / 0.948 / 0.925 |
| PQ 1080p to SDR, white 100 | the same | 12.1 / 20.9 / 18.3 | 0.837 / 0.905 / 0.914 |
| HLG 1080p to SDR, white 203 | the same | 11.5 / 15.8 / 16.3 | 0.889 / 0.875 / 0.892 |

Scaling matches zimg's filters closely. The matrix change differs in chroma, where `zscale`
upsamples and downsamples chroma with its own filter and Pieria converts chroma at its sites
with luma filtered to chroma's bandwidth. Tone mapping differs most: ffmpeg's own `tonemap`
filter has no BT.2390 curve, so libplacebo's (through ffmpeg) is the nearest, and it does more
than BT.2390 describes (its own handling of HDR reference white, black point and gamut). With
an SDR white of 203 cd/m2 Pieria's pictures are brighter on average (mean luma code 140 against
120); with 100, much brighter (178). That is why 203 cd/m2 became the default. The HLG clip, made with SDR white near HLG's peak, comes
out near white in Pieria and in mid-grey in libplacebo. Run again on the merged code, every
figure above came out the same to the digits shown.

## Speed of the first version

The first version ran in one pass (each output sample summing its 2-D window from the input
planes). GPU time between timestamps around the dispatch, 30 noise pictures, in pictures a
second, on the ANV GPU (a low-power part), the NVIDIA GPU and the AMD integrated GPU:

| Work | ANV | NVIDIA | AMD |
|---|---|---|---|
| 4K PQ to 1080p SDR, bicubic | 6 | 201 | 12 |
| 4K PQ to 1080p SDR, bilinear | 26 | 309 | 49 |
| 4K to 1080p, bicubic, colours kept | 12 | 660 | 24 |
| 1080p PQ to SDR, bicubic | 27 | 294 | 87 |

Bicubic tone mapping while shrinking is the slowest because each output chroma sample reads
luma through the filter stretched to chroma's spacing: 15 taps a side at 4K to 1080p.

Against ffmpeg on the ANV GPU's machine, the 10 pictures of each clip from raw P010 on disk to
NV12, whole processes, two runs each: Pieria through a harness around `Gpu::picture_processor`
(not in the repository), ffmpeg with libplacebo on the same GPU through Vulkan for tone mapping
and `zscale` on the processor for scaling. Memory isn't compared, as the harness reads the
whole input into memory first.

| Work | Pieria wall / CPU (s) | ffmpeg wall / CPU (s) |
|---|---|---|
| 4K PQ to 1080p SDR, bicubic | 1.89-1.93 / 0.21-0.22 | 1.13 / 1.11 |
| 1080p PQ to SDR, bicubic | 0.49-0.50 / 0.10-0.11 | 0.88-0.89 / 0.90-0.91 |
| 4K to 1080p, bicubic, colours kept | 1.10-1.11 / 0.21-0.22 | 0.33 / 0.89 |

On that GPU Pieria is faster than ffmpeg at 1080p and slower from 4K, where the shader's own
time (6 and 12 pictures a second) is the limit; it uses a quarter of ffmpeg's processor time or
less throughout.

## Two passes (2026-12-11)

The shader now filters across, into an intermediate buffer, then down
(docs/decisions/gpu-shaders.md). It was profiled on the ANV GPU (Mesa 26.3.1), whose machine
has 4 cores, changing one thing at a time, then checked and timed on the NVIDIA and AMD GPUs
above. Shader times come from a harness test (not in the repository) like `times_the_shader`:
timestamps around the shader, 3 pictures to warm up, then 30 noise pictures, 10 bits in and 8
out, bicubic, SDR white 203 cd/m2. The cases:

- A: 1080p PQ to 720p SDR;
- B: 4K PQ to 1080p SDR;
- C: 1080p PQ to SDR, same size;
- D: 4K to 1080p, colours kept;
- E: 1080p to 720p, colours kept.

### Where the first version's time went

Milliseconds a picture on the ANV GPU, each variant compiled with the pinned glslang (case A's
line was lost to the harness's output filter in this run; as merged it took 33.0 ms):

| First version | B | C | D | E |
|---|---|---|---|---|
| As merged | 159.5 | 36.5 | 82.3 | 16.4 |
| No reads (sample values made up from their coordinates) | 86.5 | 35.5 | 44.5 | 12.5 |
| No tone curve | 159.3 | 33.7 | 82.0 | 16.3 |
| Weights worked out at each tap, no arrays | 142.5 | 35.3 | 73.1 | 14.0 |
| None of the three | 82.3 | 32.4 | 43.2 | 11.7 |
| Workgroups of 32x2 rather than 8x8 | 138.0 | 36.4 | 71.5 | 14.3 |

Workgroups of 16x4, 4x4 and 16x8 were within 1 % of 8x8. With nothing read, no tone curve and
no arrays, each case took 0.25 to 0.30 ns a tap (a 2x2 block's taps: 640 in B, 208 in C, 320 in
D, 180 in E): the arithmetic of the taps themselves, in loops whose length is known only at run
time. Reads added about 0.22 ns a tap when shrinking 4K (B and D) and little at 1080p. So the
taps had to go, not the tone curve.

### Step by step

Milliseconds a picture on the ANV GPU; "alone" is one pass with the other's dispatch left out:

| Step | A | B | C | D | E |
|---|---|---|---|---|---|
| First version | 33.0 | 159.3 | 36.4 | 82.0 | 16.3 |
| Two passes, the first reading storage images | 8.2 | 28.2 | 11.7 | 17.1 | 4.2 |
| First pass alone | 3.5 | 16.0 | 4.0 | 11.5 | 2.8 |
| Second pass alone | 4.3 | 11.7 | 7.5 | 6.0 | 3.0 |
| First pass reading through gathers | 7.2 | 21.7 | 11.8 | 10.1 | 3.5 |
| First pass alone | 3.4 | 9.5 | 4.3 | 4.5 | 2.3 |
| Second pass: 4x4 luma samples an invocation, not 2x2 | 6.9 | 21.7 | 10.9 | 10.6 | 3.5 |
| Second pass alone | 4.0 | 10.1 | 6.5 | 6.5 | 3.0 |
| Second pass in workgroups of 16x1, not 4x4 | 6.5 | 19.4 | 10.3 | 6.8 | 2.9 |

What else was tried, one change at a time:

- First pass, rows an invocation: one row instead of four was slower (A 9.9 against 8.1 ms, C
  14.5 against 11.7); two or eight rows, and workgroups of 16 to 128 invocations, changed
  nothing by more than 0.3 ms.
- Tone curve: leaving it out took 0.7 ms off A, 1.1 off B and 2.2 off C (of C's 7.5 ms in
  the second pass), so it stays worked out per sample.
- Second pass, more reads in flight (its loops unrolled by 2, 4 or 8): D's second pass took
  6.6, 6.9 and 7.5 ms against 6.5.
- Smaller bands, to keep the intermediate in cache: the same down to 2 MiB (D 10.4 against
  10.7 ms), slower below as the barriers add up (B 34.4 ms at 1 MiB, 107 at 0.5 MiB).
- Second pass without its stores: D's second pass 5.5 ms against 6.5. First pass reading
  cached samples only, or not storing: 0.4 and 0.5 ms less for D.
- Second pass workgroup shapes, D's second pass: 4x4 invocations 6.5 ms, 8x2 3.9, 16x1 3.2,
  32x1 3.4. Reading one column only, so 16 invocations' reads fall in one or two cache lines,
  gave 3.8: what cost was where the reads fell, not how many there were (reading a third
  fewer rows, with 4x4 rather than 2x2 luma samples an invocation, changed little).

### Each GPU, before and after

Pictures a second of shader time. The NVIDIA GPU keeps workgroups of 4x4, as 16x1 took the
same time there (A to E: 6,434, 2,196, 3,804, 4,398 and 16,509 a second); the AMD GPU takes
16x1, which was faster in every case than 4x4 (A to E: 288, 97, 164, 258 and 970 a second).

| Work | ANV before | ANV after | NVIDIA before | NVIDIA after | AMD before | AMD after |
|---|---|---|---|---|---|---|
| A: 1080p PQ to 720p SDR | 30 | 154 | 499 | 6,447 | 64 | 336 |
| B: 4K PQ to 1080p SDR | 6.3 | 51 | 201 | 2,164 | 12 | 113 |
| C: 1080p PQ to SDR | 27 | 97 | 294 | 3,801 | 87 | 186 |
| D: 4K to 1080p | 12 | 148 | 660 | 4,293 | 24 | 284 |
| E: 1080p to 720p | 61 | 341 | 1,441 | 16,498 | 150 | 1,099 |

Every compute test passed on all three, with about as many tone-mapped samples more than one
code value off as before (at 1080p, 4K to 1080p and 640x360 to 720p: ANV 102, 254 and 32,
against 102, 254 and 31; NVIDIA 1, 6 and 16, as before; AMD 96, 233 and 79, against 96, 235
and 80; at most 7 code values off), and the AMD GPU passed them
again with workgroups of 16x1 forced, as did the ANV GPU with 4x4 forced. On the ANV GPU the
decoder's processing passed too (H.265 Main 10 tone-mapped and H.264 with a change of matrix,
every sample within one; and burn-in on the way out).

### Whole jobs on the ANV GPU's machine

`pieria gpu-decode` decoding through Vulkan Video (ANV's decode switch) and processing on the
GPU, against ffmpeg 9.1 decoding on the processor, with `zscale` and `tonemap` (hable) on the
processor or `libplacebo` (BT.2390) on the same GPU. Clips from `testsrc2`, HEVC Main 10: 1080p
PQ, 20 s (480 pictures); 4K PQ and 4K SDR, 10 s (240 pictures). Output 8-bit to `/dev/null`,
median of three runs, wall / processor time in seconds / peak memory in MiB:

| Job | Pieria before | Pieria after | ffmpeg `zscale` | ffmpeg `libplacebo` |
|---|---|---|---|---|
| 1080p PQ to 720p SDR | 17.60 / 0.68 / 19.6 | 4.78 / 0.64 / 22.0 | 8.26 / 27.49 / 199 | 10.99 / 10.95 / 236 |
| 4K PQ to 1080p SDR | 41.57 / 0.76 / 20.5 | 7.10 / 0.77 / 19.8 | 10.31 / 37.62 / 528 | 15.26 / 15.70 / 518 |
| 1080p PQ to SDR | 18.39 / 0.65 / 20.3 | 6.26 / 0.65 / 19.9 | 14.42 / 50.77 / 250 | 18.28 / 18.77 / 239 |
| 4K to 1080p | 22.31 / 1.45 / 20.8 | 4.14 / 1.49 / 20.8 | 4.93 / 18.62 / 446 | 11.53 / 18.90 / 520 |

The first run after a new build took 5.17 s and 39 MiB for the first job, as the driver
compiled the shaders into its cache. Inside the jobs the shader ran at 158, 51, 98 and 159
pictures a second (30, 6.1, 28 and 12 before). The rest is decoding, which takes turns with
processing on the GPU (each submission waits for the one before): decoding alone took 1.3 s for
the 1080p clip and 2.5 and 2.7 s for the 4K ones, so the 4K to 1080p job is about 2.6 s of
decoding and 1.5 s of shader. The intermediate buffer is GPU memory: 16.6 MB for 1080p PQ to
720p and 32 MiB at most; whether the driver counts it in the peaks above wasn't checked.


## Decoding beside processing (2026-12-11)

The decoders now process each picture on the compute queue under a second timeline semaphore,
after its copy out of the decoded picture, so the next pictures decode meanwhile
(docs/decisions/gpu-shaders.md). Measured on the ANV GPU's machine as the whole jobs above, on
new clips made the same way (`testsrc2`, HEVC Main 10 by x265's `fast` preset: 1080p PQ, 480
pictures; 4K PQ and 4K SDR, 240 pictures; PQ with a mastering display of 1,000 to
0.005 cd/m2 and `MaxCLL` 1,000), and a 4K Dolby Vision profile 5 stream of 60 pictures: a Main
10 base layer with an RPU after each access unit (luma in two polynomial pieces, chroma by
regression). Pieria before is the code before this change, after is with it; ffmpeg 9.1 as
before, decoding on the processor with `zscale` and `tonemap` (hable) or `libplacebo`
(BT.2390), and for profile 5 `libplacebo` with `apply_dolbyvision`, decoding through Vulkan
Video (or on the processor, in brackets). Output to `/dev/null`, median of three runs after a
run to warm the driver's shader cache, wall / processor time in seconds / peak memory in MiB:

| Job | Pieria before | Pieria after | ffmpeg `zscale` | ffmpeg `libplacebo` |
|---|---|---|---|---|
| 1080p PQ to 720p SDR | 4.73 / 0.76 / 19.7 | 4.20 / 0.88 / 19.9 | 8.13 / 28.57 / 198.9 | 10.20 / 11.35 / 237.4 |
| 4K PQ to 1080p SDR | 6.91 / 0.93 / 19.9 | 5.85 / 0.82 / 20.0 | 10.66 / 39.76 / 538.1 | 14.44 / 18.24 / 528.2 |
| 1080p PQ to SDR | 6.20 / 0.76 / 19.9 | 5.75 / 0.97 / 19.7 | 14.03 / 50.49 / 238.1 | 16.21 / 12.98 / 237.3 |
| 4K to 1080p | 3.73 / 0.94 / 19.7 | 3.08 / 0.93 / 20.1 | 5.00 / 18.35 / 451.9 | 11.18 / 19.48 / 527.7 |
| 4K, no processing | 2.33 / 0.74 / 18.7 | 2.33 / 0.74 / 18.6 | | |
| 4K profile 5 to HDR10 | 5.42 / 0.39 / 21.4 | 5.13 / 0.34 / 21.9 | | 4.56 / 1.79 / 255.9 (4.92 / 5.13 / 543.0) |

So the four jobs of the table above took 7 to 17 % less wall time, decoding alone took the same,
and profile 5 at 4K went from 11.1 to 11.7 pictures a second, still below ffmpeg's 13.2.

The jobs don't reach the longer of decoding and processing alone. Decoding the 4K SDR clip
alone took 2.33 s, and with processing 3.08 s: each picture's copy out of its slot stays in line
with the decodes (a decode may reference or overwrite the slot, and the copy changes the slot's
layout), and the next copy waits for the last picture's shader, as the pipeline has one set of
input planes. Where the shader takes longer than decoding (4K PQ to 1080p, profile 5), the job
is the shader's time plus those copies.

On the NVIDIA GPU, the same clips and jobs, Pieria alone (release builds, median of three runs
after one to warm up), wall seconds:

| Job | Before | After |
|---|---|---|
| 1080p PQ to 720p SDR | 0.49 | 0.40 |
| 4K PQ to 1080p SDR | 0.74 | 0.63 |
| 1080p PQ to SDR | 0.61 | 0.47 |
| 4K to 1080p | 0.70 | 0.61 |
| 4K, no processing | 0.99 | 0.99 |
| 4K profile 5 to HDR10 | 0.45 | 0.37 |

Processor time stayed between 0.17 and 0.26 s and peak memory the same (about 197 MiB at 1080p,
341 MiB at 4K) before and after. The shader's own time grew a little with decoding beside it
(4K PQ to 1080p: 0.107 to 0.114 s for 240 pictures).

Vulkan's validation layers, synchronization validation included, aren't installed on either
machine, so the decoders with processing on two timelines haven't been run under them.

## Where whole jobs spend their time (2026-12-14)

On the ANV GPU's machine again (Mesa ANV, Vulkan Video decoding through its switch), with
timestamps written around each step of a picture's processing on the copy queue (a test build:
the copy in, Dolby Vision profile 5's pass, the shader, the copy into the readback buffer), and
`gpu-decode` jobs on new clips made as above (`testsrc2`, HEVC Main 10 by x265's `fast` preset;
1080p PQ 480 pictures, 4K PQ and 4K SDR 240) plus a 4K profile 5 stream of 60 pictures whose
base layer is `testsrc2`'s RGB in IPT-PQ-c2. Milliseconds a picture of GPU time:

| Job | Copy in | Profile 5's pass | Shader | Copy out | Wall (s) | Decoding alone (s) |
|---|---|---|---|---|---|---|
| 1080p PQ to 720p SDR, burned in | 0.67 | | 6.69 | 1.24 | 4.37 | 1.17 |
| 4K PQ to 1080p SDR | 2.75 | | 20.13 | 0.50 | 5.81 | 2.26 |
| 1080p PQ to SDR | 0.69 | | 10.46 | 0.50 | 5.69 | 1.17 |
| 4K to 1080p | 2.84 | | 7.85 | 0.50 | 3.05 | 2.32 |
| 4K profile 5 to HDR10 | 2.81 | 58.3 | 12.26 | 7.81 | 5.08 | 0.67 |

Every step on the copy queue added up, times the pictures, comes within 6 % of the job's wall
time in all but the 4K SDR job: the copy queue is busy throughout, and decoding, on its own
queue, is hidden behind it. So the jobs are bound by what runs on the copy queue, and decoding
beside processing has nothing left to give them; only the 4K SDR job, where decoding alone takes
as long as processing, still waits on the two taking turns at the copy in.

## Pictures kept as they are (2026-12-14)

Profile 5 to HDR10 at the stream's size runs the shader on a plan that keeps every code value,
on samples the pass wrote with nothing below their codes (docs/decisions/gpu-shaders.md): 12.26
ms a 4K picture above for nothing. Skipping it and
copying the input planes out instead, the copy out took the same 7.8 ms, and the whole job,
median of five runs after one to warm up, wall / processor seconds / peak MiB:

| Job | Before | After | ffmpeg `libplacebo` |
|---|---|---|---|
| 4K profile 5 to HDR10, base layer in IPT-PQ-c2 | 5.09 / 0.30 / 22 | 4.36 / 0.29 / 21 | 4.70 / 1.38 / 252 |
| 4K profile 5 to HDR10, `testsrc2`'s codes as IPT | 17.23 / 0.34 / 22 | 16.46 / 0.33 / 21 | 4.71 / 1.38 / 255 |

The second stream's colours lie far outside BT.2020, so most of its time goes on profile 5's
double-float conversions (docs/observations/dolby-vision-profile-5.md). Every picture of both came
out byte for byte as before (1,492,992,000 bytes each). A 10-bit picture without profile 5's pass
still runs the shader, as it may hold bits below its codes that the shader clears and a copy
would keep: through the standalone processor a sample 0x0101 comes back 0x0100 from the shader
and would come back 0x0101 from a copy (`keeps_pictures_as_the_shader_writes_them`).
