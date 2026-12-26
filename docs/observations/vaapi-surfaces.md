# Sharing and processing surfaces through VA-API, as observed

What a driver did when `pieria transcode` handed decoded surfaces to the encoder, on 2026-12-25: the
low-power x86-64 machine of `vaapi-encode.md`, whose integrated GPU decodes, processes and encodes
through the iHD driver 26.3.5 with libva 2.24.1. ffmpeg n9.1 ran there as a black box. The sources
are encodes of openly licensed films and generated pictures. Everything is encoded to H.264 at QP
23 unless said, and quality is measured by ffmpeg's `psnr` and `ssim` filters against the source,
picture by picture.

## Waiting while another thread submits

With the decoder and the encoder on two threads of one display, `vaSyncSurface` on a surface
failed now and then with `VA_STATUS_ERROR_OPERATION_FAILED` or `VA_STATUS_ERROR_DECODING_ERROR`:
in up to 8 of 10 runs of 60 s, scaled from 10 bits or to 360 rows. libva's trace shows the same
order each time: the encoding thread has called `vaBeginPicture` on the surface and not yet
`vaEndPicture` when the decoding thread waits for it. Nothing in libva's documentation forbids it.
A surface is now claimed for either (`gpu-vaapi.md`); after that none of 15 runs of each of six
such jobs failed (seven with an unscaled one of 360 rows), and each job's runs gave the same bytes.

That those two calls crossing is what makes the wait fail was not established. The build it was seen in
also destroyed contexts whose jobs weren't over (below), and the decoding thread stopped waiting for
lent pictures in the change that added the claim. With only the claim taken out of that change, none
of 52 jobs failed.

**Three GPU hangs.** Later the same day an experimental build hung the GPU three times within two
seconds. It could switch off the claim, and have a second thread wait for lent pictures again. In the
batch that ran at the time, 1920x1080 in 10 bits was scaled to 720 rows, ten times each way:

| Claim | Second thread waits | Runs that failed |
|---|---|---:|
| off | yes | 10 of 10 |
| on | yes | 0 of 10 |
| off | no | 0 of 10 |
| on | no | 0 of 10 |

The failures were `vaRenderPicture` answering `VA_STATUS_ERROR_INVALID_BUFFER` and `vaSyncSurface`
answering `VA_STATUS_ERROR_OPERATION_FAILED`. For each hang the kernel log had `Resetting vcs0 for
preemption time out`, `context reset due to GPU hang` and `GPU HANG: ecode 11:4:a8ffff7d`. The GPU
recovered by itself, and files made before and after had the same bytes.

By their times the hangs belong to the first row. The likely reading is that without the claim a
wait took a job's buffers for finished and destroyed them before the job was submitted, which fits
`INVALID_BUFFER`. That is a reading of the code and the times, not proven, and it wasn't tried again.

## Two waits at once for one context

With the claim in place, waits still failed, rarely: in 5 of some 4,100 runs of 24 s scaled to 360
rows, 3 of them among 1,900 with both threads kept on one processor core. In four, `vaSyncSurface`
answered `VA_STATUS_ERROR_OPERATION_FAILED` for a processed picture, within 5 microseconds in the two
that were timed. In two of the four `VA_STATUS_ERROR_DECODING_ERROR` followed for a decoded one, and
stayed. The fifth ended with that second answer; its first wasn't noted.

A test build noted the calls of both threads. In the one failure it caught, the encoding thread asked
about one processed picture while the decoding thread was still inside `vaSyncSurface` for a later
picture of the same processing context. Eight asks in 10 microseconds failed. Asked again 2 ms
later, after the other wait had returned, the driver answered success. Nobody was submitting
anything. In another run that failed so, a build that went on regardless wrote the same bytes as
every good run, so the pictures were whole, the one with the lasting answer too.

libva's threading guide says that one context used from several threads "may generate unexpected
results", and leaves the order to the program. With one thread at a time waiting for a context's jobs,
none of 3,000 runs on one processor core failed. That the crossing waits are the cause is likely from
this, not proven. They may also be behind the failures of the early build above.

That alone cost 5 to 7 % of a scaled job's time: the encoder stood behind the decoder's wait for the
picture made last. The decoder now waits for the oldest first. 60 s of 1920x1080 H.265, best of
three runs, wall time:

| Rows | Waits cross | One at a time | The oldest first | ffmpeg |
|---:|---:|---:|---:|---:|
| 720 | 4.90 s | 5.13 s | 4.93 s | 5.12 s |
| 360 | 3.29 s | 3.50 s | 3.31 s | 3.48 s |

## Contexts and surfaces with jobs left

A stream whose pictures changed only in range or chroma siting made `pieria transcode` open another
video processing session. The old one's context was destroyed while pictures it had made were still
lent. On 20 s of 1280x720 that changed so, scaled to 720 or 360 rows, 31 of 36 runs failed:
`vaSyncSurface` answered `VA_STATUS_ERROR_INVALID_CONTEXT`, or the driver crashed. With every job's
context, buffers and surfaces kept until it is over, none of 192 runs did.

