### Added

- `pieria-hevcenc`: encoding H.265 on the processor at a constant quantiser, for servers
  without a usable GPU: I, P and B pictures in the Main and Main 10 profiles, with sample
  adaptive offset and motion predicted from other pictures', on any number of threads with the
  same bytes.
- `pieria-hevcenc`: encoding to a bit rate with a decoder's most and buffer, a key picture
  where a new scene starts, and quantisers that follow what later pictures are predicted from
  and a block's detail.
- `pieria-hevcenc`: vector code for the transforms, comparing blocks, the sample adaptive offset
  and interpolation, which cuts the time to encode by a third or more on x86-64 without AVX, and
  NEON for the forward transforms.
- `pieria-hevcenc`: encoding to a constant quality, with a cap on what a decoder takes in and
  holds if one is given. It takes a tenth fewer bits than x265's `medium` preset at the same
  SSIM on film and animation, and less than a third of its memory.
- `pieria-videnc`: what the video encoders on the processor share, the rate control among it.
