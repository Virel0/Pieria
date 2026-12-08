### Changed

- Jobs on native FLAC files (silence, loudness, conversion) decode its frames on the job's
  threads, as they did FLAC in Ogg and WavPack files, with the same results as on one thread.
