# AV1 encoding through Vulkan Video on NVIDIA, as observed

`pieria gpu-encode --codec av1` was run on 2026-12-16 on the AVX-512 x86-64 machine's NVIDIA
GPU, driver 580.196.07, with `VK_DRIVER_FILES` naming NVIDIA's driver alone. Every stream was
decoded on another machine by dav1d 1.5.4 and by ffmpeg 9.0.2's libdav1d decoder, used as black
boxes, and compared with its source.

## What the driver answered

For AV1 Main, 4:2:0, at 8 and 10 bits: frames from 8 x 8 aligned sizes up
(`codedPictureAlignment` 8 x 8), pictures accessed in 64 x 64 units, 64 x 64 superblocks only,
17 DPB slots and 7 active references, single reference prediction through all seven names, a
quantizer index from 1 to 255, levels up to 7.3, one temporal layer and one operating point,
constant quantizer, CBR and VBR, 7 quality levels. Its capability flags
(`VkVideoEncodeAV1CapabilitiesKHR::flags`) were 0xd: different quantizer bounds per rate
control group, CDF-only primary references, and frame size override.

## What it changed

Of the sequence header Pieria asks for, the driver turned off filter intra, the intra edge
filter and motion vectors from references, and reported its changes; it kept CDEF and loop
restoration, order hints and everything the Vulkan specification forbids it to change.

In each frame header it wrote its own loop filter levels, an interpolation filter chosen per
block (`interpolation_filter` 4) and `reference_select` 1 (compound prediction allowed),
whatever Pieria gave: the frame headers came out the same with the high-quality and the
default tuning mode, with single reference or unidirectional compound prediction asked for
(binding the names past `GOLDEN_FRAME` or not), with the interpolation filter and
`allow_high_precision_mv` given either way, and with
`VK_VIDEO_SESSION_CREATE_ALLOW_ENCODE_PARAMETER_OPTIMIZATIONS_BIT_KHR` set or not; in each pair
the streams were the same byte for byte. Only what the frame header carries of references
(`ref_frame_idx`, `refresh_frame_flags`, order hints, frame types) changed what it encoded.

## Frames predicted from inter frames drift

On 12 pictures of 352 x 288 `testsrc2` at quantizer index 120, in segments of 5, the key frame
and the first inter frame of each segment decoded at 42 dB PSNR-Y, as a single key frame did.
Every later frame came out worse, more so with each frame, by both decoders alike:

| Each inter frame reads | Frames 2, 3, 4 of the segment (PSNR-Y, dB) |
|---|---|
| the frame before, through all seven names | 24.4, 22.8, 20.7 |
| the four frames before and the key frame, as NVENC arranges them | 36.0, 32.0, 28.3 |
| the key frame alone | 42.0, 42.2, 42.1 |

The stream was valid each time: both decoders read it without a message, and every frame header
named the references Pieria planned. NVENC, given the same pictures, wrote the second
arrangement's frame headers exactly (refreshing reference frames 4, 3, 2 and 1 in turn, with
`ref_frame_idx` [1, 2, 3, 4, 5, 6, 7], [4, 1, 2, 3, 5, 6, 7], ...), differing only in its loop
filter, CDEF and loop restoration choices, and its frames decoded at 43.2 to 44.0 dB.

What drifts is the encoder's own picture of an inter frame, the reconstruction it keeps in the
DPB slot and predicts later frames from:

- A static clip (one picture repeated) encoded with no drift at all; so did any clip whose inter
  frames read only the key frame.
- With a clip whose frames 2 to 4 repeat frame 1, each inter frame reading the frame before,
  frame 2 should have been a copy of frame 1, but decoded 24.6 dB from it. At quantizer index 1,
  where the residual carries almost everything, the source of frame 1 plus decoded frame 1 less
  decoded frame 2 gives the picture the encoder predicted frame 2 from: it looked like frame 1's
  prediction from the key frame without its residual (moving edges where the key frame had them,
  the key frame's text and noise), 24.2 dB from frame 1 as decoded.
- The encoder does read the DPB: copying the key frame over the previous frame's slot just
  before an encode changed the stream. Copying the previous frame over the slot the frame is
  reconstructed into changed nothing, so the encoder writes that slot whole.
- Nothing else tried changed the drift: two, three or six slots, either order of slots,
  64-aligned pictures (384 x 320), a 10-bit clip, VBR and CBR, quality levels 0 and 6, one
  picture in flight at a time, refreshing one reference frame or all eight, the default CDFs,
  CDEF and loop restoration turned off in the sequence header, and every frame setting above.

So Pieria predicts every inter frame from its segment's key frame alone and stores no inter
frame (`docs/decisions/vulkan-av1-encode.md`). Each segment's key frame is exact, so nothing
drifts.

## Rate control's reference pattern

Telling rate control of a regular group of pictures and no reference pattern, rather than the
flat pattern (each frame reading the one before), changed nothing: at VBR 3 Mbit/s the two 1080p
clips of `docs/benchmarks/2026-12-16-vulkan-av1.md` came out the same byte for byte, still 1.05
and 1.11 MB for a 750 kB target.

## Rate control against the level

At 1080p30 and 3 Mbit/s, the default bitrate for that size and rate (VBR, peak 6 Mbit/s, level
4.0 at 12 Mbit/s), counting every second of the stream:

| Pictures | Rate control | Mean, Mbit/s | Most in a second |
|---|---|---|---|
| Grainy clip, 60 pictures | VBR | 4.4 | 5.7 |
| Grainy clip, 10 s through `pieria transcode` | VBR | 4.0 | 7.5 |
| Gradient under grain of 12 levels, 90 pictures | VBR | 6.1 | 7.4 |
| The same | CBR | 5.0 | 6.0 |
| Gradient under grain of 40 levels | VBR | 11.9 | 14.3 |
| The same | CBR | 11.6 | 13.2 |
| The same | CBR at 6 Mbit/s | 11.9 | 14.6 |
| Grey under noise of 40 levels | VBR | 1.4 | 2.7 |

Under the heaviest grain the driver keeps to no target, CBR as little as VBR, and the stream
passes level 4.0 by a fifth, though a constant quantizer index of 255 brings the same kind of
pictures down to 8 kbit/s: its rate control doesn't reach for the quantizers that would hold
the bitrate there. NVENC, on the grey under noise at 3 Mbit/s, came to 5.0 (VBR) and 4.0 (CBR).

## Main 10

Unlike H.265 Main 10 through Vulkan on the same driver (`vulkan-h265-encode.md`), P010 pictures
were read as 10-bit samples: the 10-bit clip decoded at 41.6 to 42.5 dB, as the 8-bit one did.

## Pieria's own decoders

Five of the streams (352 x 288 at 8 and 10 bits, 1080p `testsrc2`, `grain` and 10-bit
`gradients`) decoded through Pieria's Vulkan Video AV1 decoder and its NVDEC decoder on the
same GPU to the same bytes as libdav1d's output, every frame.
