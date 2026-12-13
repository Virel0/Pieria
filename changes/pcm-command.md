### Added

- `pieria pcm FILE [STREAM] --format s16le|f32le` writes an audio stream, or with `--from` and
  `--duration` a window of it, as raw PCM on standard output, cut as ffmpeg's `-ss` and `-t`
  cut one, folded to one or two channels with `--channels` and resampled with `--rate`: Melete's
  intro, credit and recap fingerprints. `--loudness` also measures what it writes and prints the
  measurement on standard error, for Melete's one-pass music analysis.
- `pieria_audio::each_block_from` decodes a stream from near a time, reading from where
  Matroska's cues or MP4's sample tables put it, and says where each block sits.
- `pieria_loudness::measure_with` measures what a job's own decoding hands it.
- `bench/benchmark.py` times the fingerprint windows (`pcm`, `pcm-matched`) and music analysis
  (`analysis`) against Melete's ffmpeg runs.
