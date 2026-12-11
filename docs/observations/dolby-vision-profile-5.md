# Dolby Vision profile 5, as published and as observed

`pieria-dolby-vision` turns profile 5 into HDR10 (`docs/decisions/dolby-vision-profile-5.md`).
ETSI GS CCM 001 V1.1.1 gives the composer exactly, and its clause 6.2.2 names the display
management matrices, but three things the conversion needs are left open: the fixed-point scale
of `YCCtoRGB_offset`, how a composed code is normalised before the matrix, and which LMS the
`RGBtoLMS` matrix maps from and to in an IPT picture. They were observed as written here. No
profile 5 file was available, and no other program's code was read.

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

## Chosen, not observed

- `signal_color_space` must be 2. CCM 6.2.2's table 6 gives 0 for Y'CbCr and 2 for intensity
  and chroma; IPT-PQ-c2 isn't Y'CbCr. No profile 5 RPU has been seen.

- A sample at or above the last pivot takes the last piece (CCM's pseudo-code points one past
  it).
- CCM's luma downsampling filter is read with its first index across: [1 2 1] across two rows,
  which puts the result where chroma sits in H.273's `chroma_sample_loc_type` 0. Uniform blocks
  don't test the filter.
- Colours outside BT.2020 are clipped per component in linear light.

## Still open

A real profile 5 stream should show an `RGBtoLMS` matrix that undoes cross-talk (near the
identity, its diagonal above 16,384) and P and T offsets of 2^27. Neither has been seen in a
real stream yet.
