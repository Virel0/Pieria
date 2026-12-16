# Decoding VP9 through NVDEC, as observed

`pieria gpu-decode --api nvdec` was run on 2026-12-16 on an NVIDIA GPU with driver 580.196.07,
the binary built for x86-64 against glibc, with the streams and the comparison of
`vaapi-vp9-decode.md`.

`CUVIDVP9PICPARAMS`'s fields are named and not described in `dynlink_cuviddec.h`, so Pieria fills
them as their names say (`docs/decisions/gpu-vp9-decode.md`). Every frame NVDEC decoded matched
ffmpeg's software decoder, which bears that reading out:

| Streams | Frames | Exact |
|---|---|---|
| The 17 IVF streams of `vaapi-vp9-decode.md` other than the 16x16 one | 1,220 | 1,220 |
| From WebM (8-bit, 10-bit) | 60 + 30 | 90 |

This covers hidden frames in superframes, profile 2 at 10 bits, odd sizes, lossless, every
frame a key frame, segmentation, error resilient frames, `-frame-parallel 0`, and tile columns
and rows. The 16x16 stream was refused before the decoder was made (exit status 4): NVDEC's
smallest VP9 frame there is 128x128. No run reported an error or dropped a frame, and the
health check before and after each batch found nothing.

## Size and format changes at key frames

After review, the decoder is made again at a key frame of another size, bit depth or profile.
Every stream above was run again on 2026-12-16 with that build, every frame exact again, and so
was the joined stream of `vaapi-vp9-decode.md` without its 16x16 part: 352x288, 1280x720,
640x360 at 10 bits, 321x241 at 8 and at 10 bits, 210 frames and four new decoders, all exact.
The health check before and after each batch found nothing.

## Speed

The 600-frame 1920x1080 stream, three times, output discarded: 0.91 to 0.99 s wall, 0.41 to
0.49 s of CPU, 186 MB peak memory (most of it the CUDA context). ffmpeg wasn't run on that
machine; on the VA-API machine its software decode of the same stream took 2.84 to 3.25 s
(`vaapi-vp9-decode.md`).
