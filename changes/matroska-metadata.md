### Added

- `pieria-mkv` reads, and its writer and `copy` write, a video track's HDR mastering metadata,
  chroma subsampling and siting (`Colour::mastering` and others), stereo mode and projection
  (`Video::stereo_mode`, `Video::projection`), a track's highest BlockAddID and block addition
  names, each block's additions (`Frame::additions`, as `BlockMore`: HDR10+ metadata, VP9
  alpha), tag target type names (`Tag::target_type`), and linked segments
  (`Matroska::segment_uuid`, `prev_uuid`, `next_uuid`, `Chapter::segment_uuid`).
