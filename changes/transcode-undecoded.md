### Changed

- `pieria transcode` with `--api auto` decodes H.264, H.265 and AV1 on the processor where no GPU of
  the machine decodes them, and still encodes on the GPU, where it stopped with status 4 before. A
  VA-API encoder's driver scales the pictures and takes 10 bits to 8.
- `pieria-vaapi` processes pictures from host memory (`Vaapi::host_processor`).
