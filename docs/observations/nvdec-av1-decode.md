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
`vulkan-av1-decode.md`) all decoded right, and so did the ones made here. No stream of an odd
size was checked yet: the two made on the machine came out even (1278x718 and 998x554, as
ffmpeg's `testsrc2` rounds its size down to even), and the stream of `vulkan-av1-decode.md` with
odd sizes is the one whose frames change size. Two odd streams made from `testsrc` (255x143 and
1279x719, `crates/pieria-nvenc/tests/files`) wait for a run on the GPU.

## Speed

Not yet measured beside the Vulkan path and ffmpeg's NVDEC. The decoder's own time in the runs
above, single runs while the frames were hashed on the CPU, gave 1,030 to 1,050 frames a second
for the 1080p 8-bit random access streams, 840 for the 10-bit one, and at 2160p 287 (4x4 tiles),
265 (8x7) and 214 (8x7, 10 bits).
