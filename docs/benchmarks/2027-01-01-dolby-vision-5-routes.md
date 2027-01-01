# Dolby Vision profile 5 converted whole, 2027-01-01

`pieria transcode --dolby-vision 5` in a build with the feature, and ffmpeg's `libplacebo` filter
run as a black box, each decoding, converting and encoding on a low-power x86-64 machine: four
cores and an integrated GPU whose driver decodes H.265 through VA-API and not through Vulkan. Both
decode and encode through VA-API and convert on the Vulkan device.

The streams are synthetic: film turned into IPT-PQ-c2, coded with x265 in Main 10 and the full
range, with an RPU after each access unit whose luma has eight polynomial pieces. One has 480
pictures of 1920x1080, the other 240 of 3840x2160, both 24 a second.

## On the GPU, beside ffmpeg

The middle of three runs, the two taking turns. No run was more than 1 % from it.

| Source | Made | Pieria | ffmpeg | Pictures a second | Peak memory, Pieria | ffmpeg |
|---|---|---|---|---|---|---|
| 1080p | SDR, H.264, 1080p | 16.2 s | 19.6 s | 29.6 and 24.5 | 157 MB | 196 MB |
| 1080p | HDR10, H.265, 1080p | 11.6 s | 16.8 s | 41.4 and 28.6 | 187 MB | 226 MB |
| 4K | SDR, H.264, 1080p | 21.3 s | 22.3 s | 11.3 and 10.8 | 205 MB | 343 MB |
| 4K | HDR10, H.265, 4K | 19.8 s | 31.7 s | 12.1 and 7.6 | 463 MB | 558 MB |

ffmpeg's filter had its peak detection and dithering off, which Pieria doesn't do. Each encoder
kept its own default quantizer, so the sizes differ; the GPU's conversion is what takes the
time. ffmpeg's way of mapping the decoder's surfaces into Vulkan failed on this driver, so it
copied them through host memory, as Pieria does.

Where regression makes chroma, in every sample, the 4K source takes 27.6 s and the 1080p one 19.9 s (one
run each).

## The same colours

Over the 1080p stream's first 24 pictures, HDR10 from the GPU's pass through `gpu-decode`, before any
coding, is 61 dB from ffmpeg's by luma PSNR. Coded at `--qp 4` it is 49.8 to 50.2 dB on VA-API with either
pass, and 50.7 dB on average all on the processor. SDR is 29 to 31 dB from ffmpeg's on every route, as
the two don't tone-map alike; what Pieria's SDR is held to is its own reference
(`docs/decisions/dolby-vision-profile-5.md`).

## Is it live?

Films have 24 pictures a second. One or two runs each, but for the GPU's own at 1080 rows:

| Source to SDR | GPU's pass | VA-API, the pass on the processor | All on the processor |
|---|---|---|---|
| 1080p to 1080p | 29.6 | 32.0 | 20.4 |
| 1080p to 720p | 34.3 | | 33.5 |
| 4K to 1080p | 11.3 | 16.8 | 12.2 |
| 4K to 720p | 12.3 | 19.6 | 15.9 |

So on this machine a 1080p source plays live through the GPU. All on the processor it does at 720
rows, and at 1080 is 1.2 times too slow. 4K is live on no route: the GPU's pass is 2.1 times too slow
for 1080 rows, and the processor alone 2.0 times, or 1.5 for 720 rows. HDR10 in H.265 all on the
processor makes 8.9 pictures a second at 1080p, 2.7 times too slow.

The pass on the processor between VA-API's decoder and encoder comes nearest, as it converts after
scaling and the GPU converts before. It takes 35 s of processor time for the 4K source to the GPU's 15,
and is used only where there is no Vulkan device. Converting after scaling on the GPU, and copying
pictures out of the decoder on another thread, are what would bring 4K closer.
