### Added

- `transcode --deinterlace marked`, and `transcode-source` with it, make whole pictures of the
  interlaced frames of H.264, MPEG-2, MPEG-4 Part 2 and VC-1, as old television and DVDs have them.
  Still places and channel logos keep all their lines, film stored as interlaced comes back frame by frame, and frames
  that are whole already stay as they are. Streams that can't be interlaced are still decoded on the GPU.
  Without the option nothing changes.
- The probe's report says whether an H.264 stream can hold nothing but whole frames (`frames_only`).
