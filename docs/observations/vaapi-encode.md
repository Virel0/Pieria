# Encoding through VA-API, as observed

`pieria gpu-encode --api vaapi` was run on 2026-12-10 on the low-power x86-64 machine (4 cores),
whose Intel Gen11 integrated GPU encodes through Intel's media driver (iHD) 26.3.5 with libva
2.24.0, the build made for x86-64 against glibc (it needs symbol versions up to GLIBC_2.35).
ffmpeg n9.1 ran there as a black box, to make the inputs, to encode the same inputs through its
own VA-API encoder (`h264_vaapi`) and to decode and check every output.

## What the driver offers

For H.264 High the driver lists only `VAEntrypointEncSliceLP`, the low-power encoder, and
answers its attributes with:

| Attribute | Answer |
|---|---|
| Rate control | constant QP only (`VA_RC_CQP`) |
| Packed headers | sequence, picture, slice, misc and raw |
| Reference frames | 3 in list 0, none in list 1 |
| Slices | 256 at most; equal rows, or a maximum slice size |
| Largest picture | 4096x4096 |
| Quality levels | 7 |

So CBR and VBR are refused on this GPU before a session is opened ("the driver doesn't offer cbr
rate control", exit status 4). ffmpeg's `h264_vaapi` refuses them too: with `-b:v` it stops
with "Driver does not support any RC mode compatible with selected options (supported modes:
CQP)", and with `-rc_mode CBR` or `-rc_mode ICQ` the same way. The rate-controlled paths are
therefore untested here.

## Headers

- With packed sequence, picture and slice headers configured, each IDR picture's coded buffer
  holds Pieria's SPS and PPS, byte for byte as handed over and with four-byte start codes, then
  the slice; P pictures hold the slice alone. ffmpeg's `trace_headers` reads the slice headers
  back with the values Pieria wrote.
- With no packed headers configured, the driver writes the slice headers itself and puts no
  parameter sets in the coded buffer at all, not even with the first picture. Pieria then writes
  the SPS and PPS from the parameters it gave the driver and puts them before each IDR picture;
  every slice header the driver wrote parses with them, with the `frame_num`, picture order
  count and `idr_pic_id` Pieria gave (`pieria-vaapi`'s GPU tests check both ways, 50 pictures
  in three segments each).
- A coded buffer came back as one segment every time, starting at bit 0.

## Inputs and checks

| Input | Made from | Size |
|---|---|---|
| `testsrc2` | `testsrc2=size=1920x1080:rate=30`, 300 pictures | 1080p, 30/s |
| `grain` | `mandelbrot=size=1920x1080:rate=30,gblur=sigma=2,noise=alls=12:allf=t+u:all_seed=1234`, 300 pictures | 1080p, 30/s |
| `sintel` | 240 pictures from 120 s into the Sintel film (Blender Foundation, CC BY 3.0), decoded to NV12 | 2048x872, 24/s |

Each was encoded at constant QP 22, 27, 32 and 37 with `--gop 60`, by Pieria and by
`ffmpeg -vaapi_device ... -vf format=nv12,hwupload -c:v h264_vaapi -rc_mode CQP -qp N -bf 0 -g 60
-profile:v high`, both reading the same raw NV12 file. ffmpeg's output uses the same tools as
Pieria's (High profile, CABAC, the 8x8 transform, one reference frame, the same QP for every
picture), with picture order count type 2 and an SEI with its first picture.

Every one of the 24 outputs:

- decodes in ffmpeg with no message at `-v error`, with as many pictures as the input (300 or
  240);
- has an IDR picture at every 60th picture from the first and nowhere else, each after an SPS
  and a PPS (a script walking the NAL units checked this);
- is the size given in the summary.

Sintel's 872 rows are coded as 880 and cropped back; the decoded pictures are 2048x872.

## Quality

Each output was decoded with ffmpeg to NV12 and scored against its input with `pieria ssim
--window 8x8` and with ffmpeg's `psnr` filter. Sizes are bytes; SSIM and PSNR are of the luma.

