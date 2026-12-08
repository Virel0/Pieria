### Changed

- Jobs on ALAC in MP4 and Matroska (silence, loudness, conversion) decode its frames on the
  job's threads, as they did FLAC and WavPack files, with the same results as on one thread.
