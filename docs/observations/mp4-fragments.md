# MP4 movie fragments, as observed

A fragmented MP4 file keeps its samples' timing and place in movie fragments (`moof`) after
the movie atom, rather than in the movie atom's sample tables. DASH, CMAF, HLS's fMP4 segments
and live recordings write files this way. The atoms involved (`mvex`, `trex`, `moof`, `traf`,
`tfhd`, `tfdt`, `trun`) are defined only in ISO/IEC 14496-12, which is paid, and Apple's
QuickTime File Format doesn't cover them. So, like the configuration records and AAC's setup
data before them, their layouts were learned by observation, as `docs/decisions/mp4-reader.md`
records.

No ISO text, and no transcription of it, was consulted. The model that wrote this code had met
descriptions of these atoms in its training. Every field read is one confirmed below against
files from two independent writers. Forms that no file had are refused as unsupported, not read
by guess.

## Files observed

Each holds 2 to 3 seconds of generated picture (H.264, with B-frames) and tone (AAC or AC-3):
- **ffmpeg 9.0.2's MP4 muxer,** in each of its fragmenting modes: fragments at each key frame
  with an empty movie atom, the same with the movie fragment as the data's base, CMAF, DASH
  with a segment index, a fragment every half second with each track in its own fragment,
  negative composition offsets, no base offsets, the first fragment's samples kept in the movie
  atom, QuickTime, and AC-3;
- **Apple's AVAssetWriter** with its HLS fMP4 profile, one file with the video and one with
  the audio, as it doesn't take both at once without encoding them.

ffprobe, used as a black box, listed every packet of each file: its decode and presentation
times, size, place in the file and key frame flag. The check for each reading below was that
every sample it gives equals ffprobe's packet, in all 14 files: the 12 above and the two
fragmented test files in `crates/pieria-mp4/tests/files`. ffprobe shifts every presentation
time of a track by the same amount in some files, as its edit list handling does; the
comparison allows one constant shift per track.

## The movie extends atom

`mvex` in the movie atom marks the file as fragmented. Inside it, one `trex` per track:

| Bytes | Observed | Confirmed by |
|---|---|---|
| 4 | version and flags, 0 | |
| 4 | the track ID | each track's own, once each |
| 4 | the sample description, 1 | |
| 4, 4, 4 | the default sample duration, size and flags | 0 in every file. Read as the defaults a track fragment falls back on; no file relied on them |

## Movie fragments

Each `moof` holds an `mfhd`, not read, then one `traf` per track with samples in it. Its
`tfhd` comes first:

| Bytes | Observed | Confirmed by |
|---|---|---|
| 1, 3 | version 0, then flags | |
| 4 | the track ID | the track whose packets the samples match |
| 8, if flag `0x1` | the base offset | the samples' positions: the run's data offset counts from it |
| 4, if flag `0x2` | the sample description | not used |
| 4, if flag `0x8` | the default sample duration | used by runs without durations: Apple's audio |
| 4, if flag `0x10` | the default sample size | used by runs without sizes: Apple's audio |
| 4, if flag `0x20` | the default sample flags | used for every sample but a run's first, where the run gives its own |
| flag `0x20000` | no field | the base is the movie fragment's start, as the positions confirm |

With neither `0x1` nor `0x20000`, as in ffmpeg's file without base offsets, the first track
fragment's base is the movie fragment's start and each later one's is where the previous track
fragment's data ended; every position matched that way. Other flags weren't seen and are refused.

`tfdt` gives the track fragment's first decode time: 32 bits in version 0, 64 in version 1 (the
only version any file used). Every track fragment had one, so one without it is refused. Where
the movie atom's tables already hold samples, it continues exactly where they end: 12288 after
24 video samples of 512 ticks, 48032 after 44 audio samples.

## Track runs

Each `trun`:

| Bytes | Observed | Confirmed by |
|---|---|---|
| 1, 3 | version 0 or 1, then flags | version 1 in CMAF, with negative composition offsets, and in Apple's video |
| 4 | the sample count | the packets in each fragment |
| 4, if flag `0x1` | a signed data offset from the base | every run had one, so a run without it is refused |
| 4, if flag `0x4` | the first sample's flags | the key frame at each fragment's start |
| then, per sample: 4 if flag `0x100` | its duration | the next packet's decode time; else the header's default |
| 4 if flag `0x200` | its size | the packet's size; else the header's default |
| 4 if flag `0x800` | its composition offset: unsigned in version 0, signed in version 1 | the packet's presentation time less its decode time |

Flag `0x400`, which would add per-sample flags, wasn't seen and is refused. A sample's flags
mark it as one playback can't start from when bit `0x10000` is set: clear in every packet
ffprobe flags as a key frame, set in every other.

Samples follow one another in the file from the run's data offset, each where the last ended,
and their decode times add up from the `tfdt`.

## Edit lists

Written with `delay_moov`, ffmpeg's movie atom has one edit per track lasting 0, starting at the
codec's delay. ffprobe lists every packet of such a file and shows them from that start, so in a
fragmented movie an edit of length 0 has no end.

## What ffprobe reports differently

- **The last AC-3 frame's duration:** the run gives 1408 ticks; ffprobe reports 1536, an AC-3
  frame's length.
- **The duration of the file:** ffprobe's doesn't follow one rule across these files. Pieria
  takes where the longest track's samples end in decode time. That equals ffprobe's in 11 of
  the 14 files. In the two with negative composition offsets ffprobe's is 20 ms longer, and
  in DASH's, which has a segment index, 83 ms longer.
