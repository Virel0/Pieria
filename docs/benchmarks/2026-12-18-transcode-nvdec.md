# `transcode` through NVDEC against ffmpeg, 2026-12-18

`pieria transcode --api nvdec` against the ffmpeg command Melete runs for the same job, on one
NVIDIA GPU. In short: VC-1 without processing takes ffmpeg's time and less memory with NVENC
(1.66 s against 1.69 s for 29 s of 1080i, 299 MB against 308 MB). With scaling to 720 rows it
is slower and heavier (2.20 s against 1.70 s, 408 to 411 MB against 260 MB), which misses the speed
rule (`docs/decisions/speed-and-memory.md`): each picture leaves the GPU and goes back to be
scaled, where ffmpeg keeps it there.

## Method

**Machine.** The x86-64 machine (8 cores, 16 threads) and discrete NVIDIA GPU of
`2026-12-13-nvenc-hevc-av1.md`, driver 580.196.07, Vulkan with `VK_DRIVER_FILES` naming NVIDIA's
driver alone. Pieria built for `x86_64-unknown-linux-gnu`, release, in `rust:1.99-slim-trixie`.
ffmpeg is the distribution's 6.1.1, the one build there with NVDEC and NVENC, at its default
threads. One GPU process at a time; the machine's load was under 1.0 and no other ffmpeg ran.

**Inputs.** A public Advanced profile VC-1 sample (1920x1080, 725 frame-interlaced pictures,
29 s, 5.1 DTS audio) in Matroska, and two synthetic 1920x1080 streams of 900 pictures at 30 a
second with AC-3 stereo, made with ffmpeg 9.0.2 from `testsrc2` and `sine`: AV1 (libsvtav1,
6 Mbit/s) and VP9 (libvpx, 6 Mbit/s).

