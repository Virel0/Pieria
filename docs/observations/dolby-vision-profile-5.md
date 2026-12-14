# Dolby Vision profile 5, as published and as observed

`pieria-dolby-vision` turns profile 5 into HDR10 (`docs/decisions/dolby-vision-profile-5.md`).
ETSI GS CCM 001 V1.1.1 gives the composer exactly, and its clause 6.2.2 names the display
management matrices, but three things the conversion needs are left open: the fixed-point scale
of `YCCtoRGB_offset`, how a composed code is normalised before the matrix, and which LMS the
`RGBtoLMS` matrix maps from and to in an IPT picture. They were observed as written here, first
with synthetic streams, then confirmed on a public profile 5 test stream. No other program's
code was read.

## Material

**Profile 8.1 RPUs.** The integers `docs/observations/dolby-vision-rpu.md` records from a public
profile 8.1 test video, the same in all 1,797 of its RPUs.

**Synthetic profile 5 streams.** A 256 × 128 10-bit 4:2:0 picture of eight uniform 64 × 64
blocks, coded twice by ffmpeg 9.0.2's libx265 in lossless mode (decoded back bit for bit), with
one profile 5 RPU after each picture's slice, written by Pieria's RPU writer: a 10-bit full-range
base layer, a 12-bit HDR signal, 23 fractional bits, the residual off, `signal_color_space` 2.
ffprobe 9.0.2 read every RPU and printed the fields as written. Eight streams, two sets of
blocks:

| Stream | Mapping | `YCCtoRGB` | Offsets (P, T) | `RGBtoLMS` |
|---|---|---|---|---|
| `ipt28`, `iptpos` | identity | an opponent matrix with I's column all 1 | 2^27 | A, below |
| `ipt30` | identity | the same | 2^29 | A |
| `shaped` | two polynomial pieces for I; second- and first-order regression for P and T | the same | 2^27 | A |
| `lmsonly` | identity | identity | 2^27 | A |
| `plain28`, `plainpos` | identity | identity | 2^27 | identity |
| `plain30` | identity | identity | 2^29 | identity |

A is profile 8.1's `RGBtoLMS` matrix times US 9,936,199 B2's cross-talk matrix with c = 0.02,
rounded: 6986, 8677, 720, 2692, 12117, 1575, 198, 829, 15357.

