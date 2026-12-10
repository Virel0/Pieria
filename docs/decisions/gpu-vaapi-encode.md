Decision: Pieria encodes H.264 through VA-API, in `pieria-vaapi`, on the GPUs where VA-API is
the path (`gpu-per-device.md`), a segment at a time as `gpu-encode-segments.md` describes: each
segment an IDR picture then P pictures, each referring to the one before, led by the parameter
sets. The bindings are Pieria's own, as `gpu-vaapi.md` says, now also from libva 2.24.1's
`va/va_enc_h264.h`; their sizes, field offsets and bit-field packing were checked against the
headers compiled with a C compiler.

- **Session:** the first render node whose driver lists H.264 High with an encoding entrypoint,
  or the node `--device` names. `VAEntrypointEncSlice` where the driver offers it, else
  `VAEntrypointEncSliceLP`. The config asks for 4:2:0 surfaces, the rate-control mode and the
  packed headers below; four pictures are in flight, each with its own source surface and coded
  buffer, and one more surface than pictures in flight holds the reconstructed pictures in
  turn, so no picture overwrites a reconstruction one in flight writes or reads.
- **Stream:** the same as the Vulkan encoder's: High profile, CABAC, the 8x8 transform, one
  reference frame, picture order count type 0, one slice per picture, `frame_num` and the order
  count's low bits wide enough not to wrap in a segment, `idr_pic_id` counting segments, the
  lowest level of table A-1 the size, frame rate and peak bitrate fit, cropping back from whole
  macroblocks, and a VUI with the frame rate and a bitstream restriction saying pictures come
  out in decoding order.
- **Headers:** at constant QP, where the driver takes packed sequence, picture and slice
  headers, Pieria writes the SPS, PPS and every slice header itself (ITU-T H.264 7.3) and hands
  them over as packed headers, besides the parameter buffers carrying the same values. Under
  CBR or VBR the driver picks each picture's QP, which a slice header Pieria wrote ahead of time
  can't carry, so there Pieria hands over only the SPS and PPS (where the driver takes packed
  sequence and picture headers) and the driver writes the slice headers. Otherwise the driver
  writes the slice headers from the parameter buffers; parameter sets it writes are checked
  (High profile, 4:2:0, 8-bit, frames, the size asked for) and must then stay the same, and
  where it writes none, Pieria writes them from the same parameters and puts them before each
  IDR picture.
- **Prediction:** P pictures refer to the picture before through list 0 alone. A driver whose
  `VAConfigAttribPredictionDirection` answer lacks `VA_PREDICTION_DIRECTION_PREVIOUS`, or has
  `VA_PREDICTION_DIRECTION_BI_NOT_EMPTY` (both lists filled), is refused before a session
  opens, rather than sending generalised P/B pictures no driver here could check.
- **Rate control:** constant QP (the same QP for every picture), CBR or VBR, where the driver
  lists the mode; anything else is refused before a session is opened. CBR and VBR send a
  one-second buffer starting half full and the frame rate; VBR peaks at twice its average. libva
  takes the frame rate in 16-bit halves, so rate control refuses a rate whose reduced fraction
  doesn't fit. `--quality-level` 0 leaves the driver's default; 1 (its best) up to the number of
  levels the driver lists are passed on.
- **Pictures:** NV12 in host memory, copied into each source surface through an image derived
  from it, or, where the driver can't derive one, through an image of Pieria's that the driver
  copies in (`vaPutImage`); the picture is padded to whole macroblocks by repeating its last
  column and row.
- **Driver answers are untrusted:** a mapped image must hold every row its layout says it has,
  within four times the picture's size; a coded buffer's list is read for at most 64 segments,
  each with a data pointer, starting at bit 0, not marked corrupt, and all of them within the
  buffer's size (400 bytes a macroblock and 64 KiB). Each picture must be Annex B with slices of
  the kind asked for; parameter sets the driver puts in must be Pieria's where Pieria wrote
  them. A failure ends the encoder: later segments are refused. Everything the session made is
  destroyed when it's dropped, after waiting for the driver.
- `pieria gpu-encode --api vaapi` encodes through it, with the same options and summary as
  Vulkan's, plus who wrote the headers and whether the low-power entrypoint was used.

Why: AMD's integrated GPUs and older Intel ones encode through VA-API by default and through
Vulkan Video only behind driver debug switches, if at all (`gpu-per-device.md`), so this is
their encoder. Writing the headers itself keeps the stream the same on every driver that takes
packed headers, puts the parameter sets before every segment, and lets the tests read back
exactly what was sent; drivers that take none still work, as the driver's own slice headers
follow the parameter buffers Pieria fills. Refusing a rate-control mode the driver doesn't list,
rather than falling back to another, keeps a host's request meaning the same thing on every
GPU. The segment shape and stream fields follow the Vulkan encoder's so a host gets the same
stream whichever path a GPU takes.

Date: 2026-12-10
