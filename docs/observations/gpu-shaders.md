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

## Speed

GPU time between timestamps around the dispatch, 30 noise pictures, in pictures a second, on
the ANV GPU (a low-power part), the NVIDIA GPU and the AMD integrated GPU:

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