A build that kept them, but still called `vaSyncSurface` on a picture whose job had been waited for
and whose context was gone, crashed in the driver in a test. Asked once for each job, it didn't.

## What lies below the picture

H.264 is encoded in whole macroblocks, so the encoder reads rows, and columns, past a height or
width that isn't a multiple of 16. In a lent surface these hold what the decoder wrote, or nothing:
H.265 at 1080 rows is coded as 1080, and the last 8 rows the encoder reads were never written.

| Source | Coded | Encoder reads | Output against the copying path's |
|---|---|---|---|
| 1280x720 H.264 | 1280x720 | 1280x720 | the same bytes |
| 1920x1080 H.265 | 1920x1080 | 1920x1088 | the same bytes, once padded |
| 640x360 H.265 | 640x360 | 640x368 | the same bytes, once padded |
| 1916x804 H.265 | 1920x808 | 1920x816 | differs: rows 804 to 807 and columns 1916 to 1919 are as coded |
| 1920x1080 H.264 | 1920x1088 | 1920x1088 | differs: rows 1080 to 1087 are as coded |
| 1916x804 H.264 | 1920x816 | 1920x816 | differs, as above |

To H.265, 720, 1080 and 360 rows gave the same bytes too, and 1916x804 differed.

That the rows are the whole difference was checked from both sides: copying every coded row and
column of the lent surface into the encoder's own gave the lent output exactly, and making the
encoder refuse lent pictures gave the copying path's.

Where they differ, size, SSIM and PSNR are level (PSNR of luma in dB, SSIM of all planes; the last
8 rows apart):

| Source | Path | Bytes | PSNR | SSIM | Last 8 rows: luma, Cb |
|---|---|---:|---:|---:|---:|
| 1916x804 H.265 | copied | 3,084,516 | 48.558 | 0.993772 | 49.03, 54.01 |
| | lent | 3,090,908 | 48.558 | 0.993773 | 48.98, 53.91 |
| | ffmpeg | 3,106,324 | 48.538 | 0.993734 | 48.23, 51.00 |
| 1916x804 H.264 | copied | 3,190,360 | 48.489 | 0.993752 | 49.14, 54.27 |
| | lent | 3,193,556 | 48.490 | 0.993752 | 49.09, 54.20 |
| | ffmpeg | 3,216,868 | 48.480 | 0.993727 | 49.08, 54.15 |
| 1920x1080 H.264 | copied | 16,628,224 | 48.519 | 0.993251 | 51.03, 51.71 |
| | lent | 16,623,712 | 48.519 | 0.993251 | 50.89, 51.55 |
| | ffmpeg | 16,906,840 | 48.541 | 0.993270 | 50.88, 51.57 |

Rows never written do reach the picture. Before padding, noise put there by a test made a file 12 %
larger, and black there cost the last 8 visible rows quality. ffmpeg's `h264_vaapi` leaves them as
they are, which comes out alike:

| Source | Below the picture | Bytes | SSIM | Last 8 rows: luma, Cb |
|---|---|---:|---:|---:|
| 1920x1080 H.265 | padded (as copied) | 2,607,184 | 0.994829 | 50.33, 54.98 |
| | black | 2,609,064 | 0.994809 | 48.36, 50.30 |
| | ffmpeg | 2,629,180 | 0.994816 | 48.54, 50.33 |
| 640x360 H.265 | padded (as copied) | 655,180 | 0.987929 | 42.38, 45.48 |
| | ffmpeg | 685,260 | 0.987645 | 40.62, 42.41 |

Padding writes through an image derived from the surface, and mapping it costs the processor 1.5 ms
a picture at 1080 rows on this machine. A 60 s H.265 file took 1 % longer for it, and one turned
from 10 bits into 8, which gives the GPU one more job a picture, 6 % (8.50 s against 8.04).

So a processed picture gets its edges from the driver instead: further jobs that stretch the
source's last two columns and rows. 60 s of 1920x1080 in 10 bits, to H.264 at QP 23:

| Rows | Edges | Bytes | Luma PSNR | SSIM | Last 8 rows: luma, Cb | Wall (s) | Processor (s) |
|---|---|---:|---:|---:|---:|---:|---:|
| 1080 | black | 15,642,540 | 48.521 | 0.992645 | 48.44, 49.22 | 8.04 | 2.6 |
| | padded by the processor | 15,674,124 | 48.534 | 0.992661 | 50.42, 51.68 | 8.51 | 5.3 |
| | jobs of their own | 15,669,048 | 48.533 | 0.992659 | 50.24, 51.63 | 8.01 | 3.0 |
| | in the picture's job | 14,701,976 | 44.211 | 0.990152 | 47.03, 51.66 | 7.94 | 2.5 |
| 1040 | padded by the processor | 14,378,052 | 48.021 | 0.992080 | 49.20, 51.32 | 8.07 | 5.5 |
| | jobs of their own | 14,381,812 | 48.020 | 0.992081 | 49.19, 51.33 | 7.55 | 3.0 |

