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
  frames didn't change that. Superres frames keep their upscaled size, so they decode.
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
- **On the command line:** `pieria gpu-decode --api auto|vulkan|nvdec`. Pieria's default sends
  AV1 through NVDEC unless `--device` names a Vulkan device, and through Vulkan Video where
  NVDEC can't be used (no NVIDIA driver or device) or refuses the stream before any frame is
  written; H.264 and H.265 go through Vulkan Video. This is a default in the command, not in the
  libraries: a host chooses for itself.

Why: NVIDIA's Vulkan driver (580) fails inter frames of AV1 streams of eight tiles or more that
don't use `use_ref_frame_mvs`, and Pieria's Vulkan decoder stops there (gpu-av1-decode.md);
NVDEC decodes those streams on the same GPU, every frame as libdav1d does. NVDEC is NVIDIA's
fallback beside Vulkan Video (gpu-per-device.md). Using Pieria's own front end keeps one reading
of the stream on every path, already fuzzed, and keeps NVIDIA's parser, which reads untrusted
input in the driver's process, out of it. The header files used are NVIDIA's alone; the
repository's loader and CUDA headers are FFmpeg contributors' code and are neither read nor
used (written-from-specifications.md, nvenc.md).

Date: 2026-12-10
