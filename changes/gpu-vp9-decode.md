### Added

- VP9 decoding on GPUs, for `pieria gpu-decode` with `--api vaapi` or `--api nvdec`: profile 0,
  and profile 2 at 10 bits, from IVF and from Matroska, WebM and MP4. `auto` doesn't choose an
  interface for VP9 yet, as Pieria has no Vulkan Video VP9 decoder.
