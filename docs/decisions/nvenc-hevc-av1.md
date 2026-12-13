Decision: NVENC also encodes H.265 (Main from NV12, Main 10 from P010) and AV1 (Main profile,
8-bit from NV12, 10-bit from P010), in `pieria-nvenc`, with the same session, settings, segments
and checks as its H.264 (`nvenc.md`). The bindings come from the same file and release as
before, NVIDIA's `nvEncodeAPI.h` of nv-codec-headers n12.1.14.1 (NVENC API 12.1): the codec and
profile GUIDs, the P010 buffer format, `nvEncGetEncodeGUIDs`, and of `NV_ENC_CONFIG_HEVC` and
`NV_ENC_CONFIG_AV1` only their word of bit fields and `idrPeriod`, which lie at the same place in
both. Those two are read and written as words of the codec union's H.264 stand-in, so no new
structure with pointers is declared and nothing needs `unsafe`; the rest of each member stays as
the driver's preset filled it.

- **Which codec:** `open_codec(codec, settings, device, limits)` beside `open`, which stays
  H.264, so callers of the existing interface don't change. A session first checks the GPU's
  NVENC lists the codec (`nvEncGetEncodeGUIDs`); one that doesn't is `Error::NoCodec`, which
  counts as unavailable (exit status 4 on the command line), as a missing driver does.
- **Segments:** the GOP and IDR period are the segment, `frameIntervalP` 1 (no B pictures), and
  Pieria forces each segment's first picture to be an IDR picture (an AV1 key frame), as for
  H.264.
- **H.265:** VPS, SPS and PPS left out of the pictures, no access unit delimiters; Pieria writes
  the sets the driver gives once before each IDR picture. The sets must be a VPS then one SPS and
  a PPS, the SPS for the size, profile and bit depth asked; a picture's slices must be IDR slices
  at a segment's start and otherwise trailing, sub-layer switching or decodable leading ones,
  beside SEI and filler only.
- **AV1:** OBUs in the low overhead bitstream format, not annex B, and no sequence header in the
  pictures. Pieria writes every temporal unit's temporal delimiter itself (dropping any the
  driver writes) and the sequence header before each key frame. The driver's sequence header
  must be one OBU, with its size, for Main profile, 4:2:0, the depth asked, and frames at least
  the size asked. Each temporal unit is read with `pieria-headers`' AV1 stream reader, from a
  fresh reader at every key frame: it must show one frame of the size asked, a key frame at a
  segment's start and an inter frame elsewhere, and a frame referring to anything before its
  segment's key frame fails to read.
- **Sizes:** sides up to 8,192 for H.265 and AV1 (4,096 for H.264) before NVENC is asked; then
  each session reads the smallest and largest width and height the GPU's NVENC encodes in the
  codec (`nvEncGetEncodeCaps`), and a picture outside them is a setting refused (exit status 2)
  rather than the driver failing later. An H.265 or AV1 picture claiming more than twice the
  8-bit picture's own size plus 64 KiB is refused: neither codec bounds a block's bits as H.264
  does, and that is past what either's levels allow.
- **QP:** AV1's constant QP is its quantiser index, 0 to 255; H.265's runs to 51. Without `--qp`
  or `--bitrate`, `nvenc-encode` uses QP 23 for H.264 and H.265 and index 90 for AV1: on the four
  sources of `docs/benchmarks/2026-12-13-nvenc-hevc-av1.md` at P4, the index giving H.264's and
  H.265's luma SSIM at QP 23 was 86 to 95 on three of them and 108 to 120 on the smooth
  gradients; 90 is the middle of the eight.
- `pieria nvenc-encode --codec h264|h265|av1` with `--pixel-format p010` for 10-bit writes
  Annex B or `.obu` streams.

Why: Melete's HLS transcodes and make-room copies use `hevc_nvenc` and `av1_nvenc` today, and
the 2026-12-09 decision puts stored copies on NVENC at preset P4. Keeping NVIDIA's header as the
only source keeps Pieria free of FFmpeg's code (`written-from-specifications.md`); API 12.1 has
both codecs. Pieria writing AV1's temporal delimiters and sequence headers itself is what it
already does with parameter sets, so every segment starts as a stream may and can be cut out
alone; reading each unit with the same AV1 reader the decoders use checks the driver's frames
against the specification rather than trusting them.

Date: 2026-12-13
