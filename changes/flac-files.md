### Added

- `pieria-flac` reads FLAC files: `read` lists the metadata blocks after STREAMINFO by type and
  place, and `each_block` decodes every frame, skipping and counting bytes that aren't frames,
  and checks the audio against STREAMINFO's MD5 if asked. Its `flac_decode` example writes a file's
  audio as raw 32-bit PCM, as `ffmpeg -f s32le` does.
