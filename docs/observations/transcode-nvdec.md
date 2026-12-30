# NVDEC through `transcode`, as observed

`pieria transcode --api nvdec` was run on 2026-12-18 on the NVIDIA GPU of `nvdec-av1-decode.md`
(driver 580.196.07), the binary built for x86-64 against glibc, with `VK_DRIVER_FILES` naming
NVIDIA's driver alone and every interface and encoder named (`auto` wasn't run there). Outputs
were copied back and compared with ffmpeg 9.0.2 run as a black box on another machine: its
software decode of each source to raw pictures, compared in order with its `psnr` filter, and
`ffprobe`'s packet times. Timings are in `docs/benchmarks/2026-12-18-transcode-nvdec.md`.

## Inputs

- The repository's AV1 and VP9 files (`crates/pieria-cli/tests/files/av1-access-256x144.webm`,
  16 frames; `vp9-altref-256x144.webm` and `.mp4`, 24 frames with hidden frames in superframes;
  `vp9-pq-256x144.webm`, 4 frames at 10 bits, PQ).
- A public Advanced profile VC-1 sample that isn't in the repository: 1920x1080, 725
  frame-interlaced pictures at 25 a second (I, P and B), 29 s, with 5.1 DTS audio, in MPEG-TS,
  copied into Matroska by ffmpeg 9.0.2 (`-c copy`). It is the interlaced stream of
  `nvdec-vc1-decode.md`, which NVDEC decodes exactly.

The repository's own VC-1 files weren't decoded: `crates/pieria-probe/tests/files/make.sh` gives
their frames a picture type and filler, enough to probe and copy, and filler isn't handed to a
driver. `gpu-decode` says of the Advanced one that it holds no picture to decode.

## What ffmpeg writes for VC-1 in Matroska

