### Changed

- `pieria transcode` on the processor takes 1 to 3 % less time for H.264 and H.265 sources: the
  encoder reads a picture of 8 bits that keeps its size where the decoder has it, and keeps the
  buffer of any other.
- `pieria-h264enc` takes pictures in a buffer handed over (`Encoder::push_owned`) or shared
  (`Encoder::push_shared`), with Cb and Cr in turns or apart, and `pieria-h264` and `pieria-hevc`
  let a frame's picture be kept for longer than the frame (`Frame::retain`).
