### Added

- Decoding MPEG-2 video on the processor (`pieria-mpeg2`), written from ITU-T H.262: Main and
  4:2:2 profiles, field and frame pictures, every prediction type, with Annex A's exact inverse
  DCT, damaged slices concealed, and a picture's rows decoded on several threads.
- `pieria decode IN -o OUT [--threads N]`: MPEG-2 video from an elementary or transport stream to
  raw planes or YUV4MPEG2, in display order at the stream's frame rate.
