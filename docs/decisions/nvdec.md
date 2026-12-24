Decision: NVIDIA GPUs also decode AV1 through NVDEC, NVIDIA's own decoding interface, in the
`pieria-nvenc` crate beside NVENC. Its bindings are translated by hand from one NVIDIA-authored
file, `include/ffnvcodec/dynlink_cuviddec.h` of nv-codec-headers at tag n12.1.14.1 (NVDEC API
12.1, the release the NVENC bindings name), MIT-licensed with NVIDIA's notice kept in the Rust
file; only the decoder's calls and structures Pieria uses are translated, their sizes, field
offsets and bit fields checked against the header as a C compiler lays it out. NVIDIA's own
parser (`cuvidCreateVideoParser`, in `dynlink_nvcuvid.h`) isn't used: Pieria's AV1 front end
(`pieria_gpu::decode::av1::Stream`, gpu-av1-decode.md) reads the stream and fills NVDEC's
picture parameters, as it fills Vulkan's. `libnvcuvid.so.1` is loaded at run time with
`libloading`, beside `libcuda.so.1`, whose calls are those NVENC declares plus
`cuDeviceGetName`, from NVIDIA's public CUDA Driver API reference.

- **What is decoded:** what the Vulkan path decodes (the Main profile, 4:2:0, 8 bits as NV12 and
  10 bits as P010, odd sizes with their chroma rounded up), where `cuvidGetDecoderCaps` says the
  GPU decodes it and puts it out as NV12 or P016. Film grain is never added and is counted in
  `grain_left_out`, as on the Vulkan path, so the two put out the same frames.
- **Sizes:** the decoder is created for the first frame's size (rounded up to even), and a frame
  of another size is refused with the reason (exit status 4 from the command line): NVDEC puts
  out a frame smaller than its surfaces scaled up to them, and `cuvidReconfigureDecoder` between
  frames didn't change that. Superres frames keep their upscaled size, so they decode. A frame
  of another profile or bit depth than the first is refused too, and a first frame outside the
  device's smallest and largest sizes before any decoder is made, and a frame of an odd width or
  height: NVIDIA's driver decoded those otherwise than libdav1d, given the odd size or the even
  one; Vulkan Video decodes them, so with the default routing they never reach NVDEC.
- **What a decode is given:** the frame's OBUs from its frame header to its last tile, with each
  tile's first byte and the byte after its last; the picture buffer slot as the surface; the
  surface of every one of AV1's eight reference slots in `ref_frame_map`; each reference's
  surface, `FrameWidth` and `FrameHeight`; the primary reference frame's surface, or 0xFF for
  none; `FrameRestorationType` for each plane; and CDEF secondary strengths as coded. Each is
  how NVIDIA's driver decoded frames as libdav1d did, and the header's comments allow other
  readings (docs/observations/nvdec-av1-decode.md).
- **Decode status:** the status of each decode is read with `cuvidGetDecodeStatus` once a later
  frame has been copied out, and before a surface is decoded into again; one that isn't success
  stops the decoder with an error (exit status 5), as the Vulkan path stops at a failed result
  status query.
- **Untrusted input:** before a frame reaches the driver, its slot, references and reference
  slots are checked against the decoder's nine surfaces, its size against the decoder's and
  the device's smallest, and its tiles against AV1's 64 columns and rows, the frame's layout and
  its bitstream. What the driver hands back is checked: the decoder handle, each mapped
  surface's address and row pitch, and every status. The checks are fuzzed (`nvdec_av1`).
- **Routing (owner, 2026-12-10): Vulkan Video first, NVDEC as the fallback.** `pieria
  gpu-decode --api auto` (the default) decodes through Vulkan Video. Where Vulkan Video stops
  partway on AV1 because the driver failed a frame (a failed result status query, a failed
  Vulkan call or a timeout, exit status 5), the stream is decoded again from its start through
  NVDEC on the first CUDA device, and the frames already written are passed over, so the output
  goes on where it stopped: both paths put out every frame as libdav1d does. NVDEC also takes an
  AV1 stream over where Vulkan Video can't decode it at all (no Vulkan, or the stream refused)
  before any frame is written. The summary counts the frames decoded again
  (`redecoded_frames`). `--api vulkan`, `--api vaapi`, `--api nvdec` and `--api cpu`
  (`h264-cpu-path.md`, `hevc-cpu-path.md`, `av1-cpu-path.md`) use one interface only.
  H.264 and H.265 go through
  Vulkan Video, or through VA-API where `auto` chooses it before decoding starts (gpu-vaapi.md);
  NVDEC never takes them over.

VC-1 is decoded through NVDEC too, when `--api nvdec` asks, and in `pieria transcode` under
`auto` for its Advanced profile (`gpu-vc1-decode.md`, `transcode.md`). AV1 frames carry the tag
of the temporal unit that shows them, as VC-1's and VP9's pictures carry theirs, which
`pieria transcode` times them by.

Why: NVIDIA's Vulkan driver (580) fails inter frames of AV1 streams of eight tiles or more that
don't use `use_ref_frame_mvs`, and Pieria's Vulkan decoder stops there (gpu-av1-decode.md);
NVDEC decodes those streams on the same GPU, every frame as libdav1d does. Vulkan Video stays
first, with NVDEC as NVIDIA's fallback, as gpu-per-device.md decides; decoding again from the
start costs the frames before the failure once more, and keeps the output whole without a seam.
Using Pieria's own front end keeps one reading
of the stream on every path, already fuzzed, and keeps NVIDIA's parser, which reads untrusted
input in the driver's process, out of it. The header files used are NVIDIA's alone; the
repository's loader and CUDA headers are FFmpeg contributors' code and are neither read nor
used (written-from-specifications.md, nvenc.md).

Date: 2026-12-10
