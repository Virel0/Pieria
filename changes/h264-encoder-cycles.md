### Changed

- The H.264 encoder on the processor does the same work in fewer cycles: bounds are asked once for
  a block's lines, predictions and planes of samples at half places are made where they are kept,
  and three loops are built better for x86-64. On a low-power x86-64 machine with four cores
  `transcode --encoder cpu` takes 4 to 6 % less time for 1080-line video to 720 rows, and a 1080i
  job made whole 9.73 s where ffmpeg takes 9.81
  (`docs/benchmarks/2027-01-02-h264-cpu-encoder-cycles.md`). Files are the same.