| Input | QP | Pieria bytes | ffmpeg bytes | Pieria SSIM | ffmpeg SSIM | Pieria PSNR | ffmpeg PSNR |
|---|---:|---:|---:|---:|---:|---:|---:|
| testsrc2 | 22 | 14,602,015 | 14,604,375 | 0.99767 | 0.99767 | 49.70 | 49.69 |
| testsrc2 | 27 | 9,510,793 | 9,513,902 | 0.99487 | 0.99486 | 45.46 | 45.46 |
| testsrc2 | 32 | 5,264,997 | 5,269,065 | 0.98798 | 0.98795 | 40.82 | 40.83 |
| testsrc2 | 37 | 2,842,595 | 2,851,420 | 0.97897 | 0.97880 | 38.28 | 38.27 |
| grain | 22 | 9,344,457 | 9,015,030 | 0.93956 | 0.93952 | 41.40 | 41.39 |
| grain | 27 | 3,534,642 | 3,417,047 | 0.93767 | 0.93766 | 40.82 | 40.82 |
| grain | 32 | 1,810,107 | 1,764,802 | 0.93183 | 0.93181 | 39.70 | 39.69 |
| grain | 37 | 1,229,871 | 1,211,619 | 0.92298 | 0.92291 | 38.16 | 38.15 |
| sintel | 22 | 3,474,997 | 3,465,435 | 0.98897 | 0.98894 | 47.53 | 47.51 |
| sintel | 27 | 1,878,724 | 1,877,431 | 0.98218 | 0.98212 | 44.85 | 44.83 |
| sintel | 32 | 1,042,921 | 1,057,120 | 0.97027 | 0.97005 | 41.81 | 41.77 |
| sintel | 37 | 642,699 | 659,314 | 0.95495 | 0.95435 | 39.27 | 39.21 |

BD-rate on SSIM of the luma (`bench/bd_rate.py`, ffmpeg as the anchor): `testsrc2` -0.3 %,
`sintel` -1.4 %, `grain` +2.2 %. The same driver encodes both, so the two are close; on `grain`
ffmpeg's P pictures come out about 3 % smaller at the same QP and the same SSIM. Its headers
differ from Pieria's only in fields that don't change how pictures are coded (picture order
count type, `nal_ref_idc` 1 with a memory management operation on P pictures, VUI fields), and
neither the quality level (the default, 1 and 4 gave the same bytes from either) nor sending the frame
rate with constant QP closed the gap, so where it comes from is still open.

## Speed and memory

The median of three runs after a warm-up, from `/usr/bin/time`: wall time of the whole command
(reading the raw file from a warm cache, uploading, encoding, writing), processor time (user
and system) and peak resident memory. 300 pictures at 1080p:

| Input | QP | Pieria s | Pieria pictures/s | Pieria CPU s | Pieria peak MiB | ffmpeg s | ffmpeg pictures/s | ffmpeg CPU s | ffmpeg peak MiB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| testsrc2 | 22 | 1.22 | 246 | 1.07 | 35.9 | 1.36 | 221 | 1.61 | 94.3 |
| testsrc2 | 27 | 1.20 | 250 | 1.06 | 36.1 | 1.33 | 226 | 1.61 | 94.9 |
| testsrc2 | 32 | 1.19 | 252 | 1.05 | 36.1 | 1.32 | 227 | 1.60 | 94.4 |
| testsrc2 | 37 | 1.18 | 254 | 1.04 | 36.2 | 1.31 | 229 | 1.59 | 94.2 |
| grain | 22 | 1.14 | 263 | 1.05 | 36.1 | 1.30 | 231 | 1.62 | 94.4 |
| grain | 27 | 1.24 | 242 | 1.06 | 36.6 | 1.29 | 233 | 1.60 | 94.1 |
| grain | 32 | 1.14 | 263 | 1.04 | 36.6 | 1.27 | 236 | 1.59 | 91.0 |
| grain | 37 | 1.14 | 263 | 1.01 | 36.1 | 1.27 | 236 | 1.60 | 93.7 |

Sintel's 240 pictures at 2048x872 took 0.78 to 0.79 s through Pieria (about 305 pictures/s,
0.72 to 0.74 s of processor time, 35 to 36 MiB) and 0.89 to 0.91 s through ffmpeg (about 266
pictures/s, 1.14 to 1.16 s, 98 to 101 MiB).

Pieria keeps four pictures in flight and copies each one into a surface through an image
derived from it, which the driver allowed here every time.

## H.265 on the same GPU

The driver lists H.265 Main and Main 10 with `VAEntrypointEncSliceLP` only, every packed
header, three references in each list, up to 70 slices and 8192x8192 pictures, 8- and 10-bit
4:2:0 and 4:4:4, and no answer for `VAConfigAttribEncHEVCBlockSizes`.

### Without the HuC firmware

With the kernel's i915 driver started without the `i915.enable_guc` setting, the HuC firmware
isn't loaded, the driver offers constant QP only, and H.265 doesn't encode: `vaEndPicture`
fails with `VA_STATUS_ERROR_ENCODING_ERROR`, for Main and Main 10 alike, and ffmpeg's
`hevc_vaapi` fails the same way ("Failed to map output buffers: 24 (internal encoding
error)").

