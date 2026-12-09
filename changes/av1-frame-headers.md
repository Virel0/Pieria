### Added

- `pieria-headers`: AV1 frame headers in full (`av1::parse_frame_header`): frame types,
  `show_existing_frame`, references sent or set from short signaling, sizes with superres and
  from references, tiles, quantization, segmentation, delta quantizers and loop filters, loop
  filter, CDEF, loop restoration, skip mode, global motion and film grain, with what each frame
  inherits from its primary reference frame; and the eight reference slots (`av1::Refs`).
