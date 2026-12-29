# NVDEC's pictures kept in CUDA memory, as observed

Seen on 2026-12-28 on the NVIDIA GPU of `nvdec-av1-decode.md`, driver 580.196.07, with the tests in
`crates/pieria-nvenc/tests/kept.rs` (each needs the GPU, so they are run by hand).

- **10-bit AV1 comes only as P016.** `cuvidGetDecoderCaps` says the GPU decodes it, and its
  `nOutputFormatMask` has no bit for NV12. 10-bit VP9 wasn't asked for as NV12.
- **A copy between two places on the GPU returns before it is done.** The CUDA reference says a copy
  from device memory to device memory isn't waited for. Pieria waits with `cuStreamSynchronize`
  before it unmaps the surface.
- **Copied pictures are the ones read out.** For the AV1 and VP9 test streams, 8 and 10 bits, every
  picture held at once in CUDA memory equals the one the decoder copies to host memory. Encoded
  from there by NVENC, they give the same bytes as encoded from host memory.
- **10 bits to 8 on the GPU round as the shader does.** Every sample of the 10-bit AV1 and VP9 test
  streams is (n + 2) >> 2, at most 255.
- **NVDEC's scaler loses detail past half the size.** Its pictures compare well at 1/2 and at 1/4,
  and worse between: worst of the sizes tried at 1/3.4
  (`docs/benchmarks/2026-12-28-transcode-nvidia-kept.md`).
