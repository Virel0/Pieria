# Decoding AV1 through Vulkan Video, as observed

`pieria gpu-decode` was run on 2026-12-09 on the AVX-512 x86-64 machine of
`vulkan-video-capabilities.md`: its NVIDIA discrete GPU (driver 580.196.07) and its AMD
integrated GPU (Mesa 25.2.8 RADV, with `RADV_PERFTEST=video_decode`, which is for development
only, as `gpu-per-device.md` says). The binary was built for x86-64 against glibc (it needs
symbol versions up to GLIBC_2.35).

Every frame was compared with what ffmpeg's libdav1d decoder puts out, used as a black box:
ffmpeg 9.0.2 decoded each stream to raw NV12 or P010 (`-c:v libdav1d -fps_mode passthrough -f
rawvideo -pix_fmt nv12` or `p010le`, with `-export_side_data film_grain` so that no grain is
added), Pieria did the same, and the two were compared frame by frame by MD5, in output order.
For the stream whose frames change size, dav1d's own command line tool wrote each frame at its
size, as ffmpeg scales them all to one. ffmpeg 7.0.2's libaom decoder put out the same frames as
libdav1d for the streams checked with both (a film grain stream, grain added).

## Bit-exactness

Streams made by SVT-AV1 (ffmpeg's libsvtav1, preset 8) from ffmpeg's `testsrc2` and
`mandelbrot`, 1920x1080 unless said, and by libaom (ffmpeg's libaom-av1, `-cpu-used 6`):

| Stream | What it has | NVIDIA | AMD |
|---|---|---|---|
| ra8 | random access, a key frame every 60: frames decoded but not shown and shown later by `show_existing_frame`, CDEF, Wiener loop restoration, delta q | 120 of 120 | 120 of 120 |
| ra10 | the same at 10 bits | 120 of 120 | 120 of 120 |
| cut8 | ra8 from its second key frame | 60 of 60 | 60 of 60 |
| tiles | 4 tile columns and 4 rows, uniform | 60 of 60 | 60 of 60 |
| seg | segmentation (adaptive quantization by variance) | 60 of 60 | 60 of 60 |
| lr | loop restoration on noise | 60 of 60 | 60 of 60 |
| superres | superres, 12/8 and 10/8 for key frames | 30 of 30 | 30 of 30 |
| fwdkey | forward key frames: key frames not shown, shown later, intra-only frames | 90 of 90 | 90 of 90 |
| sframe | switch frames, a largest frame of 16384x8704 | 60 of 60 | 60 of 60 |
| scm | screen content tools, intra block copy | 30 of 30 | 30 of 30 |
| resize | frames of 9 sizes from 960x540 to 1920x1080, odd ones among them, against scaled references | 60 of 60 | 60 of 60 |
| grain8, grain10 | film grain at 8 and 10 bits, compared without it | 120 of 120 | 120 of 120 |
| aom1080 | libaom, 48 frames: all seven references in seven slots | 48 of 48 | 48 of 48 |
| aom128 | libaom, 1024x576, 128x128 superblocks, 2x2 tiles | 6 of 6 | 6 of 6 |
| aomtiles3 | libaom, 1024x576, 3x2 tiles spaced explicitly | 6 of 6 | 6 of 6 |
| aomdelta | libaom, 1024x576, segmentation | 12 of 12 | 12 of 12 |
| small | 256x144 to 1024x576, 24 or 6 frames: random access, film grain at 8 and 10 bits, 1 to 6 tiles in 7 layouts | 144 of 144 | 144 of 144 |
| 4x3, 4x2 tiles | 1024x576, 6 frames each | see below | 12 of 12 |

That is 1,086 frames on NVIDIA and 1,098 on AMD, all matching. The five streams of the GPU test
(`crates/pieria-gpu/tests/files`: random access, the same cut, 10-bit film grain, superres, four
tiles) matched on both. The same streams in IVF matched as in OBUs. Delta loop filter levels,
short reference signalling and frame IDs weren't in any stream: no encoder at hand wrote them.

## Values Vulkan's headers take otherwise than AV1's syntax gives them

Both drivers decoded frames as libdav1d did only given these:

- `LoopRestorationSize`: the unit's base 2 logarithm less 5 (1, 2 or 3 for 64, 128 or 256
  samples). Given the size itself, frames with loop restoration came out wrong on both, and so
  did every frame predicted from them.
- CDEF secondary strengths as coded, 0 to 3: where the syntax's 3 means 4 (5.9.19), a 4 made
  both drivers filter those frames otherwise.
- `pMiColStarts` and `pMiRowStarts` in superblocks (64 or 128 samples), not in the 4x4 blocks
  `MiColStarts` counts: AMD's driver decoded no frame of several tiles right given 4x4 blocks,
  and every frame given superblocks, for both superblock sizes. NVIDIA's output was the same
  whatever these held; it went wrong only when the tile widths and heights did.

`OrderHints` is indexed by reference frame, `INTRA_FRAME` at 0: shifted down by one, NVIDIA
decoded frames of ra8 wrongly. Shifting `SavedOrderHints` or `RefFrameSignBias` the same way
changed no frame of the streams tried, so their indexing, taken from AV1's arrays as
`OrderHints`' is, wasn't checked by any stream.

## Film grain

NVIDIA's driver offers no AV1 profile with `filmGrainSupport`. AMD's offers one, decoding into
pictures apart from the reference pictures as a frame with grain needs, and the frames it put out
had their grain as libdav1d and libaom add it, until the 10th frame decoded: that one came out
wrong in blocks spread over the picture, and so did the frames predicted from it, more with each
one, up to the next key frame; then again the 19th frame decoded, and so on. The count runs from
the first frame decoded, not from key frames: the same stream cut at its second key frame went
wrong at its own 10th decode. With the same profile and `apply_grain` clear, and with a profile
without film grain, every frame matched libdav1d's without grain. Pieria leaves grain out on every device (gpu-av1-decode.md).

## NVIDIA's failures on eight tiles or more

On NVIDIA, frames of streams of 8 tiles or more (4x2, 8x1, 2x6, 4x3, 4x4) that didn't use
`use_ref_frame_mvs`, other than key frames and frames predicted from a key frame alone, came out
as a copy of a reference. The driver printed `GetDecodeStatus: GP or MB timer timeout occurred`
on its standard error and answered their result status query with 1000331003, a value Vulkan
doesn't name; decodes that worked answered 1 (`VK_QUERY_RESULT_STATUS_COMPLETE_KHR`). Streams
of up to 6 tiles decoded right, and so did the 16-tile stream above, whose frames use
`use_ref_frame_mvs`. NVIDIA's own decoder interface (NVDEC, through ffmpeg's `-hwaccel cuda`)
decoded the failing streams right on the same GPU, so the hardware decodes them. Nothing tried
from Vulkan's side changed it: tile starts in 4x4 blocks or superblocks, the uniform spacing
flag, `context_update_tile_id` (which the driver does read), order hints shifted, saved order
hints zeroed; zeroing a failing frame's order hints, which decodes it as another frame, put one of
the four failing frames of the 4x3 stream right and left the others. Pieria stops with an error (exit status 5) at the first such frame
(gpu-av1-decode.md); AMD decoded the same streams right.

