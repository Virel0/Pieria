# AV1 no GPU decodes, encoded on one that encodes, 2026-12-27

`pieria transcode --api auto --encoder auto --height 720` of AV1, on a machine whose GPU encodes H.264
and doesn't decode AV1. The job ended with status 4 before. It takes 5.7 s now, against 4.9 s for
ffmpeg's: 16 % longer, with 18 % more processor time and 9 % less memory.

## Method

**Machine.** The low-power x86-64 machine (4 cores) of `docs/observations/vaapi-encode.md`, whose
integrated GPU encodes and scales through the iHD driver 26.3.5. Pieria built for
`x86_64-unknown-linux-gnu`, release, in `rust:1.99-slim-trixie`. One job ran at a time.

**Job.** 30 s of AV1, 1920x818 at 10 bits, 720 pictures, with AC-3 sound, to H.264 at 1690x720 and 8
bits, at a constant 3 Mbit/s, and stereo AAC at 192 kbit/s, in MPEG-TS segments of 6 s. ffmpeg
decodes on the processor too, takes the pictures to NV12, uploads them (`format=nv12,hwupload`), and
scales and encodes through VA-API (`scale_vaapi`, `h264_vaapi`). In the last row everything is on
the processor, for ffmpeg with libx264.

**Figures.** Medians of three runs, five for the way chosen, Pieria's and ffmpeg's in turns. The
memory is the peak. SSIM is against the source scaled down, and was 0.9919 for ffmpeg on the GPU.
Every run wrote the same number of pictures.

## Ways

| Pictures are scaled | Wall (s) | ffmpeg | Processor (s) | ffmpeg | Peak (MiB) | ffmpeg | SSIM |
|---|---:|---:|---:|---:|---:|---:|---:|
| by the encoder's VA-API driver, copied up at 8 bits (chosen) | 5.66 | 4.90 | 19.0 | 16.0 | 171 | 188 | 0.9920 |
| the same, copied up at 10 bits | 6.78 | 4.94 | 20.3 | 16.1 | 166 | 188 | 0.9921 |
| on the processor | 6.77 | 4.91 | 20.7 | 16.1 | 155 | 187 | 0.9923 |
| by the picture shader, through Vulkan | 7.28 | 4.92 | 26.0 | 16.2 | 167 | 189 | 0.9924 |
| on the processor, and encoded there | 11.96 | 11.04 | 46.8 | 42.4 | 193 | 361 | |

The five walls of the way chosen were 5.65 to 5.70 s, and ffmpeg's 4.88 to 4.94.

## What is left

- **Decoding** alone takes 3.9 s and 14.4 s of processor time, against 2.7 s and 6.3 s in ffmpeg.
  That is more than the whole gap.
- **Copying up** takes 3.0 ms a picture at 8 bits, of which the driver's mapping and unmapping of
  the surface are 1.8. At 10 bits it takes 4.6 ms, 3.3 of them mapping and unmapping. The decoder's
  threads run short of work meanwhile, as the thread that feeds them does the copying.
- Copying on a thread of its own took 5.7 to 6.0 s with 1.9 s more processor time, so it isn't done.
- `vaPutImage` from an image of Pieria's took 4.2 ms a picture for the call alone at 10 bits, and
  surfaces asked for in linear layout were no faster to map.