### With the HuC firmware

With `i915.enable_guc=2` on the kernel command line, the kernel log says the HuC firmware is
"authenticated for all workloads", and the driver's answers change:

- Rate control: CBR, VBR, VCM, constant QP and ICQ for H.265 (`0x9e`), and CBR, VBR,
  constant QP, ICQ and QVBR for H.264 (`0x496`).
- `VAConfigAttribPredictionDirection` for H.265 is `0x5`: `VA_PREDICTION_DIRECTION_PREVIOUS`
  and `VA_PREDICTION_DIRECTION_BI_NOT_EMPTY`, read through `vaGetConfigAttributes` itself.
  `vainfo -a` prints only `VA_PREDICTION_DIRECTION_PREVIOUS` for the same value. For H.264 the
  driver gives no answer.

`hevc_vaapi` then encodes. Sending P slices, as Pieria did before, the IDR picture is accepted
and the first P picture's `vaEndPicture` fails with `VA_STATUS_ERROR_ENCODING_ERROR`. A libva
trace (`LIBVA_TRACE`) of `hevc_vaapi`'s calls on the same input shows its inter pictures sent as
B slices (`slice_type` 0) with list 1 holding the same picture as list 0, and that picture
flagged `VA_PICTURE_HEVC_RPS_ST_CURR_BEFORE` (`0x10`) in the reference frames and both lists.
Pieria now sends low-delay B pictures where the driver answers
`VA_PREDICTION_DIRECTION_BI_NOT_EMPTY` (`docs/decisions/gpu-vaapi-encode.md`), and with them
the driver encodes every picture.

### Inputs and checks

The three inputs of the H.264 comparison, as NV12 for Main and as P010 (each sample shifted up
two bits) for Main 10, each at constant QP 22, 27, 32 and 37 with `--gop 60`: by Pieria, and by
`ffmpeg -vaapi_device ... -vf format=nv12,hwupload -c:v hevc_vaapi -rc_mode CQP -qp N -bf 0
-g 60 -profile:v main` (`format=p010` and `-profile:v main10` for Main 10), both reading the
same raw file.

- All 48 outputs decode in ffmpeg with no message at `-v error`, with as many pictures as the
  input.
- Each of Pieria's 24 has an IDR picture (`IDR_W_RADL`) after a VPS, SPS and PPS at every 60th
  picture from the first, and `TRAIL_R` pictures elsewhere.
- `pieria-vaapi`'s GPU tests encode 50 pictures in three segments in Main and in Main 10, parse
  every header back (B slices, one reference in each list) and decode every segment through
  Pieria's own VA-API decoder, with every picture out, in order, close to its source.

### Quality

Luma SSIM from `pieria ssim --window 8x8` of each output decoded by ffmpeg, against its input.

| Profile | Input | QP | Pieria bytes | ffmpeg bytes | Pieria SSIM | ffmpeg SSIM |
|---|---|---:|---:|---:|---:|---:|
| Main | testsrc2 | 22 | 15,599,712 | 15,058,059 | 0.99869 | 0.99877 |
| Main | testsrc2 | 27 | 11,177,176 | 10,982,712 | 0.99715 | 0.99730 |
| Main | testsrc2 | 32 | 6,096,543 | 6,177,700 | 0.99047 | 0.99068 |
| Main | testsrc2 | 37 | 2,917,652 | 2,972,642 | 0.98041 | 0.98065 |
| Main | grain | 22 | 10,144,296 | 10,174,114 | 0.94316 | 0.94316 |
| Main | grain | 27 | 3,352,200 | 3,356,150 | 0.93986 | 0.93986 |
| Main | grain | 32 | 1,262,019 | 1,264,333 | 0.93401 | 0.93401 |
| Main | grain | 37 | 646,775 | 645,921 | 0.92467 | 0.92468 |
| Main | sintel | 22 | 3,189,137 | 3,205,858 | 0.98896 | 0.98898 |
| Main | sintel | 27 | 1,438,947 | 1,445,582 | 0.98168 | 0.98171 |
| Main | sintel | 32 | 663,556 | 665,744 | 0.96932 | 0.96940 |
| Main | sintel | 37 | 362,565 | 362,382 | 0.95371 | 0.95364 |
| Main 10 | testsrc2 | 22 | 15,628,720 | 15,083,221 | 0.99874 | 0.99883 |
| Main 10 | testsrc2 | 27 | 11,182,647 | 11,012,630 | 0.99720 | 0.99735 |
| Main 10 | testsrc2 | 32 | 6,123,851 | 6,206,227 | 0.99036 | 0.99064 |
| Main 10 | testsrc2 | 37 | 2,952,245 | 3,012,172 | 0.97978 | 0.97992 |
| Main 10 | grain | 22 | 9,667,501 | 9,709,085 | 0.94475 | 0.94475 |
| Main 10 | grain | 27 | 3,272,794 | 3,274,638 | 0.94151 | 0.94151 |
| Main 10 | grain | 32 | 1,245,234 | 1,244,091 | 0.93593 | 0.93593 |
| Main 10 | grain | 37 | 638,102 | 640,537 | 0.92669 | 0.92669 |
| Main 10 | sintel | 22 | 2,906,164 | 2,921,401 | 0.99102 | 0.99103 |
| Main 10 | sintel | 27 | 1,348,563 | 1,354,164 | 0.98372 | 0.98372 |
| Main 10 | sintel | 32 | 635,593 | 637,022 | 0.97160 | 0.97170 |
| Main 10 | sintel | 37 | 347,598 | 347,501 | 0.95624 | 0.95621 |

