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

The driver lists H.265 Main and Main 10 with `VAEntrypointEncSliceLP` only, constant QP only,
every packed header, three references in each list (`VA_PREDICTION_DIRECTION_PREVIOUS`), up to
70 slices and 8192x8192 pictures, 8- and 10-bit 4:2:0 and 4:4:4, and no answer for
`VAConfigAttribEncHEVCFeatures` or `VAConfigAttribEncHEVCBlockSizes`.

It doesn't encode, though: the first picture's `vaEndPicture` fails with
`VA_STATUS_ERROR_ENCODING_ERROR`, for Main from NV12 and Main 10 from P010 alike, at 640x360
and 320x180. ffmpeg's `hevc_vaapi` fails the same way on this machine ("Failed to map output
buffers: 24 (internal encoding error)"), at 640x360 and 1080p, Main and Main 10, with or
without `-low_power 1`. So the driver lists an encoder it can't run here. A likely cause,
not confirmed: the low-power HEVC encoder relying on the GPU's HuC firmware, which the
kernel's i915 driver loads on these chips only with the `i915.enable_guc` boot setting. The
boot line here doesn't set it, and the module's parameters can't be read without root. Pieria
stopped cleanly with exit status 5 each time, and H.264 encoded as before right after.

So Pieria's H.265 is checked here only up to the driver: its VPS, SPS, PPS and slice headers
parse back with `pieria-headers` with the values written, and the parameter structures match
the headers compiled with a C compiler. Encoding H.265 on a GPU, and P slices on drivers that
answer `VA_PREDICTION_DIRECTION_PREVIOUS`, are still to be seen on another GPU.