**Commands.** Pieria: `transcode --video 0 --audio 1 --codec h264 --bitrate B --api nvdec
--encoder nvenc|vulkan`, with `--starts` every 6 s for HLS or `--format mp4`, and `--height 720`
for the scaled runs. ffmpeg, as Melete builds its HLS run: `-hwaccel cuda
-hwaccel_output_format cuda -i file:IN -map 0:0 -map 0:1 -sn -dn -max_muxing_queue_size 2048
[-vf scale_cuda=w=-2:h=720:format=nv12] -c:v h264_nvenc -preset p4 -forced-idr 1 -profile:v
high -b:v B -maxrate B -bufsize 16M -force_key_frames expr:gte(t,n_forced*6) -c:a aac -ac 2
-b:a 192k -avoid_negative_ts disabled -hls_segment_options avoid_negative_ts=disabled -f hls
-hls_time 6 -hls_list_size 0 -hls_segment_type mpegts`; for one MP4 file, `-movflags +faststart
-f mp4` in place of the HLS options; for the Matroska copy, as Melete builds it, software
decoding and `-map 0:0 -map 0:a? -map 0:s? -map 0:t? -c copy -c:v hevc_nvenc -preset p6 -tune
hq -rc vbr -cq 22 -b:v 0 -spatial_aq 1`, against Pieria's `--format mkv --codec h265 --qp 22
--preset p6` (constant QP, so not the same rate control). B is 8 Mbit/s for VC-1 and 6 Mbit/s
for the others, half that at 720 rows.

Wall time, processor time (user plus system) and peak memory are `/usr/bin/time`'s for the
whole command, three runs each, lowest to highest.

## VC-1, 725 pictures

| Job | Command | Wall (s) | Processor (s) | Peak memory (MB) |
|---|---|---|---|---|
| HLS, 1080 rows | Pieria, NVENC | 1.66 to 1.74 | 1.17 to 1.26 | 299 |
| | Pieria, Vulkan Video's encoder | 1.66 to 1.67 | 1.16 to 1.19 | 364 |
| | ffmpeg | 1.69 to 1.75 | 0.67 to 0.68 | 308 |
| HLS, 720 rows | Pieria, NVENC | 2.20 | 1.17 | 408 to 411 |
| | Pieria, Vulkan Video's encoder | 2.20 | 1.11 to 1.13 | 339 to 340 |
| | ffmpeg | 1.70 | 0.67 to 0.68 | 260 |
| One MP4 file | Pieria, NVENC | 1.66 | 1.15 to 1.17 | 288 |
| | ffmpeg | 1.69 | 0.67 to 0.69 | 296 |
| Matroska, H.265 | Pieria, NVENC | 3.91 | 4.28 to 4.30 | 302 to 303 |
| | ffmpeg | 3.93 to 3.94 | 3.26 to 3.35 | 327 |

Decoding alone (`gpu-decode --api nvdec`, output discarded) took 1.41 s, 1.17 s of it decoding
(621 pictures a second). With subtitles burned in at 1080 rows, one run: 2.45 s, 489 MB. One
earlier ffmpeg run at 720 rows took 4.70 s, the first to use `scale_cuda` since the machine
started; it is left out.

Pieria's processor time is higher because the audio is decoded and encoded by its own code and
each picture is copied through host memory.

## Where the time goes with processing

AV1 and VP9, 900 pictures each, HLS at 6 Mbit/s (3 Mbit/s at 720 rows), Vulkan Video's encoder
unless said; wall seconds, then peak memory in MB:

| Route | AV1 | VP9 |
|---|---|---|
| NVDEC, 1080 rows | 1.66 to 1.73; 341 to 342 | 1.53 to 1.66; 391 |
| NVDEC, 1080 rows, NVENC | 1.65; 275 | 1.65 to 1.66; 327 to 328 |
| Vulkan Video's decoder, 1080 rows | 1.33; 259 to 260 | 1.32; 257 |
| ffmpeg, 1080 rows | 1.68; 299 to 300 | 1.68 to 1.69; 366 |
| NVDEC, 720 rows | 1.93 to 1.98; 325 to 328 | 1.93 to 1.94; 374 to 377 |
| Vulkan Video's decoder, 720 rows | 0.78; 231 to 232 | 0.77; 228 to 229 |
| ffmpeg, 720 rows | 1.18 to 1.19; 249 | 0.93; 318 |
| `gpu-decode --api nvdec`, output discarded | 1.15; 138 | 1.15; 186 |
| `gpu-decode --api vulkan`, output discarded | 0.80 to 0.81; 182 to 183 | 0.86 to 0.87; 181 to 182 |

- Scaling makes the other routes faster, as the encoder gets fewer samples: Vulkan Video's
  decoder goes from 1.33 s to 0.78 s and ffmpeg from 1.68 s to 1.18 s. Through NVDEC it gets
  slower, 1.66 s to 1.93 s, and for VC-1 2.20 s against 1.66 s: 0.54 s over 725 pictures,
  0.74 ms a picture, for the copy into the shader's device, the shader, and the copy back,
  one picture at a time on the decoding thread.
- Decoding through NVDEC with each picture copied out to host memory takes 1.15 s for either
  codec, 0.19 s of it opening the decoder: 1.07 ms a 1080-row picture, where Vulkan Video's
  decoders, which also hand pictures to the host, take 0.80 to 0.87 s for the whole run.
- Opening the processor cost 0.28 s more than a run without processing (0.69 s against 0.40 s
  on the 16-frame AV1 file) while it asked every driver for its capabilities to find its
  device; listing the devices of the instance it opens anyway brought that to 0.03 s (0.44 s).

## What this means for the choice of route

The host copy was chosen for what it leaves alone: no new `unsafe`, NVDEC's copy out and the
processor for host pictures as they were, and files identical to the Vulkan route's
(`docs/observations/transcode-nvdec.md`). It costs what the table shows. Sharing memory between
CUDA and Vulkan wasn't built or timed: it needs Vulkan memory exported from the processor's
device and imported through CUDA calls `pieria-nvenc` doesn't declare today (it loads eleven,
none for external memory), new `unsafe` in two crates that would have had to run first on the
one machine it can run on. The figures bound what it could gain for VC-1 at 720 rows: at most
the 0.54 s processing adds, if the copy out to the host stays, which would bring 2.20 s to
1.66 s, about ffmpeg's 1.70 s; more only with the picture kept on the GPU from the decoder on.
