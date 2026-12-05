### Added

- `pieria-core`: `Buffered`, a source that serves small reads from a 64 KiB window, so walking
  element headers costs one read of the file per window.
- `pieria-mkv` reads the clusters' frames: `first_frames` gives the first few frames of chosen
  tracks (SimpleBlocks and BlockGroups, all three lacings, header-stripped bytes put back), and
  `keyframe_timestamps` walks every cluster for a track's keyframes in files without cues.
  Timestamps are as the blocks store them, before any track's codec delay.
- `pieria-ts`: `first_payloads` puts each stream's first PES packets together from their
  transport packets.
- `pieria-mp4`: `samples` walks a track's sample tables to each sample's decode and
  presentation time, place in the file and sync flag; `keyframes` now uses it.

### Fixed

- `pieria-headers`: `eac3::program` takes an AC-3 frame as the program's independent substream,
  as ETSI TS 102 366 (E.1.3.1.2) says and Blu-ray discs carry E-AC-3.