BD-rate on luma SSIM (`bench/bd_rate.py`, ffmpeg as the anchor):

| Profile | testsrc2 | grain | sintel |
|---|---:|---:|---:|
| Main | +2.3 % | -0.0 % | -0.1 % |
| Main 10 | +2.3 % | -0.1 % | -0.1 % |

On `testsrc2` ffmpeg's output is up to 3.5 % smaller at the same QP. In the traces, ffmpeg's
picture parameters turn transform skip on and CU QP deltas off, where Pieria's are the other way
round; whether that is the gap on this synthetic picture wasn't checked.

### Speed and memory

Measured as for H.264: the median of three runs after a warm-up, the range over the four QPs.

| Profile | Input | Pieria s | Pieria pictures/s | Pieria CPU s | Pieria peak MiB | ffmpeg s | ffmpeg pictures/s | ffmpeg CPU s | ffmpeg peak MiB |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Main | testsrc2 | 1.14 to 1.22 | 246 to 263 | 1.08 to 1.09 | 71 | 1.16 to 1.24 | 242 to 259 | 1.75 to 1.79 | 122 |
| Main | grain | 1.11 to 1.13 | 265 to 270 | 1.06 to 1.08 | 71 | 1.15 to 1.17 | 256 to 261 | 1.74 to 1.78 | 122 to 125 |
| Main | sintel | 0.81 to 0.84 | 286 to 296 | 0.78 to 0.81 | 65 | 0.84 to 0.85 | 282 to 286 | 1.24 to 1.26 | 113 |
| Main 10 | testsrc2 | 2.06 to 2.08 | 144 to 146 | 1.99 to 2.00 | 77 | 2.07 to 2.09 | 144 to 145 | 3.12 to 3.15 | 149 to 155 |
| Main 10 | grain | 3.10 to 3.18 | 94 to 97 | 2.43 to 2.47 | 77 | 2.84 to 2.90 | 103 to 106 | 3.98 to 4.04 | 160 to 166 |
| Main 10 | sintel | 1.47 to 1.48 | 162 to 163 | 1.42 to 1.43 | 70 | 1.49 to 1.50 | 160 to 161 | 2.22 | 142 to 143 |

Pieria uses 36 to 39 % less processor time than ffmpeg and 47 to 58 % of its peak memory. Main is as fast
or faster than ffmpeg everywhere but `testsrc2` at QP 32 and 37 (1.19 and 1.22 s against 1.16
s). Main 10 matches ffmpeg on `testsrc2` and `sintel`, and is 9 % slower on `grain` (3.10 to
3.18 s against 2.84 to 2.90 s); its 1.9 GB raw input is the largest read, which wasn't
separated from encoding time.

### Rate control

Pieria refuses H.265 CBR and VBR before opening a session (exit status 4), as the decision says,
though this driver now offers them and `hevc_vaapi` encodes with them. H.264 CBR and VBR now run
here too; at 4 Mb/s (VBR peaking at 8):

| Mode | Input | Pieria kbit/s | Pieria SSIM | ffmpeg kbit/s | ffmpeg SSIM |
|---|---|---:|---:|---:|---:|
| CBR | testsrc2 | 4,032 | 0.98555 | 4,051 | 0.98570 |
| CBR | sintel | 4,009 | 0.99140 | 4,041 | 0.99143 |
| VBR | testsrc2 | 4,047 | 0.98545 | 3,983 | 0.98514 |
| VBR | sintel | 4,094 | 0.99141 | 4,089 | 0.99137 |

All eight decode in ffmpeg with no message, with every picture.

### Not seen yet

H.265 P slices on any GPU (this driver wants B slices), and anything on AMD.
