### Added

- `pieria-headers`: H.264's decoded picture buffer for GPU decoding (`h264::Dpb`): a slot for
  each picture, reference picture marking with memory management operations, frames inferred
  for gaps in `frame_num`, and output in order; the buffer's size from the VUI or the level
  (`h264::dpb_frames`, `h264::slot_count`).
