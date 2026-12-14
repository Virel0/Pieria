Decision: The video jobs that decode H.264 on a GPU take Pieria's own H.264 decoder on the
processor (`h264-cpu-decoder.md`) as one more interface, `cpu`, beside `vulkan`, `vaapi` and
`nvdec`: `pieria gpu-decode`, `trickplay`, `black-frames` and `transcode`. It sits behind the
interface the GPU decoders share (`gpu_decode/cpu.rs`), so each job feeds it, times its pictures
and handles them as it does a GPU's.

- **Choosing it:** `--api cpu` decodes H.264 on the processor whatever GPUs the machine has; any
  other codec is refused with status 4 (MPEG-2, which `trickplay` and `black-frames` always
  decode on the processor, is unchanged). With `--api auto`, the default, an H.264 stream with no
  `--device` goes to the processor only where the machine has no GPU interface at all: no render
  node in the system's device files, no NVIDIA library for NVDEC (`libcuda.so.1` and
  `libnvcuvid.so.1` don't load), and no Vulkan device listing a video decoding operation. They
  are asked in that order, the cheapest first, and only until one is found, so on a Linux
  machine with a GPU the answer is a directory listing and `auto` chooses as before. The choice
  is made before decoding starts: a GPU that fails part way never hands a stream to the
  processor, as VA-API never takes over from Vulkan Video (`gpu-vaapi.md`).
- **What it refuses:** what `pieria-h264` refuses, as the first picture needing it begins: field
  pictures (PAFF), MBAFF frames, profiles other than Baseline, Main and High, formats other than
  4:2:0 at 8 bits, slice groups, data partitioning, SP and SI slices. The status is 4, as the
  GPU path gives for what it doesn't decode, and no picture is written for such a stream's
  pictures: a stream refused at its first picture writes nothing.
- **Output:** the GPU path's. Each frame is NV12, cropped, in output order, with the tag of the
  unit its first slice came in, so `gpu-decode` writes the same bytes (raw or YUV4MPEG2), and
  `trickplay`, `black-frames` and `transcode` time and use pictures as they use a GPU's. The
  summary's `api` and the jobs' `decoder` say `cpu`; `gpu-decode`'s `device` says `processor`,
  its setup time is 0, and its format (profile, level, sizes, `interlaced`) is the first
  picture's sequence's, worked out as the GPU path works it out. Its stats are the GPU path's
  counters; the decoder's own damaged slices and concealed macroblocks aren't in the summary.
- **Threads:** pictures decode on as many threads as the machine has cores free, or on
  `--threads` in `trickplay` and `black-frames`; `black-frames` then measures on one thread, as
  for MPEG-2, whose decoding threads already keep the processors busy.
- **Processing** (`--scale`, `--depth`, `--matrix`, `--tonemap`, subtitles; `transcode`'s
  `--height` and a depth change) happens only in Vulkan Video's decoders, so `--api cpu` with it
  is refused with status 2, as `--api vaapi` is, and `auto` with it chooses Vulkan Video as
  before.
- **Encoding after it** (`transcode --encoder auto`): no GPU decoded the stream, so the encoder
  goes on one GPU, the one `--device` numbers or the first: Vulkan Video on that Vulkan device,
  then VA-API on the render node of the same GPU; without Vulkan devices, VA-API on that render
  node. No GPU at all is status 4.

Why: Melete runs on servers with no GPU that decodes H.264, or none at all, and the processor's
decoder decodes every stream at hand bit for bit as ffmpeg's decoder does (decided 2026-12-12).
Behind the same interface, each job's timing, read-ahead, scaling, grey and JPEG code stay the
ones checked against ffmpeg for the GPU path. A machine with a GPU keeps the GPU path: its
choices and the owner's routing rules (`gpu-per-device.md`, `nvdec.md`) don't change, and a GPU
that fails is reported rather than covered by a slower path. Refusing what the decoder doesn't do
yet is better than wrong pictures: Melete falls back to ffmpeg for those files, as it does today
where no GPU decodes them.

Checked: `gpu-decode --api cpu` writes every frame of the 13 streams of `pieria-h264`, the GPU
decoders' two H.264 streams and `pieria-cli`'s H.264 stream as an elementary stream, in Matroska
and in MP4 (18 inputs), byte for byte as `pieria-h264` decodes the stream alone and, by CRC-32, as
ffmpeg's decoder does (the files the GPU path's tests check against); YUV4MPEG2 output is the
GPU path's writer's, byte for byte. Three MBAFF streams and a stream whose first slice is made
a field picture are refused with status 4 and nothing written. `trickplay
--api cpu` takes the keyframes ffmpeg takes from the cut MP4 file (its recorded times), and its
sheets from the Matroska and MP4 files are byte for byte those made from `pieria-h264`'s own
pictures; `black-frames --api cpu` gives every second of four windows of an H.264 file what
ffmpeg's `blackframe` gave, on one thread and on three; `transcode`'s decoding hands on every
picture as ffmpeg's decoder does, at its file's time. On a machine with no GPU interface, `auto`
chose the processor and the existing tests that accept either a GPU's result or status 4 now
check the processor's result.

Speed, on a 300-second 1080p High H.264 file made from `testsrc2` (B-frames, a keyframe every 4
s), on a 16-core aarch64 machine against ffmpeg 9.0 with its default threads, median of three runs
after one: `trickplay --width 320 --interval 10` took 0.27 s to ffmpeg's 0.44 s (0.87 s of CPU
to 0.55 s, peak 75 MiB to 77 MiB); `black-frames` over a 60-second window took 1.96 s to 0.56 s
(8.1 s of CPU to 4.9 s, peak 75 MiB to 148 MiB), and over the whole file 9.9 s to 2.4 s. Black
frames on the processor are slower than ffmpeg's: the speed rule (`speed-and-memory.md`) isn't
met there yet, and `auto` uses it only where the job otherwise fails with status 4.

Date: 2026-12-13
