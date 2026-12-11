### Added

- `pieria-gpu`: subtitles burned into decoded pictures on the GPU after scaling and tone
  mapping (`Process::burn_in`, `set_overlays` on the decoders, `PictureProcessor::process_with`):
  premultiplied RGBA bitmaps laid over the output in its own Y'CbCr, chroma averaged over each
  2x2 block, the bitmaps kept in an atlas on the GPU so each is uploaded once while it shows.
- `pieria gpu-decode --subtitles FILE [--fonts DIR]`: draws the script with `pieria-ass` at each
  picture's time (its place times the stream's frame duration) and burns it in, its colours
  coded as the script's `YCbCr Matrix` says, as ffmpeg's `subtitles` filter codes them. Not
  on PQ or HLG pictures unless they are tone-mapped (`--tonemap`).
- `pieria-subs`: `styles::ycbcr_matrix` reads a script's `YCbCr Matrix` setting.
- `pieria-ass`: `Renderer::with_shared_fonts` takes font files shared rather than owned.
