### Added

- AV1 decoding on NVIDIA GPUs through NVDEC (`pieria_nvenc::nvdec::Av1Decoder`): Main profile
  streams as NV12 (8-bit) or P010 (10-bit), with the same front end and film grain policy as the
  Vulkan Video decoder, checked frame by frame against ffmpeg's libdav1d decoder. It decodes the
  streams of eight tiles or more whose inter frames NVIDIA's Vulkan driver fails.
- `pieria gpu-decode --api auto|vulkan|nvdec`: by default Vulkan Video first, and NVDEC takes an
  AV1 stream over where Vulkan Video can't decode it or fails partway, going on from the frames
  already written (`redecoded_frames` in the summary).
