### Changed

- `pieria-gpu`: the picture shader scales in two passes, across then down, through an
  intermediate buffer, reads the input's planes through gathers, and shapes its workgroups per
  GPU. On a low-power Intel integrated GPU it is 3.5 to 12 times faster (1080p PQ to 720p SDR:
  33 to 6.5 ms a picture), and `pieria gpu-decode` with scaling and tone mapping is faster than
  ffmpeg there. Output is unchanged within the existing test tolerances. The intermediate
  takes up to 32 MiB of GPU memory, with larger pictures done in bands.