With several areas in one job, a picture kept at its size came out softer, as if it were scaled.
One that is scaled anyway came out the same either way.

High-quality scaling is asked for only where the size changes. A picture kept at its size had the
same bytes with the driver's default, sooner (7.61 s against 8.01). Scaled by default, pictures lost
detail: 0.7 dB of luma at 720 rows, 2.7 at 540 and 3.8 at 358.

**Green below the crop.** Streams coded as 1920x1088 whose rows 1080 to 1087 are pure green, in H.264
and H.265, were encoded unscaled and scaled to 720 and 480 rows. The last two visible rows stayed
at 57 dB or more in every plane: nothing of it bleeds in.

## Scaling and bit depth

Two 8 s pieces of 1920x1080, scaled by the driver's video processing (`VAEntrypointVideoProc`,
high-quality scaling) and by the Vulkan compute shader, both encoded at QP 23 and compared with
ffmpeg's bicubic scaling of the source (SSIM of all planes):

| Film | Rows | Shader: SSIM | Bytes | Driver: SSIM | Bytes |
|---|---:|---:|---:|---:|---:|
| Sintel | 720 | 0.992208 | 1,413,008 | 0.992038 | 1,380,108 |
| | 480 | 0.990860 | 809,340 | 0.990732 | 828,704 |
| | 360 | 0.989527 | 585,432 | 0.989367 | 644,464 |
| Big Buck Bunny | 720 | 0.990733 | 1,966,292 | 0.990513 | 1,947,116 |
| | 480 | 0.988655 | 1,162,028 | 0.988737 | 1,235,912 |
| | 360 | 0.987159 | 827,012 | 0.987217 | 1,002,228 |

At QP 8, where the encoder hides less, the driver's SSIM is lower by 0.0002 and 0.0003 at 720 rows,
0.0003 and 0.0006 at 480, and 0.0007 and 0.0018 at 360 (0.995798 to 0.994003). There its pictures
show aliasing, and aliased detail takes more bits.
ffmpeg's `scale_vaapi`, in its default and its high-quality mode alike, was within 0.0001 of
Pieria's, so what ffmpeg gives on this GPU aliases the same.

**Halving first.** With pictures made half as large and then 360 rows high, each by the driver, files
at one QP are 4 to 22 % smaller. To compare them at equal quality, the two films were encoded at QP 18, 23, 28 and 33,
scaled back up to the source's size on the processor and compared with the source. This is how much
larger each way's files are than those of the driver's one step, averaged over the range of
quality they share:

| Film | Scaled by | VMAF | SSIM, luma | SSIM, all planes |
|---|---|---:|---:|---:|
| Sintel | halving first | +56.0 % | +15.0 % | +12.9 % |
| | ffmpeg's `scale_vaapi` | +3.0 % | +4.5 % | +4.8 % |
| | ffmpeg on the processor, bicubic | -2.6 % | +2.4 % | +2.1 % |
| Big Buck Bunny | halving first | +47.2 % | +6.0 % | +5.3 % |
| | ffmpeg's `scale_vaapi` | +2.9 % | +4.3 % | +4.7 % |
| | ffmpeg on the processor, bicubic | +11.4 % | +3.5 % | +3.2 % |

That is scaled back up by a bicubic filter. By a Lanczos filter, halving first is 1.8 to 55.5 %
larger, `scale_vaapi` 3.0 to 5.0 %, and bicubic between 3.2 % smaller and 9.7 % larger.
So the larger files of the driver's one step hold more of the source than the smaller ones do.

Every run of one job gave the same bytes. 10 bits to 8 comes out at 51.7 dB and an SSIM of 0.9947
against the source.

**8 bits to 10.** For video processing this driver lists the formats 4:2:0, 4:2:2, 4:4:4, 4:1:1, 4:0:0,
RGB16 and RGB32 (`VAConfigAttribRTFormat`), none of them in 10 bits. `vaCreateConfig` with 4:2:0 in
10 bits failed with `VA_STATUS_ERROR_UNSUPPORTED_RT_FORMAT`. With no format given, as libva's trace shows
ffmpeg asking, a P010 surface was written. Each 8-bit value became four times itself in every sample of
two streams, luma and chroma. That is the same level in the limited range, and what the picture shader
makes of it. In the full range the driver multiplied by four too, so white came out as 1020, where the
shader makes it 1023.

Encoded in H.265 at QP 24 with `--depth 10`, 24 s of 1920x1080 MPEG-2 came to 44.80 dB against its source
both by this way and by the processor and the shader, in 66.80 and 66.82 MB. 8-bit H.264 of the same size
came to 50.31 and 50.83 dB on two clips; it was refused before.
