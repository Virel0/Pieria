### Fixed

- `pieria gpu-decode` and `pieria transcode` process each picture with its own sequence's matrix,
  transfer, range, chroma siting and HDR light when a stream changes them part way. The last
  pictures before the change, put out after it was read, took the new sequence's. Pictures through
  VA-API's own processing weren't affected.
- HDR light data of one sequence no longer counts for a following one that differs and has none.
