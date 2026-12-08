### Fixed

- Loudness on ALAC in MP4 and Matroska is as fast on several threads as it was before those
  tracks decoded on the job's threads, and silence, loudness and conversion of them hold less
  memory: the frames' buffers no longer move between threads to be freed, and the decoded
  blocks reach the calling thread without a thread between that copied them again.
