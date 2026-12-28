### Changed

- `remux` and `transcode` write the segments that a Matroska or MP4 file cut short still holds, finish
  their list and say where the file ends. They stopped with status 5 before. `probe`, `keyframes` and
  `packets` describe what such a file holds.
