### Fixed

- `pieria remux` without video lists a segment's length as ffmpeg does where the codec's frame
  isn't the stream's: a segment's first frame counts as the stream's first lasts, and MP2 that
  ffmpeg names MP3 counts its frames as 1,152 samples, where MP3's hold 576 below 32 kHz.
