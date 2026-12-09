### Added

- `pieria gpu-encode`: encodes raw 8-bit 4:2:0 pictures (NV12, or yuv420p converted on the CPU)
  to H.264 on a GPU through Vulkan Video, a segment at a time: each segment of `--gop` pictures
  starts with the parameter sets and an IDR picture and decodes on its own. Constant QP, CBR or
  VBR and the driver's quality levels, where the driver offers them; the high-quality tuning
  mode where it takes it. Prints a summary as JSON (device, level, sizes, pictures, bytes, and
  the time encoding took). Exit status 4 when no GPU here can encode the settings.
