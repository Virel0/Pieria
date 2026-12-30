# AV1 and VP9 to H.264 on an NVIDIA GPU, pictures kept there, 2026-12-28

`pieria transcode --api nvdec --encoder nvenc` copied every picture to host memory and back. Now AV1
and VP9 pictures stay on the GPU where they are only made smaller or taken from 10 bits to 8
(`docs/decisions/nvdec.md`). All four jobs take ffmpeg's time or a little less, but for one round of
twelve, in 58 to 65 % of its memory. Before, they took 1.01 to 1.9 times its time and up to 1.6 times
its memory.

## Method

An x86-64 machine (8 cores, 16 threads) with a discrete NVIDIA GPU, driver 580.196.07. Pieria is built
for `x86_64-unknown-linux-gnu`, release; ffmpeg is the distribution's 6.1.1. The clips are 30 s of
Sintel (Blender Foundation, CC BY), 1920x818 at 24 a second: AV1 at 10 bits and VP9 at 8. Every job
writes H.264 at 3 Mbit/s, constant rate, a keyframe every 6 s, without audio. ffmpeg keeps its
pictures on the GPU too (`-hwaccel cuda -hwaccel_output_format cuda`, `scale_cuda`, `h264_nvenc
-preset p4`). One process at a time, three rounds in turn; wall time and peak memory are
`/usr/bin/time`'s.

## Time and memory

| Job | Kept on the GPU | Before | ffmpeg |
|---|---|---|---|
| AV1 to 720 rows | 0.90 to 0.98 s, 156 MB | 1.72 to 1.73 s, 403 MB | 0.92 s, 255 MB |
| AV1 at its size | 1.15 s, 158 MB | 1.72 to 1.73 s, 407 MB | 1.17 s, 273 MB |
| VP9 to 720 rows | 0.90 s, 211 MB | 1.47 to 1.48 s, 449 MB | 0.93 s, 325 MB |
| VP9 at its size | 1.15 s, 213 MB | 1.19 s, 307 MB | 1.18 s, 342 MB |

Memory is the most of the three rounds. The first AV1 round took 0.98 s, the other two 0.90 and 0.91.
Processor time fell from 0.6 to 1.0 s to about 0.25 s, ffmpeg's being 0.3 s. VP9 at its own size gives
the same bytes as before; the others differ, their pictures being scaled or narrowed elsewhere.

VC-1 was measured later, with H.264 and H.265: `2026-12-28-transcode-nvidia-h264-h265.md`.

## Whose scaler is nearer the source

Each clip was encoded at a constant QP of 12 and compared with the source scaled in software by
ffmpeg 9.0.2, with its `area` and `bicubic` filters: SSIM of luma, mean of 720 pictures;
SSIM over all three planes gives the same order. No filter is
the right answer, so what counts is how the columns move together.

| Clip, rows | Shrunk | NVDEC | Pieria's shader | `scale_cuda` |
|---|---|---|---|---|
| VP9, 720 | 1.14 | 0.9964 / 0.9957 | 0.9963 / 0.9964 | 0.9948 / 0.9943 |
| VP9, 544 | 1.50 | 0.9958 / 0.9953 | 0.9959 / 0.9960 | 0.9941 / 0.9941 |
| VP9, 480 | 1.70 | 0.9956 / 0.9951 | 0.9957 / 0.9958 | 0.9938 / 0.9938 |
| VP9, 400 | 2.05 | 0.9954 / 0.9949 | 0.9954 / 0.9956 | 0.9929 / 0.9928 |
| VP9, 360 | 2.27 | 0.9949 / 0.9944 | 0.9952 / 0.9955 | 0.9925 / 0.9919 |
| VP9, 320 | 2.56 | 0.9937 / 0.9932 | 0.9949 / 0.9953 | 0.9919 / 0.9908 |
| VP9, 272 | 3.01 | 0.9910 / 0.9905 | 0.9946 / 0.9952 | 0.9904 / 0.9887 |
| VP9, 240 | 3.41 | 0.9877 / 0.9873 | 0.9944 / 0.9950 | 0.9888 / 0.9868 |
| VP9, 204 | 4.01 | 0.9938 / 0.9936 | 0.9941 / 0.9949 | 0.9862 / 0.9842 |
| VP9, 180 | 4.54 | 0.9934 / 0.9932 | 0.9939 / 0.9948 | 0.9841 / 0.9821 |
| AV1, 818 | 1 | 0.9954 | 0.9953 | 0.9951 |
| AV1, 720 | 1.14 | 0.9952 / 0.9947 | 0.9950 / 0.9951 | 0.9945 / 0.9942 |
| AV1, 480 | 1.70 | 0.9947 / 0.9943 | 0.9946 / 0.9947 | 0.9935 / 0.9937 |
| AV1, 408 | 2.00 | 0.9946 / 0.9941 | 0.9944 / 0.9945 | 0.9930 / 0.9930 |

The files' sizes differ by up to 31 % at this QP, `scale_cuda`'s being the smallest down to 408 rows,
so small gaps between columns say little. The fall between 2.27 and 3.41 is NVDEC's alone and is far
larger than the rest. So NVDEC makes pictures up to 2.25 times smaller, which takes 1080 rows to 480,
and the shader makes smaller ones, at the time in "Before".
