### Changed

- `transcode-source` with copied audio keeps up to 12 MiB of requested
  pages in memory to avoid fetching interleaved video and audio twice.