The sample's transport stream gives each picture a presentation time and a decoding time. Its
first frames, in the order stored: an I picture shown at 0 and decoded at -40 ms, the next
anchor shown at 120 ms and decoded at 0, B pictures shown and decoded at 40 and 80 ms, the anchor
after them shown at 240 ms and decoded at 120 ms. In the Matroska copy the same frames carry 0, 40, 80,
120 and 160 ms: the decoding times, moved to start at 0, and the audio starts at 40 ms where it
started with the first picture. `ffprobe` reads those timestamps as decoding times (it lists
each anchor's presentation time as unknown), and ffmpeg's own transcode of the copy shows the
first picture with the first audio.

So a Matroska file written this way stores, for a stream with B pictures, times that never go
back and that run one frame ahead of the pictures: the picture at place n in output order is
shown at the timestamp of frame n + 1 in the file. Read as presentation times, frame by frame,
they would put each anchor before the B pictures it follows. A writer that stores presentation
times instead gives the same stream timestamps that go back at each B picture. `transcode`
tells the two apart by each anchor and the B pictures stored behind it and times VC-1's
pictures by their place (`docs/decisions/transcode.md`). No file with stored presentation times was at hand, so that
branch is checked by unit tests only.

## VC-1 through NVDEC

Every run: `--api nvdec`, H.264 at 8 Mbit/s (4 Mbit/s at 720 rows) with `--audio 1` to stereo
AAC, HLS with starts every 6 s unless said.

| Run | Result |
|---|---|
| HLS, NVENC | 5 segments, 725 pictures. Every picture's time equals the transport stream's presentation time, less its first (largest difference 0). Each segment starts with a key picture at its start (0.04 s for the first, then 6, 12, 18 and 24 s). 46.85 dB against ffmpeg's decode of the source, in 35.5 MB |
| HLS, Vulkan Video's encoder | the same times; 46.20 dB in 34.0 MB |
| Melete's ffmpeg command (`-hwaccel cuda`, `h264_nvenc` P4, ffmpeg 6.1.1) | 5 segments, 725 pictures at the same times from 0; 46.05 dB in 28.4 MB |
| HLS at `--height 720`, NVENC | 1280x720, the same times; 45.84 dB against ffmpeg's bicubic scale of its decode, in 18.0 MB |
| ffmpeg with `scale_cuda` to 720 rows | 43.59 dB against the same reference (its own scaler isn't bicubic), in 14.9 MB |
| One MP4 file, NVENC | 725 pictures, video and audio both from 0; 46.85 dB in 34.6 MB (ffmpeg: 46.05 dB in 27.7 MB) |
| Matroska with H.265 at QP 22, preset P6, the audio copied | 725 pictures, 46.64 dB in 29.4 MB; video and audio both start at 40 ms, as in the source |
| HLS with `--subtitles` (the repository's `burn.ass`) | 725 pictures at the same times; pictures 10 and 40, inside the script's lines, differ from the run without (26.8 and 28.5 dB), picture 100, after its last line, doesn't (50.0 dB) |
| HLS from segment 2 (`--from 2`) | 3 segments, 423 pictures where the run from the start has 426 |

**Sound against picture.** The first picture is at 40 ms on the file's timeline and the first
AAC frame 21.3 ms before it (1,024 samples of priming), as in ffmpeg's output, where they stand
at 0 and -21.3 ms: the sound starts with the first picture in both. Before the timestamps were
read as decoding times the pictures stood 40 ms early against the sound.

**Pieria spends more bits here.** Its outputs are 20 to 25 % larger than ffmpeg's at the same
target, which caps the rate (`-maxrate`, `-bufsize`), so the PSNR figures aren't like for like.

**A run from a later segment started three pictures late.** Reading started at the last
keyframe whose timestamp is at or before the segment's start. With decoding times stored, that
I picture is shown after the B pictures stored behind it, which lack their earlier anchor and
are skipped: segment 2 from `--from 2` started at 12.12 s, not 12.00 s, with 423 pictures in
its three segments against 426. `transcode` now starts such a run at the keyframe before
(`docs/decisions/transcode.md`); that was checked on built streams without a GPU and not run
again on this sample. The run's first audio frame stood 29 ms earlier than in the run from the
start, which is how every later run places its sound, whatever the codec: its AAC frames are
counted from the segment's start, not from the stream's.

## AV1 and VP9 through NVDEC

| Run | Result |
|---|---|
| The GPU tests `transcodes_through_nvdec_at_the_files_times` and `scales_nvdecs_pictures_before_encoding` | passed: every picture once, at its file's time, each segment from the first picture at or after its start, also scaled |
| The GPU test `processed_pictures_keep_their_tags_and_ask_for_bitmaps_by_them` | passed |
| HLS, two segments from 0 and 0.5 s, QP 12, Vulkan Video's encoder | AV1: 13 and 3 pictures, 53.19 dB; VP9: 12 and 12, 53.26 dB |
| The same with NVENC at 2 Mbit/s | 53.77 dB and 53.66 dB |
| One MP4 file, from WebM and from MP4 | 53.04 dB (AV1), 53.07 dB (VP9, both containers) |
| `--height 108` | 192x108, 45.98 dB and 45.88 dB against ffmpeg's bicubic scale; each file byte for byte what `--api vulkan` makes |
| `--subtitles` | each file byte for byte what `--api vulkan` makes |
| `--tonemap sdr` from PQ | 4 pictures tagged BT.709, byte for byte what `--api vulkan` makes |
| 10-bit PQ to AV1 at 10 bits | 4 pictures tagged BT.2020, PQ; 53.40 dB at 10 bits |
| 10-bit PQ to H.264 | 4 pictures at 8 bits, through the shader |
| H.264 with `--api nvdec` | refused, status 4: NVDEC decoded only AV1, VC-1 and VP9 in Pieria then (since 2026-12-28 H.264 and H.265 too, `nvdec-h264-h265-decode.md`) |

So NVDEC's pictures, taken through host memory into the shader, come out as Vulkan Video's
decoders' do: the encoded files are identical where both decode the stream.

## What wasn't covered

`auto` wasn't run on the NVIDIA machine, where every interface is named: its choice of NVDEC
for VC-1 is checked by unit tests. The Simple and Main profiles weren't transcoded
(`nvdec-vc1-decode.md` has what NVDEC makes of them). No VC-1 file with stored presentation
times, and none without B pictures, was run.
