# Decoding H.264 through Vulkan Video, as observed

`pieria gpu-decode` was run on 2026-12-09 on the AVX-512 x86-64 machine of
`vulkan-video-capabilities.md`: its NVIDIA discrete GPU (driver 580.196.07) and its AMD
integrated GPU (Mesa 25.2.8 RADV, with `RADV_PERFTEST=video_decode`, which is for development
only, as `gpu-per-device.md` says). The binary was built for x86-64 against glibc (it needs
symbol versions up to GLIBC_2.35).

Every picture was compared with ffmpeg 7.0.2's software decoder, used as a black box: ffmpeg
decoded each stream to raw NV12 (`-fps_mode passthrough -f rawvideo -pix_fmt nv12`), Pieria
did the same, and the two were compared picture by picture by MD5, in output order.

## Bit-exactness

The twelve streams of `crates/pieria-headers/tests/files/h264` (libx264, a few pictures each):

| Stream | What it has | NVIDIA | AMD |
|---|---|---|---|
| baseline | CAVLC, two slices a picture, 60x44 | 3 of 3 | refused: 64x48 |
| main | CABAC, B-pyramid, explicit weights | 6 of 6 | refused: 64x48 |
| high | 8x8 transforms, custom scaling matrices | 3 of 3 | refused: 64x48 |
| defaults-a, defaults-b | default scaling matrices, 32x32 | refused: 32x32 | refused: 32x32 |
| mbaff | MBAFF, B pictures, 64x64 | 4 of 4 | 4 of 4 |
| pyramid | B-pyramid, four references, two IDR pictures | 18 of 18 | refused: 64x48 |
| open-gop | B-pyramid, an open GOP's I picture | 18 of 18 | refused: 64x48 |
| refs | five references, explicit weights | 12 of 12 | refused: 64x48 |
| interlaced | MBAFF, B-pyramid, 64x64 | 10 of 10 | 10 of 10 |
| gaps | `refs` with three pictures dropped | 9 of 9 | refused: 64x48 |
| high444 | High 4:4:4 Predictive, 10-bit | refused: profile | refused: profile |

NVIDIA's driver decodes pictures from 48x16, AMD's from 64x64; both refusals say so and exit
with status 4. `defaults-a` and `defaults-b` made again at 64x48 with the same settings decoded
exactly on NVIDIA (2 of 2 each).

Seven 1080p streams, 300 pictures each at 30 per second, made by libx264 from ffmpeg's
`testsrc2` and `mandelbrot`: P pictures only with CABAC and one reference; Constrained Baseline
(CAVLC) with three references; a B-pyramid with four references; a B-pyramid with eight
references and CAVLC; fades with explicit P weights and implicit B weights; MBAFF with B
pictures; four slices a picture with JVT scaling matrices and temporal direct prediction. All
2,100 pictures matched on each GPU.

Eight more streams at 176x144 and 352x288 with B pictures (1 to 3 between P pictures, with and
without a pyramid, one to four references, spatial and temporal direct prediction, with and
without weights) and P-only streams whose `frame_num` wraps matched on both GPUs: 188 of 188
pictures.

## Where the drivers differed from the specification

- **NVIDIA read a decode's structures after the call returned.** With the structures
  `vkCmdDecodeVideoKHR` was given (the H.264 picture and reference information and the slot
  descriptions) freed when recording returned, B pictures came out wrong in 6 to 8 of 18 in
  every B-pyramid stream, which ones changing with unrelated changes to the program, and one
  run crashed inside `vkEndCommandBuffer`. Kept until the GPU had finished the command buffer,
  every picture matched. Pieria keeps them that long.
- **NVIDIA ordered P lists by the unwrapped `FrameNum`.** Once `frame_num` wrapped past
  MaxFrameNum, P pictures without list modifications were decoded from the wrong references
  (the first mismatch at the 18th picture of a stream with MaxFrameNum 16 and three
  references); x264's streams with explicit weights, whose slices reorder their lists, were
  unaffected. Given each short-term reference's FrameNumWrap plus MaxFrameNum as its
  `FrameNum`, every picture matched on NVIDIA and AMD; these numbers keep each reference's
  FrameNumWrap for a driver that wraps them as clause 8.2.4.1 does.
- **NVIDIA refused small sessions for streams with four or more references.** In a session made
  for pictures 64 rows tall or fewer (64x48, 64x64, 128x48), the first picture of a stream with
  `max_num_ref_frames` 4 or more failed `vkEndCommandBuffer` with
  `VK_ERROR_INVALID_VIDEO_STD_PARAMETERS_KHR`, whatever the session's DPB slots and active
  references; with three references, or 96 rows, it didn't. A session made for 256x256
  decoded the same pictures exactly, so sessions are made at least that large.
- **AMD listed only video usages for its picture format.** `VkVideoFormatPropertiesKHR` gave
  no transfer usage for the pictures decoded into, but `vkGetPhysicalDeviceImageFormatProperties2`
  with the profile took copying them out, and DPB pictures copied both ways.
- **Decoded pictures and DPB pictures:** NVIDIA offers only `DPB_AND_OUTPUT_COINCIDE`, AMD only
  `DPB_AND_OUTPUT_DISTINCT`; both were used.

## Pictures after a gap

H.264 leaves undefined what a picture referring to a frame inferred for a gap in `frame_num`
decodes to. ffmpeg's pictures after the gap in `gaps` matched when the inferred frames' slots
held the last reference picture decoded before the gap and were described to the driver as
ordinary references; described as frames inferred for a gap, or left empty, every picture after
the gap differed entirely. The same stream made at 176x144 matched before the gap (4 of 4) but
not after it: on NVIDIA each of the five pictures after it differed in 34 to 68 of 25,344 luma
samples, and on AMD almost entirely, with its slots filled the same way.

## Speed

The 1080p streams, decoded to `/dev/null`; each time is the middle of three runs. Decoding is
the time in the decoder less reading the input, writing the pictures and the setup (opening the
device, the session and its pictures); pictures per second are per second of decoding, which
includes copying every picture back to the host. ffmpeg decoded on the CPU with its default
threads (16), to `-f null`.

| Stream | NVIDIA pictures per second | NVIDIA whole run (ms) | AMD pictures per second | ffmpeg whole run (ms) |
|---|---|---|---|---|
| P only, CABAC | 1,597 | 305 | 336 | 162 |
| Constrained Baseline | 1,754 | 286 | 374 | 108 |
| B-pyramid, four references | 1,570 | 309 | 360 | 195 |
| eight references, CAVLC | 1,667 | 296 | 403 | 108 |
| weighted | 1,568 | 308 | 357 | 121 |
| MBAFF | 844 | 470 | 362 | 160 |
| four slices | 1,696 | 289 | 343 | 191 |

Setup took 43 to 48 ms on NVIDIA and 1 to 2 ms on AMD. Each submission waits for the one
before, so the decoder and the copy engine take turns, which leaves room to overlap them. On
NVIDIA the whole run (as `time` measured it, opening Vulkan included) was 320 to 510 ms against
ffmpeg's 100 to 210 ms on 16 threads, but it took 150 to 180 ms of CPU time against ffmpeg's
720 to 2,060 ms. Its peak memory was 200 MB against ffmpeg's 144 to 185 MB, most of it the
driver's.
