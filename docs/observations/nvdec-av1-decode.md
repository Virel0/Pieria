# Decoding AV1 through NVDEC, as observed

`pieria gpu-decode --api nvdec` was run on 2026-12-10 on the NVIDIA GPU of
`vulkan-av1-decode.md` (driver 580.196.07), the binary built for x86-64 against glibc. Every
frame was compared with what ffmpeg's libdav1d decoder puts out, used as a black box: ffmpeg
6.1.1 decoded each stream to raw NV12 or P010 at each frame's own size (`-c:v libdav1d
-export_side_data film_grain -noautoscale -fps_mode passthrough -f rawvideo`), so that no grain
is added, Pieria did the same, and the two were compared frame by frame by MD5, in output order.

## How NVDEC takes an AV1 frame

`dynlink_cuviddec.h` names each field of `CUVIDAV1PICPARAMS` and `CUVIDPICPARAMS` but leaves
several readings open. Each reading below was chosen by decoding the streams with the others and
comparing frames; NVIDIA's driver reports a frame it failed to decode through
`cuvidGetDecodeStatus` (status 8, or 9 where it concealed the error), which it does for AV1
though the header says the call is for H.264, HEVC and JPEG.

- **The tiles:** `pBitstreamData` holds the frame's OBUs from its frame header to its last tile,
  `nNumSlices` the number of tiles, and `pSliceDataOffsets` two entries for each tile: its first
  byte and the byte after its last. Given one offset a tile, or an offset and a size, the first
  frame failed (status 8).
- **`ref_frame[i].index`:** the surface (the picture index a frame was decoded into) of
  reference `LAST_FRAME + i`. Given `ref_frame_idx[i]`, an index into `ref_frame_map`, the
  fourth frame of a random access stream, the first whose references are in three surfaces,
  failed (status 9) or the driver crashed the process.
- **`ref_frame_map`:** the surface each of AV1's eight reference slots holds, all eight, not
  only those the frame names. With the slots the frame doesn't name filled with its own surface,
  with 0 or with 0xFF, the 12th frame of a random access stream failed, whose references named
  five of the eight.
- **`primary_ref_frame`:** the surface of the primary reference frame, not the syntax element
  (0 to 6, or 7 for none). Given the syntax element, or the `ref_frame_idx` it names, the
  driver crashed the process at the fourth frame of a random access stream, whose primary
  reference is `BWDREF_FRAME`. For none, 0xFF: given 7, which can name a
  surface, the driver crashed the process (a segmentation fault in its own thread) on the first
  inter frame without a primary reference, in libaom's streams and SVT-AV1's switch frames.
- **`ref_frame[i].width`:** the reference's `FrameWidth`, before superres upscaling. Given its
  `UpscaledWidth`, the third frame of a 256x144 stream whose key frames and inter frames use
  different superres denominators failed (status 9); the 1080p stream made with the same
  settings decoded either way.
- **`lr_type`:** each plane's `FrameRestorationType` (1 Wiener, 2 self-guided, 3 switchable),
  not `lr_type` as coded, though the header says it is "used to compute FrameRestorationType";
  given the coded value, the second frame of the random access stream failed (status 9).
- **`lr_unit_size`:** the unit's base 2 logarithm less 5, as the header says and as Vulkan's
  `LoopRestorationSize` takes it; no other reading was tried.
- **CDEF strengths:** each secondary strength as coded, 0 to 3, as Vulkan takes them; given 4
  for a coded 3 (5.9.19), 26 of the 120 frames of the random access stream came out otherwise.
- **`SkipModeFrame0` and `1`:** the reference frame names, `LAST_FRAME` (1) to `ALTREF_FRAME`
  (7); given them less one, the first frame with skip mode failed (status 9).
- **`apply_grain`** clear and `enable_fgs` clear, as no grain is added: every frame then matched
  libdav1d's without grain.

`global_motion[i].invalid` is left clear; whether any frame checked had global motion that
would make it matter wasn't checked.

## Frame sizes

The decoder's surfaces are created for one size. `cuvidMapVideoFrame64` put out a frame of
another size scaled to that size: the first frame (1280x720) of a stream whose largest frame is
1920x1080, decoded into surfaces of that largest size, came out stretched to 1920x1080, its
1280x720 top left corner far from libdav1d's (a mean absolute luma difference of 30.7), and
matching libdav1d's frame scaled by 1.5 (0.5). `cuvidReconfigureDecoder` with a display area and
target of the frame's size, called before mapping, returned success and changed no frame put
out. So the
decoder is created for the first frame's size, and a frame of another size is refused. Superres
frames keep their `UpscaledWidth`, the surfaces' width, and decode.

## Bit-exactness

The 29 streams of `vulkan-av1-decode.md` (from ffmpeg's `testsrc2` and `mandelbrot`, by
SVT-AV1, preset 8, and libaom, `-cpu-used 6`), the five of the GPU test, and these, made for
this on the same machine by ffmpeg 6.1.1's libsvtav1 (preset 8) and libaom-av1 (`-cpu-used 6`),
none of whose frames uses `use_ref_frame_mvs`:

| Stream | What it has | Frames matching |
|---|---|---|
| n44, n88 | 1080p, 4x4 and 8x6 tiles | 60 of 60, 60 of 60 |
| n44p10 | 1080p, 10 bits, 4x4 tiles | 60 of 60 |
| k44, k88 | 2160p, 4x4 and 8x7 tiles | 30 of 30, 30 of 30 |
| k88p10 | 2160p, 10 bits, 8x7 tiles | 30 of 30 |
| a42 | libaom, 1080p, 4x2 tiles | 30 of 30 |
| a44p10 | libaom, 1080p, 10 bits, 4x4 tiles | 20 of 20 |
| nsres | 1080p, superres: 12/8 for key frames, 10/8 otherwise, 2x1 tiles | 30 of 30 |

Every frame of every stream matched, 1,760 frames in 61 runs (59 streams, two of them also as
IVF), but for the stream whose frames change size, refused at its second frame as above. The
streams of eight tiles or more that NVIDIA's Vulkan driver fails (4x2, 8x1, 2x6, 4x3 and 4x4 in
`vulkan-av1-decode.md`) all decoded right, and so did the ones made here. 

## Odd sizes

Two streams of odd sizes, made from ffmpeg's `testsrc` (its `testsrc2` rounds its size down to
even) by SVT-AV1, 255x143 and 1279x719 (`crates/pieria-nvenc/tests/files`), six frames each, a
key frame then inter frames. With surfaces rounded up to even and the frame's odd size in
`CUVIDAV1PICPARAMS`, no frame matched: in the key frame of 255x143, every 32nd column and some
rows differed, about 6,000 of its 36,465 luma samples, not a stretch of the whole frame. Setting
the decoder's `display_area` or `target_rect` to the frame's size changed nothing. Given the
even size in `CUVIDAV1PICPARAMS`, the key frames matched and the inter frames didn't. So NVDEC
refuses frames of odd sizes, and Vulkan Video, which decoded both streams frame for frame as
libdav1d did, decodes them.

## Vulkan Video first, NVDEC taking over

`pieria gpu-decode` with its default `--api auto`, on the new streams of eight tiles or more:

| Stream | `--api vulkan` | `--api auto` |
|---|---|---|
| n44, n88, n44p10 (1080p) | exit 5 at the 2nd frame, 1 frame written | 60 of 60 matching, 1 decoded again |
| k44, k88, k88p10 (2160p) | exit 5 at the 2nd frame, 1 frame written | 30 of 30 matching, 1 decoded again |
| a42, a44p10 (libaom) | 30 of 30, 20 of 20 | the same, through Vulkan Video |

The driver answered the failed frames' status query with 1000331003, as in
`vulkan-av1-decode.md`. Every frame of the odd-size streams and of the stream whose frames change
size came out through Vulkan Video with `--api auto`, none decoded again.

## Speed

Three runs each to `/dev/null`: Pieria through NVDEC and through Vulkan Video, its frames per
second of decoder time (less setup, reading and writing), and ffmpeg 6.1.1's NVDEC (`-hwaccel cuda
-f null`, frames copied to host memory), frames per second of its wall time, as ffmpeg reports
no decoder time. 1080p streams of 240 frames and 2160p ones of 120, SVT-AV1 preset 8, from
`testsrc2` at 8 bits and `mandelbrot` at 10, one tile:

| | NVDEC | Vulkan Video | NVDEC, wall | Vulkan, wall | ffmpeg `-hwaccel cuda`, wall |
|---|---|---|---|---|---|
| 1080p 8-bit | 1,075 to 1,109 | 1,237 to 1,238 | 0.40 to 0.48 s | 0.33 s | 0.43 to 0.44 s (545 to 558/s) |
| 1080p 10-bit | 856 to 873 | 973 to 974 | 0.65 to 0.66 s | 0.38 to 0.39 s | 0.68 to 0.69 s (348 to 353/s) |
| 2160p 8-bit | 290 to 291 | 310 to 311 | 0.65 to 0.66 s | 0.53 to 0.54 s | 0.69 s (174/s) |
| 2160p 10-bit | 230 to 239 | 262 | 0.90 to 0.91 s | 0.61 s | 0.95 to 0.96 s (125 to 126/s) |

NVDEC's setup (loading the driver, the CUDA context and the decoder) took 0.11 to 0.19 s against
Vulkan's 0.05 to 0.06 s. Peak memory was 133 to 204 MB through NVDEC, 176 to 339 MB through
Vulkan Video and 185 to 303 MB for ffmpeg; CPU time 0.26 to 0.43 s, 0.13 to 0.15 s and 0.23 to
0.54 s.
