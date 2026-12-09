### Added

- `pieria gpu-decode IN -o OUT [--device N]`: decodes an H.264 Annex B stream on a GPU through
  Vulkan Video and writes the pictures in output order as raw NV12, cropped, then prints a
  summary as JSON (device, profile, sizes, pictures, and the time decoding took). Exit status 4
  when no GPU here decodes the stream.
