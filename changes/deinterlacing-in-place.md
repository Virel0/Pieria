### Changed

- `transcode --deinterlace marked` makes an interlaced H.264 picture whole from where the decoder has it, a
  line at a time as the scaler asks for it, instead of copying it first, and measures movement in fewer
  passes. On a low-power x86-64 machine with four cores a 1080i job takes 7 % less time to 720 rows and 4 %
  less at its own size (`docs/benchmarks/2027-01-02-deinterlacing-in-place.md`). Files are the same.
- Scaling video to less than about half its size on the processor takes a fifth to a quarter less time a
  picture, and from 1080 to 720 rows 15 % less on x86-64. Files are the same.
