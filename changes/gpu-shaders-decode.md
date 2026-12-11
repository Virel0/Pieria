### Added

- `pieria-gpu`: `set_process` on the Vulkan Video decoders puts each decoded picture through
  the picture shader on its way out, without it leaving the GPU in between, and `shader_time`
  gives the GPU's time in the shader.
- `pieria gpu-decode` takes `--scale WxH`, `--filter bilinear|bicubic`, `--depth 8|10`,
  `--matrix bt709|bt601` and `--tonemap sdr|N` (through Vulkan Video only), reading the
  stream's colour description, chroma siting and HDR light (SEI messages, AV1 metadata OBUs)
  as it goes; its summary gives the output's size and the shader's time.
- `pieria-headers`: `hdr` reads mastering display and content light level metadata from SEI
  messages and AV1 metadata OBUs.