**Black box.** ffmpeg n9.1's `libplacebo` filter on a Linux machine's GPU through Vulkan, with
`apply_dolbyvision=1`, BT.2020 PQ narrow-range 10-bit output, dithering off, peak detection off,
and `clip` for tone and gamut mapping. Its pictures were compared with Pieria's CPU reference
sample by sample inside each block (8 luma or 4 chroma samples in from every edge, so neither
side's resampling filter reaches across a block edge): 18,432 luma and 2 × 4,608 chroma samples
per stream.

## Seen

| Stream | Largest difference, Y / Cb / Cr | Samples more than 1 apart |
|---|---|---|
| `ipt28`, `iptpos`, `ipt30`, `shaped`, `lmsonly` | 1 / 1 / 1 in each | 0 of 27,648 in each |
| `plain28` | 65 / 36 / 45 | 13,824 |
| `plain30` | 65 / 36 / 45 | 6,912 |
| `plainpos` | 13 / 8 / 9 | 10,368 |

Every block of the three `plain` streams has a colour outside BT.2020 (a linear component below
0, down to −0.53); there Pieria clips each component at 0 and libplacebo's `clip` mode ends
elsewhere. Every block of the other five is inside, and they agree.

## What that settles

**The offsets are fractions of the signal's codes at 2^28.** Profile 8.1's offsets, 16,777,216
and 134,217,728, are 1/16 and 1/2 at 2^28: BT.2020's narrow-range black and chroma middle. At
2^30, which CCM's defaults for its HDMI-carried form (2^26 and 2^29) would suggest, they would be
1/64 and 1/8, which mean nothing for Y'CbCr. With them read as fractions of 4,096 codes, a 12-bit
black (256) and grey (chroma 2,048) come out of profile 8.1's matrix as exactly 0 and neutral.
`ipt28` and `ipt30` both agree with the black box read this way, and ffprobe prints the offsets
over 268,435,456 (2^28).

**A composed code is taken over `2^b - 1`.** Profile 8.1's `YCCtoRGB` integers are BT.2020's
narrow-range matrix for 12-bit codes over 4,095, at 2^13, rounded: worked out, 9,573.7, 13,802.3,
−1,540.2, −5,347.9 and 17,609.9 against the observed 9,574, 13,802, −1,540, −5,348 and 17,610.
Over 4,096, three of the five would round differently (9,576, 13,806, 17,614).

**`RGBtoLMS` maps the picture's own linear values to LMS, and BT.2020's LMS matrix follows.** CCM
6.2.2 says the matrix converts "the linear trichromatic colour representation (RGB, LMS) of the
HDR output picture to the linear LMS colour representation": for an IPT picture the linear
values after the EOTF are already LMS (with cross-talk), so the matrix is LMS to LMS, and linear
RGB needs BT.2020's own RGB to LMS matrix undone after it. Profile 8.1 RPUs, whose pictures are
RGB, carry that matrix: within 0.77 of each integer, it is BT.2020's RGB to XYZ followed by the
Hunt-Pointer-Estevez XYZ to LMS matrix, without cross-talk. Read this way, all five streams with
matrix A agree with the black box within one code. Read as BT.2020 RGB to LMS and simply
inverted, `ipt28`'s block centres were up to 226 codes away (Cr 269 against 495).

**The composer.** `shaped` exercises polynomial pieces either side of a pivot and both orders of
regression, inside uniform blocks; it agrees within one code.

**What a PQ 4:2:0 stream's RPUs say of it.** ffprobe 9.0.2 over all 1,797 RPUs of the profile
8.1 video (PQ, 4:2:0, chroma at H.273's location 0): `signal_eotf` 65535,
`mapping_chroma_format_idc` 0 and `chroma_resampling_explicit_filter_flag` 0 in every one.
Pieria takes only those values.

## A real profile 5 stream

**File:** a public profile 5 test stream (HEVC 4K, level 9), 5,930 pictures. It isn't in the
repository, and no frame or RPU of it is.

**Its RPUs,** read with `pieria_headers`' reader, one per picture, all 5,930 the same in
these fields:

| Field | Value |
|---|---|
| base layer, HDR signal | 10 bits full range, 12 bits; 23 fractional bits, fixed point |
| `chroma_resampling_explicit_filter_flag`, `disable_residual_flag` | 0, 1 |
| `mapping_chroma_format_idc`, `mapping_color_space` | 0, 0 |
| `signal_eotf`, `signal_color_space`, `signal_bit_depth` | 65535, 2, 12 |
| `YCCtoRGB_coef0`–`8` | 8192, 799, 1681, 8192, −933, 1091, 8192, 267, −5545 |
| `YCCtoRGB_offset0`–`2` | 0, 134,217,728 (2^27), 134,217,728 |
| `RGBtoLMS_coef0`–`8` | 17081, −349, −349, −349, 17081, −349, −349, −349, 17081 |
| `source_min_PQ`, `source_max_PQ` | 7, 3079 |
| luma's mapping | 5,232 RPUs with 8 second-order pieces, 640 with 7, 58 with one first-order piece |
| P's and T's mapping | one first-order polynomial each; no regression in this stream |

Pieria takes all 5,930. Each value it requires (`signal_eotf` 65535, `signal_color_space` 2,
4:2:0, no explicit filter) is what this stream sends. P's and T's offsets are half of 2^28, as
read at 2^28. `RGBtoLMS` is US 9,936,199 B2's cross-talk with c = 0.02 undone, at 2^14: the
diagonal (1 − c) / (1 − 3c) = 1.0426 is 17,081.5, and the rest −c / (1 − 3c) is −348.6. So it
maps LMS with cross-talk to LMS, as read above, and is not an RGB to LMS matrix.

**Its H.265 VUI** (ffprobe 9.0.2): full range, primaries, transfer and matrix all unspecified
(2), chroma at location 0. The base layer's own description says nothing of PQ or BT.2020, so
`gpu-decode` bases its processing (range, siting, `--tonemap`'s transfer, `--matrix`'s source and
burn-in's HDR placement) on what the pass puts out, narrow-range BT.2020 PQ, not on the VUI.

**Against the black box.** 20 pictures spread through the stream (every 290th from the 150th,
in display order): the base layer decoded by ffmpeg 9.0.2 and converted by Pieria's CPU
reference, each with its own RPU, against ffmpeg n9.1's `libplacebo` filter as above, with
dithering, peak detection and tone mapping off, compared sample by sample:

| Plane | Mean difference | 99th percentile | 99.9th percentile | Largest | Samples more than 1 apart |
|---|---|---|---|---|---|
| Y | 0.39 | 1 | 3 | 128 | 0.61 % |
| Cb | 0.44 | 3 | 11 | 118 | 2.95 % |
| Cr | 0.60 | 2 | 5 | 136 | 2.14 % |

Per picture, the mean is under 1.5 codes in every plane, and the largest difference ranges from
10 to 136. Of the 85,700 chroma samples more than 8 apart (0.21 % of them), 86 % sit where
the luma has an edge (a step of more than 16 codes to the next sample across or down), and
most of the rest are saturated and dark. So the differences are in how chroma is resampled
around edges: Pieria interpolates P and T bilinearly and averages I with CCM's filter, and
the black box resamples its own way. Flat areas agree within a code or two.

## Speed of the GPU pass (2026-12-14)

Measured on a low-power integrated GPU (Mesa ANV, Vulkan Video decoding through its switch) on
a 4-core machine, `pieria gpu-decode --dolby-vision 5` on two synthetic 4K streams of 60
pictures each: `testsrc2`, H.265 Main 10 full range by x265's `fast` preset, an RPU after each
access unit (luma in two second-order polynomial pieces, P and T by first-order regression, the
display management matrices of the real stream above). They differ in their base layer:

- A: `testsrc2`'s Y'CbCr codes taken as IPT as they are, so most colours lie far outside
  BT.2020: about 1.64 million of a picture's 10.4 million conversions are steep (linear RGB
  terms cancelling to under 1 % of their size), so take the double-float path.
- B: `testsrc2`'s RGB turned into IPT-PQ-c2 through the inverse of those matrices, with SDR
  white at 406 cd/m2: colours a real master could hold. 132 conversions of its last picture
  are steep.

GPU time a picture between timestamps around the pass (copy in and shader excluded):

| Stream | As merged | Steep conversions queued | 32-bit floats only (wrong output, for scale) |
|---|---|---|---|
| A | 260 ms | 252 ms | 49 ms |
| B | 58.3 ms | 52.6 ms | 49 ms |

So on B, 132 scattered steep conversions cost about 6 ms a picture where they ran in place, as
each held its group of invocations; queued, they cost almost nothing. On A the double-float
arithmetic itself is the cost: a test build with room for all 1.64 million in the queue (each
queued as its sample alone, its inputs read again) took 283 ms, more than in place, so the queue holds one conversion in sixteen and the rest
run in place as before. Whole jobs, median of five runs after one to warm up, wall / processor
seconds / peak MiB, against ffmpeg n9.1's `libplacebo` (`apply_dolbyvision`, Vulkan decoding)
as a black box:

| Stream | Pieria as merged | Pieria, steep conversions queued | ffmpeg |
|---|---|---|---|
| A | 17.23 / 0.34 / 22 | 16.73 / 0.35 / 22 | 4.71 / 1.38 / 255 |
| B | 5.09 / 0.30 / 22 | 4.77 / 0.31 / 21 | 4.70 / 1.38 / 252 |

Both streams' output is byte for byte what the pass wrote before (1,492,992,000 bytes each).
Stream A stays far slower than ffmpeg: a steep conversion costs about 27 times a 32-bit one
(some 211 ms for 1.64 million against 49 ms for 10.4 million), and making it cheaper would
change the codes written.

## Chosen, not observed

- A sample at or above the last pivot takes the last piece (CCM's pseudo-code points one past
  it).
- CCM's luma downsampling filter is read with its first index across: [1 2 1] across two rows,
  which puts the result where chroma sits in H.273's `chroma_sample_loc_type` 0. Uniform blocks
  don't test the filter.
- Colours outside BT.2020 are clipped per component in linear light.