## The devices' answers

| | NVIDIA | AMD |
|---|---|---|
| Sizes | 128x128 to 8192x8192 | 16x16 to 8192x4352 |
| DPB slots, active references | 16, 16 | 9, 7 |
| Decoded pictures | the DPB's own (coincide) | apart from the DPB's (distinct) |
| Result status queries on the decode queue | answered | not answered |

So AMD's decodes report no status, and a failure there would go unseen. AMD's driver crashed
the process (a segmentation fault) decoding a frame given no setup reference slot, as a frame
stored in no reference slot needs none; Pieria sets one up for every frame.

## Speed

Two 1080p streams of 240 frames (SVT-AV1, preset 8): `testsrc2` at 8 bits and `mandelbrot` at
10, written to `/dev/null`, three runs each, the frames per second of the decoder's own time:

| | 8-bit | 10-bit |
|---|---|---|
| NVIDIA | 1,238 to 1,239 | 974 to 976 |
| AMD | 316 to 318 | 315 to 319 |

ffmpeg's libdav1d on the machine's CPU, for scale, took 0.25 to 0.33 s of wall time (0.64 s of
CPU time) for the 8-bit stream and 0.44 to 0.46 s (1.22 s) for the 10-bit one; Pieria's whole
run, opening the device included, took 0.30 to 0.32 s (0.15 s of CPU time) and 0.36 s (0.15 s)
on NVIDIA, 0.82 to 0.83 s (0.08 to 0.09 s) on AMD. Peak memory was 193 to 212 MB on NVIDIA and
133 MB on AMD, against libdav1d's 99 and 168 MB.
