### Changed

- `pieria black-frames` measures each chosen frame on a thread of its own while the next are
  decoded, copies only the luma where the grey needs no more, and works out a tagged frame's
  R'G'B' grey a row at a time on several threads, with the same values bit for bit. H.265's
  sub-layer non-reference pictures of the highest sub-layer are left out of decoding where they
  can't be a second's last, as H.264's and MPEG-2's are, until a frame shows more sub-layers
  than the configuration allows.

### Fixed

- `pieria black-frames`: a leading picture of an open GOP left out before decoding, beside one
  the decoder left out, could leave a time waiting and move every later picture's time by a
  frame or two. It now takes a leading time as the decoder's does.
