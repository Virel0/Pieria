# Changelog

The format is [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)'s, and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2027-01-01

The first release: the `pieria` command and the crates behind it, built for the jobs a media
server gives ffmpeg. It describes files, copies streams into HLS and Matroska, converts sound,
subtitles and pictures, and transcodes video on NVIDIA, Intel and AMD graphics cards or on the
processor alone. `docs/benchmarks/2026-12-31-whole-comparison.md` compares those jobs with
ffmpeg, and says where Pieria is behind.

Before 1.0, a minor version may change the commands, their output and the crates' interfaces.

### Added

- `pieria-core`: where Pieria reads bytes from (a file, a buffer, or the app's own reader), the
  limits a file may not exceed, errors that never carry the file's contents, and time bases.
- `pieria-bits`: reading bit-packed headers, the exp-Golomb codes of H.264 and HEVC, and the
  CRC-32s Matroska and MPEG-TS use.
- Fuzzing of both, on every pull request and every night.
- `pieria-mkv`: reading Matroska and WebM files' document type, timing and tracks: codecs and
  their private data, languages, names and flags, picture size, interlacing and HDR colour,
  sample rate and channels, Opus's delays, compression, encryption, and Dolby Vision's
  configuration. Fuzzed from three test files made with ffmpeg.
- `pieria-mkv` reads chapters (editions, nested chapters, titles in each language), tags
  (targets, nested tags, text and bytes) and the list of attachments. Cues (`read_cues`) and an
  attachment's bytes (`read_attachment`) are read only when asked for, so fonts never sit in
  memory unasked. Cues and tags written after the clusters are found through the seek head.
- `pieria-mp4`: reading MP4, M4A and QuickTime files' brands, timing and tracks: edit lists,
  languages (ISO, Macintosh and extended tags), handlers and their names, and each sample
  description's picture size or channels and sample rate, with the codec's configuration atoms
  (`avcC`, `hvcC`, `av1C`, `dvcC`, `esds`, `dOps`, `dec3`, `alac`…) kept as they are. Knows a
  fragmented file. Fuzzed from five test files made with ffmpeg.
- `pieria-mp4` reads each track's sample tables (times, composition offsets, sync samples,
  chunks, sizes and 32- or 64-bit chunk offsets), and `keyframes` works out from them every
  sample playback can start at: its decode and presentation times and where it sits in the file.
  The list it builds stays within the limits, however many key frames a table claims.
- `pieria-ts`: reading MPEG transport streams (`.ts`, and `.m2ts` with its 192-byte packets):
  programs, each stream's type, language, registration and descriptors, its first and latest
  presentation times, and, with `random_access_points`, where playback can start. Scrambled
  streams are refused. Fuzzed from two test files made with ffmpeg.
- `pieria-headers`: NAL units split out of Annex B byte streams with emulation prevention taken
  out, and H.264 and HEVC sequence parameter sets read from ITU-T H.264 and H.265: profile,
  level, tier, chroma format, bit depths, the output size after cropping, sample aspect ratio,
  colour description and range, and for H.264 interlacing and timing.
- `pieria-headers` reads H.264's and HEVC's configuration records from MP4 (`avcC`, `hvcC`)
  and Matroska: the parameter sets they carry, the NAL size prefix length, and the profile,
  chroma format, bit depths and sub-layer count. Their layout was learned by observing files
  from ffmpeg's and Apple's muxers, as the standard defining it is paid; what was observed and
  how each field was checked is in `docs/observations/avc-hevc-configuration-records.md`.
- `pieria-headers` reads AV1: OBUs in the low overhead bitstream format, sequence headers
  (profile, level, tier, largest frame size, bit depth, chroma subsampling, colour description
  and range, timing and film grain), and the `av1C` configuration record MP4 and Matroska carry,
  from the Alliance for Open Media's specifications.
- `pieria-headers` reads Dolby Vision's configuration record (MP4's `dvcC` and `dvvC`, and
  Matroska's block addition mapping) and its MPEG-2 transport stream descriptor, from Dolby's
  free specifications: version, profile, level, which layers are present, the base layer's
  compatibility ID and metadata compression.
- `pieria-headers` reads AC-3 and E-AC-3 sync frame headers and MP4's `dac3` and `dec3` boxes,
  from ETSI TS 102 366: sample rate, bit rate, frame size, service type, channel locations and
  count, and for E-AC-3 its substreams. `eac3::program` puts an independent substream and its
  dependents together, as 7.1 streams carry them. Dolby Atmos (joint object coding) is reported
  with its complexity index from either the box or the frames, as ETSI TS 103 420 signals it.
- `pieria-headers` reads DTS from ETSI TS 102 114: core frame headers (channels, LFE, sample
  rate, bit rate, frame size, source bit depth, ES and the core's extensions), MP4's `ddts` box,
  and DTS-HD's extension substream with each audio asset's bit depth, sample rate, channels,
  speakers and coding components. `dts::describe` reads a frame's core and substream together
  and tells DTS, DTS ES, DTS 96/24, DTS-HD High Resolution, DTS-HD Master Audio and DTS Express
  apart. DTS:X isn't in the specification and isn't detected.
- `pieria-headers` reads Opus's identification header (`OpusHead`, as Ogg and Matroska carry it,
  from RFC 7845) and MP4's `dOps` box: channels, pre-skip, input sample rate, output gain and
  the channel mapping table.
- `pieria-headers` reads FLAC's metadata blocks and STREAMINFO (RFC 9639), from a FLAC stream's
  start, Matroska's codec private data or MP4's `dfLa` box: block and frame sizes, sample rate,
  channels, bits per sample, total samples and the MD5 checksum.
- `pieria-headers` reads DTS-UHD, the format of DTS:X in streaming and downloads, from ETSI
  TS 103 491: MP4's `udts` box and the transport stream descriptor (decoder profile, frame
  duration, maximum payload, presentations, channel mask, sample rate and representation type,
  such as objects or ambisonics), and a frame's table of contents with a sync frame's stream
  parameters (version, frame duration, clock and sample rate). DTS:X carried inside DTS-HD, as
  on Blu-ray, isn't in any free specification and isn't detected.
- `pieria-headers` reads AAC's setup data: the AudioSpecificConfig (object type, sample rate,
  channel configuration and channels, and HE-AAC's SBR and HE-AACv2's PS signals), the ADTS
  frame header, and MP4's `esds` box, which also wraps MP3 and DTS. The standards defining them
  are paid, so their layouts were learned by observing files from ffmpeg's and Apple's
  encoders; what was observed and how each field was confirmed is in
  `docs/observations/aac-setup-data.md`.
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
- `pieria-probe`: describes a Matroska or WebM file in Pieria's own versioned types: container,
  duration, bit rate, chapters, attachments, and every stream's codec, language, title and
  flags. Video gives size, sample aspect ratio, frame rate, profile and level, bit depth,
  chroma, colour, HDR transfer, Dolby Vision, interlacing, and whether its parameter sets are
  only in the stream; audio gives sample rate, channels, speakers, bit depth, profile and Atmos.
  MP4 and transport streams follow.
- `pieria-headers` reads Dolby TrueHD's access units and whether a stream carries Dolby Atmos,
  learned by observation, as no free specification describes TrueHD; what was observed is in
  `docs/observations/truehd-atmos.md`. Atmos is reported only when the two fields observed to
  mark it agree.
- `pieria-probe` reports Atmos for TrueHD streams in Matroska.
- `pieria-headers` tells DTS:X inside DTS-HD Master Audio, learned by observation, as no free
  specification describes it (`docs/observations/dts-x.md`). To find where an asset
  descriptor's reserved area starts, it now reads the descriptor's remaining fields as table 7-7
  of ETSI TS 102 114 lays them out, stopping where an older encoder's descriptor ends early.
  `pieria-probe` reports it as `dts_x`.
- `pieria-probe`: describes MP4 and QuickTime files too, with the same report as Matroska's:
  duration, bit rate, and each track's codec, language and details from its codec's own setup
  data (`avcC`, `hvcC`, `av1C`, `esds`, `dac3`, `dec3`, `udts`, `dOps`, `dfLa`), its first
  sample for AC-3, E-AC-3, DTS and TrueHD where those don't suffice, and the sample
  description's `colr`, `pasp` and `fiel`. Chapters and fragmented files' fragments aren't read
  yet.
- `pieria-mp4`: `Language::iso639` gives a Macintosh language code's ISO 639-2/T code, from
  the table in Apple's QuickTime File Format.
- `pieria-headers`: AAC configs with channel configuration 0 give their channel count from the
  program configuration that follows, and HE-AAC's explicit form (object type 5 first) reads as
  AAC LC with SBR. Channel configurations 7 (8 channels) and 11 (7 channels), from Apple's
  encoder, are known too. All three were learned by observation, as the rest of AAC's setup
  data was.
- `pieria-probe`: MP4 and QuickTime chapters, from the chapter list Apple's QuickTime File
  Format describes: a text track that a `chap` track reference names. The text track is
  reported as data, not subtitles.
- `pieria-mp4`: `Track::references`, each track's references to other tracks (`tref`).
- `pieria-mp4`: QuickTime's version 1 and 2 sound descriptions are read, where they were
  refused, so QuickTime files with AAC, ALAC, AC-3, MP3 or high-resolution PCM from ffmpeg and
  Apple's writers open. `Entry::atom` finds a codec's configuration inside QuickTime's `wave`
  atom too.
- `pieria-probe`: the bit depth of QuickTime's `in24`, `in32`, `fl32` and `fl64` PCM comes from
  the format, as Apple's table of sound formats gives it.
- `pieria-mp4`: `fragments` walks the samples in a fragmented file's movie fragments, with
  each sample's track, decode and presentation times, place, size, key frame flag and duration,
  numbered on from the movie atom's. `Movie::fragment_defaults` holds each track's defaults.
  The layouts were learned by observation; forms not observed are refused.
- `pieria-probe`: fragmented MP4 files get their duration, bit rate and frame rate, and the
  codecs that describe themselves only in their frames are read from their first fragment.
- `pieria-probe`: describes MPEG transport streams (`.ts`, `.m2ts`) too: each stream's codec
  from its type, registration or first packets, its language, and its details from its first
  packets (H.264 and HEVC parameter sets, AC-3, E-AC-3, DTS with DTS-HD and DTS:X, TrueHD's
  Atmos, AAC's channels from ADTS, Dolby Vision's descriptor), and the file's duration and bit
  rate. A Blu-ray TrueHD stream's AC-3 stream is listed after it, as ffmpeg lists it.
- `pieria-probe`: `Report::start_ns`, the file's start time as ffprobe's `start_time`, for
  every container.
- `pieria-probe`: transport streams' Blu-ray LPCM gets its rate, channels and bit depth; DVB
  subtitles are named; DVB's AC-3, E-AC-3, DTS and AAC descriptors name their codecs; streams
  for the hard of hearing or visually impaired, and commentary, are flagged; DVB's AAC type
  gives HE-AACv2.
- `pieria-headers`: `lpcm_bluray`, Blu-ray LPCM's header, learned by observation.
- `pieria-cli`: the `pieria` command. `pieria probe FILE` prints the file's report as one line
  of JSON; the exit status says whether the file couldn't be read, isn't one Pieria describes, or
  is damaged.
- `pieria-probe`: an optional `serde` feature, giving the report's types `Serialize` and
  `Deserialize`.
- `pieria-headers`: `mpeg2`, MPEG-2 video's sequence header and extensions, learned by
  observation. The probe reads its size, frame rate, pixel shape, profile, level, chroma, colour
  and interlacing in transport streams, Matroska and MP4.
- `pieria-headers`: `aac::sbr_at_end` and `aac::sbr_in_frames` tell from an AAC stream's frames
  whether it carries SBR (HE-AAC), for mono and stereo cores, as observed; `AacConfig::sbr` says
  whether the config signals it, and HE-AACv2's explicit form (object type 29) is read.
- `pieria keyframes FILE [STREAM]` and `pieria_probe::keyframes`: every keyframe of a video
  stream, with presentation and decode times on the file's timeline, from Matroska's cues (or its
  clusters), MP4's sync samples and fragments, and transport streams' random access points or
  the codec's own headers.
- `pieria-probe`: `Video::reorder_frames`, the frames a video decoder holds back, from H.264's
  VUI, HEVC's sequence parameter set and MPEG-2's low delay flag. HEVC streams whose
  configuration record holds no parameter sets get their details from the first frame.
- `pieria-headers`: `h264::starts_keyframe`, `hevc::starts_keyframe` and
  `mpeg2::starts_keyframe`; H.264's SPS reads the VUI on to `max_num_reorder_frames`, HEVC's
  keeps `sps_max_num_reorder_pics`.
- `pieria-ts`: `access_points_where`, a stream's access points by its packets' flags or a test
  of each PES packet's first bytes.
- `bench/benchmark.py`: times `pieria probe` and `pieria keyframes` against the ffprobe runs
  Melete makes for the same jobs, with each command's peak memory. First results are in
  `docs/benchmarks/2026-12-05.md`.
- `pieria-mkv`: `each_frame` walks every frame of chosen tracks, from the first cluster or a
  cue point's cluster, with each BlockGroup's BlockDuration; `Frame` gains `duration`.
- `pieria-mp4`: `each_sample` reads every sample of chosen tracks with its data and duration,
  from the sample tables in file order and then the fragments, optionally from a byte of the
  file on.
- `pieria-remux`: the frames of a video and an audio track of a Matroska or MP4 file on the
  file's timeline, with decode times worked out for Matroska's video as ffmpeg does, placed into
  HLS segments that start at chosen keyframes; a copy can start at any keyframe the file's index
  lists, and gives the same segment as a copy from the start.
- `pieria-fmp4`: writing fragmented MP4 for HLS. `init_segment` writes the init segment for
  HEVC (`hvc1`, or `dvh1` with Dolby Vision), H.264, AAC, MP3, AC-3, E-AC-3, FLAC, ALAC and Opus
  tracks; `fragment` writes a chunk of samples with their real decode times. Laid out as
  ffmpeg's HLS fMP4 output, and read back by `pieria-mp4`.
- `pieria-fmp4`: `setup` builds the configuration boxes MP4 needs from what Matroska and the
  frames carry: `dac3` and `dec3` from AC-3 and E-AC-3 frames (with Dolby Atmos's extension),
  `dOps` from an OpusHead, `dfLa` from FLAC metadata, `alac` from the magic cookie and `esds`
  from an AudioSpecificConfig.
- `pieria-headers`: `Eac3Frame::bsmod`, the service type from an E-AC-3 frame's informational
  metadata; `ac3::SAMPLE_RATES` and `ac3::BIT_RATES` are public.
- `pieria-ts` writes transport streams: `Writer` writes the chunks of an HLS stream of copied
  H.264 video and its AAC, AC-3, E-AC-3 or MP3 audio, equal byte for byte to ffmpeg's with
  Melete's copy options, but for its service description table.
- `pieria-headers`: `nal::length_prefixed` splits a sample whose NAL units each follow their
  length, as MP4 and Matroska store them.
- `pieria remux FILE DIR ...`: copies a Matroska or MP4 file's video and one audio stream into
  HLS segments, H.264 into MPEG-TS and HEVC into fMP4, as Melete's copy job has ffmpeg do, with
  each packet's times and bytes as ffmpeg's copy gives them.
- `pieria-remux`: `Chunker`, which groups placed frames by keyframe with their durations, and
  `Fmp4` and `Ts`, which write the chunks through `pieria-fmp4` and `pieria-ts`.
- `pieria-fmp4`: `fragment_into`, which writes a fragment into a buffer kept for reuse.
- `pieria-core`: `buffers`, large byte buffers kept for reuse within a thread.
- `pieria-subs`: reading SubRip, ASS, SSA and WebVTT files, Matroska's text subtitle tracks and
  MP4's 3GPP timed text, and writing WebVTT and ASS as Melete has had them from ffmpeg, less
  the places where ffmpeg's output broke the format.
- `pieria subtitles FILE [STREAM] --to webvtt|ass|original`: a subtitle file, or a Matroska or
  MP4 file's text subtitle stream, as WebVTT, as ASS, or as an ASS or SSA track's own script.
- `pieria fonts FILE [DIR]`: a Matroska file's attached fonts as JSON, saved into DIR when given,
  and `pieria_subs::fonts`, which picks them by Melete's rules.
- `pieria-inflate`: zlib (RFC 1950) and deflate (RFC 1951) decompression, every allocation
  within the limits, so a decompression bomb stops at the limit with an error.
- `pieria-mkv`: tracks compressed with zlib are read: `first_frames` and `each_frame` hand out
  their frames decompressed, and their codec private data comes decompressed where the track
  says it's compressed too. Before, `each_frame` refused them and `first_frames` skipped them.
- `pieria-flac`, a FLAC decoder written from RFC 9639: `FrameDecoder` decodes frames, one per
  Matroska block or MP4 sample, into planar `i32` blocks at the stream's bit depth, which can be
  checked against STREAMINFO's MD5 with the crate's own MD5 (RFC 1321).
- `pieria-flac` reads FLAC files: `read` lists the metadata blocks after STREAMINFO by type and
  place, and `each_block` decodes every frame, skipping and counting bytes that aren't frames,
  and checks the audio against STREAMINFO's MD5 if asked. Its `flac_decode` example writes a file's
  audio as raw 32-bit PCM, as `ffmpeg -f s32le` does.
- `pieria-pcm` reads WAV, RF64, BW64, AIFF and AIFF-C files: `read` gives the sample format,
  channels, speakers and where the samples are, and `each_block` hands out the samples as
  planar blocks, integers as `i32` and floats as `f32`. Its `pcm_decode` example writes a file's
  audio as `ffmpeg -f s32le` or `-f f32le` does.
- `pieria_pcm::tracks`: the encodings of Matroska's and QuickTime's PCM tracks, for decoding
  their frames with `pieria_pcm::Decoder`, and `BluRayDecoder` for Blu-ray's LPCM packets.
- `pieria-ac3`, an AC-3 decoder written from ETSI TS 102 366: `Decoder` decodes sync frames,
  from a raw stream, a Matroska block or an MP4 sample, into planar `f32` blocks of 1536
  samples per channel in the stream's channel order, with dynamic range control applied by
  default and dither that repeats from run to run. Its `ac3_decode` example writes a stream's
  audio as `ffmpeg -f f32le` does.
- `pieria-ac3` decodes E-AC-3 (ETSI TS 102 366, annex E): frames of one, two, three and six
  blocks, the reduced sample rates, and dependent substreams, whose channels join independent
  substream 0's, so 7.1 decodes as eight channels; other programmes are stepped over; the
  adaptive hybrid transform, with its vector and gain-adaptive quantization; spectral extension;
  and enhanced coupling, from its amplitudes. `Frame::locations` gives the channels, by
  location.
- `pieria-headers` reads E-AC-3 frames at the reduced sample rates (24, 22.05 and 16 kHz).
- `pieria-dts`, a DTS core decoder written from ETSI TS 102 114: `Decoder` decodes core frames,
  from a raw stream, a Matroska block, an MP4 sample or a transport stream, into planar `f32`
  blocks in AC-3's channel order, up to 5.1, stepping over the core's extensions and a DTS-HD
  extension substream. Its `dts_decode` example writes a stream's audio as `ffmpeg -f f32le` does.
- `pieria-flac` encodes FLAC: an `Encoder` takes planar `i32` blocks of 4 to 32 bits and 1 to 8
  channels and hands out frames of a fixed block size (4096 by default) for a native file or a
  container, with fixed and linear predictors, stereo decorrelation, wasted bits and partitioned
  Rice coding, at levels 0 to 8 (5 by default). `file_header` writes a file's STREAMINFO, tags
  and padding, `codec_private` a container track's setup, and `finish` the final STREAMINFO
  with the MD5 of the audio. Its `flac_encode` example turns raw PCM into a FLAC file.
- `pieria-dts` decodes DTS frames that use ADPCM prediction or high-frequency vector
  quantization, with the two code books ETSI TS 102 114 leaves out, measured from ffmpeg's
  decoder as a black box (`docs/observations/dts-tables.md`).
- `pieria-loudness` measures loudness by ITU-R BS.1770-4 and EBU R 128: a `Meter` takes a
  stream's planar integer or float blocks and gives its integrated loudness, loudness range
  (EBU Tech 3342), true peak and sample peak, within 0.1 LU or dB of ffmpeg's `ebur128` filter;
  `Meter::album` measures tracks as one, and `ReplayGain` gives ReplayGain 2.0's gain and peak.
  Its `measure` example measures a FLAC, WAV, AIFF or AC-3 file.
- `pieria-resample` changes decoded audio's sample rate: a `Resampler` takes a stream's planar
  integer or float blocks and hands out planar float blocks at the new rate, in time with the
  input and as long, ⌈samples × new rate ÷ old rate⌉ as ffmpeg's `aresample` gives, flat to
  95 % of the lower Nyquist frequency. Its `resample` example resamples raw float audio.
- `pieria loudness FILE [STREAM]` prints an audio stream's integrated loudness, loudness range,
  true and sample peaks and ReplayGain 2.0 gain and peak as one line of JSON, and
  `pieria loudness --album FILE...` each track's and the album's, in place of Melete's ffmpeg
  `loudnorm` run for ReplayGain. Streams Pieria doesn't decode give status 4.
- `pieria-audio` decodes one audio stream of any file Pieria reads: FLAC, PCM, AC-3, E-AC-3 and
  DTS core, in their own files and in Matroska, MP4, QuickTime and transport streams, cut at
  the start and end as ffmpeg cuts them, with each channel's speaker.
- `pieria_loudness::measure_file` measures such a stream, weighing channels by their speakers.
- `pieria_ts::each_payload` hands out every PES packet of one stream.
- `pieria_mkv::Frame::discard_padding`, a block's DiscardPadding.
- `bench/benchmark.py` times the loudness job against Melete's ffmpeg run, and reports CPU time.
- `pieria_core::Threads`, how many threads a job may use (by default what the processor offers,
  at most 4), and `pieria_core::pipeline`, which runs a job's reading on a thread of its own
  (`read_ahead`) or its work on several in order (`ordered`), with the same output as one
  thread. `Error::Thread` says a thread couldn't be started or stopped early; the command
  exits with status 4 for it, so the host hands the job to another tool.
- `pieria remux --threads N`. With more than one, the default on a processor with several
  cores, the frames are read on a thread of their own while the segments are written: 28 to
  44 % less wall time on a low-power x86-64 machine, with the same segments.
- `pieria-opus`, an Opus decoder written from RFC 6716 and RFC 8251: `Decoder` decodes packets,
  from a Matroska block or an MP4 sample, into planar `f32` blocks at 48 kHz, mono or stereo:
  CELT, SILK and hybrid frames, with the switches between them. `packet` splits packets into
  frames, in the normal and the self-delimiting form. All twelve of RFC 8251's test vectors
  pass in stereo and mono; `tests/vectors/fetch.sh` fetches them. `StreamDecoder` decodes a
  track as its header describes it: multistream packets mapped to up to 255 channels (mapping
  families 0, 1 and 255), with the pre-skip dropped and the output gain applied.
- `pieria_flac::each_block_threaded`: decodes a FLAC file's frames on several threads at once,
  handing the same blocks, in the same order, to the caller as `each_block` does, with the same
  MD5 check, bytes skipped and errors.
- `pieria_ac3::decode_threaded`: decodes AC-3 and E-AC-3 frames ahead on several threads, the
  calling thread getting through `Threaded::decode` the same frames, bit for bit, and errors as
  `Decoder::decode` gives, call for call; `pieria_ac3::frame_len` splits a raw stream into what
  each call decodes.
- `pieria_audio::each_block_threaded` and `pieria_loudness::measure_file_threaded`: decoding on a
  thread of its own while the caller works on the blocks, with the same result.
- `pieria loudness --threads N`. With more than one, the default on a processor with several
  cores, decoding and measuring overlap: 13 to 38 % less wall time for FLAC, AC-3, E-AC-3 and
  DTS on the two machines measured, with the same output.
- `pieria-ogg` reads Ogg files (RFC 3533): pages checked by their CRCs, packets put together
  across pages for any number of logical streams side by side or chained, damaged data skipped
  and counted, the codec of each stream told from its first packet, seeking by granule position
  and a stream's last granule position read from the end. Its `ogg_packets` example lists every
  packet.
- `pieria probe` describes Ogg files (`.ogg`, `.oga`, `.opus`): Vorbis, Opus and FLAC streams with
  their rates and channels, and the duration from the last granule positions, a chained file's
  links added up.
- The probe's audio details give Opus's pre-skip as `encoder_delay`, in every container.
- `pieria-headers` reads Vorbis's identification header.
- `pieria-bits` computes Ogg's page CRC.
- `pieria_vorbis::ogg::each_block` decodes Vorbis from Ogg files, chained links included,
  trimmed by the granule positions, its packets decoded on the threads the host allows.
- `pieria_flac::each_ogg_block` decodes FLAC from Ogg files, its frames decoded on the threads
  the host allows, with the same checks and MD5 as native files.
- `pieria-audio`, and with it `pieria loudness`, decodes Vorbis in Ogg and Matroska and FLAC in
  Ogg.
- `pieria-vorbis` decodes Vorbis audio to planar `f32` blocks, written from Xiph's Vorbis I
  specification: every codebook, floor, residue, mapping and block size it defines, from Ogg's
  header packets or Matroska's `A_VORBIS` codec private data. Its `vorbis_decode` example writes a
  Matroska file's Vorbis track as raw 32-bit float PCM, as `ffmpeg -f f32le` does.
- `pieria-mp3` decodes MP3 (MPEG-1, MPEG-2 and MPEG-2.5 Layer III) to planar `f32` blocks:
  every sample rate, mono, stereo and joint stereo (mid/side and intensity), long, short and
  mixed blocks. Its tables are measured from two black-box decoders by the scripts in its
  `src/tables/`. Its `mp3_decode` example writes a raw MP3 file's samples as 32-bit float PCM.
- `pieria-audio` decodes MP3: MP3 files (after an ID3v2 tag, trimmed as their Xing or Info
  frame says, as ffmpeg trims them) and MP3 in Matroska and MP4, so `pieria loudness` measures
  them.
- `pieria-aac`: an AAC LC decoder, built from tables measured with two independent decoders and
  a frame layout observed in two encoders' files, as the standard is paid. Long and short
  windows, mid/side and intensity stereo, noise bands, TNS and pulses, one to eight channels.
  HE-AAC, coupling channels and 7350 Hz are refused for now.
- `pieria-audio`, and with it `pieria loudness`, decodes AAC LC: raw ADTS streams, and AAC in
  Matroska, MP4 and transport streams, cut at the start and end as ffmpeg cuts it.
- MP3 in MPEG transport streams: the probe names an MPEG-1 or MPEG-2 audio stream (types 0x03
  and 0x04) MP3 when its first frame header is Layer III's, and `pieria-audio` decodes it,
  every frame as ffmpeg does, so `pieria loudness` measures it.
- MP2 and MP1 (MPEG audio layers II and I) at MPEG-1's and MPEG-2's sample rates: `pieria-mp3`
  decodes them, with tables measured from two decoders, and `pieria-audio` reads them as raw
  files and in Matroska, MP4 and transport streams, so `pieria loudness` measures them. The probe
  names MPEG audio in transport streams by its layer, and Matroska's `A_MPEG/L1` as MP1.
- `pieria-alac` decodes ALAC (Apple Lossless) to planar integer blocks: 16, 20, 24 and 32 bits,
  1 to 8 channels, escaped frames included, sample for sample as ffmpeg's and Apple's decoders
  do. Its `alac_decode` example writes an MP4 or Matroska file's ALAC track as 32-bit PCM.
- `pieria-audio`, and so `pieria loudness`, decode ALAC in MP4 and Matroska.
- `pieria-wavpack` decodes lossless WavPack to planar blocks: 8, 16, 24 and 32-bit integers and
  32-bit floats, mono, stereo and multichannel, in WavPack files and Matroska, sample for sample
  as ffmpeg's decoder does. Its `wavpack_decode` example writes a file's samples as raw PCM.
- `pieria-audio`, and so `pieria loudness`, decode WavPack files and WavPack in Matroska; the
  probe names Matroska's WavPack tracks.
- `pieria-alac` encodes ALAC: an `Encoder` takes planar `i32` blocks of 16, 20, 24 or 32 bits and
  1 to 8 channels and hands out frames of 4,096 samples for an MP4 or Matroska track, on one
  thread or several, with `Config::cookie` and `Config::atom` for the track's setup. Its frames
  come out smaller than ffmpeg's and Apple's encoders' on the audio tried. Its `alac_encode`
  example turns raw PCM into a fragmented MP4 file.
- `pieria-ac3` encodes AC-3 and E-AC-3: planar float PCM in, frames out, mono to 5.1 at 32,
  44.1 and 48 kHz, with block switching, rematrixing, chosen exponent strategies and a bit
  allocation that fills each frame.
- `pieria convert FILE OUT --to alac` writes a file's first audio stream as ALAC in an M4A file,
  its movie box first, with the tags given by `--tag`, as Melete's music conversion has ffmpeg
  make it.
- `pieria-fmp4` writes whole audio files: `audio_file_type` and `audio_movie`, with sample
  tables, an edit list and tags.
- `pieria convert FILE OUT --to eac3` (or `ac3`) encodes an audio stream to E-AC-3 or AC-3, as a
  raw stream or in an MP4 file, resampling where the rate needs it, its frames made on several
  threads at once.
- `pieria-downmix` folds decoded audio down to mono, stereo or 5.1 with the weights and
  arithmetic of ffmpeg's channel conversion, at its default levels or ones a host sets.
- `pieria convert` takes `--channels 1|2|6` and `--levels CENTRE,SURROUND,LFE` to fold channels
  down before encoding.
- `pieria-compress`, a dynamic range compressor that behaves as ffmpeg's `acompressor`, and
  `pieria convert --compress OPTIONS`, which compresses before encoding as Melete's dialogue mode
  asks.
- `pieria-silence` finds stretches of silence in decoded audio as ffmpeg's `silencedetect`
  does, and `pieria silence FILE` prints them as JSON.
- `pieria-mp3` encodes MP3: planar float PCM in, frames out, mono or stereo at every MPEG-1, 2
  and 2.5 sample rate, at a constant bit rate or by quality, with joint stereo, block switching
  and the bit reservoir, on several threads with the same bytes as on one.
- `StreamDecoder::decode_threaded`, which reads packets on a thread of its own and decodes a
  surround track's streams on several threads at once, with the same results as one thread.
- `pieria convert --to mp3` writes a file's first audio stream as MP3, as Melete's music
  conversion has ffmpeg's LAME make it: an ID3v2.4 tag with the tags given, an Info frame with
  the encoder's delay and padding, and LAME's choice of rate and bit rate.
- `pieria-mp3`'s encoder writes Info frames, and its decoding trims the files it made.
- `pieria-audio` decodes Opus, so `pieria loudness`, `pieria silence` and `pieria convert` take
  it: in Ogg (chained links included), Matroska, WebM, MP4 and transport streams, for channel
  mapping families 0, 1 and 255, with the pre-skip and end padding cut where ffmpeg cuts them.
- `pieria-opus` reads Opus in Ogg (`ogg::each_block`), trimmed by the stream's granule
  positions, on several threads, and Opus's access units and channel configuration codes in
  transport streams (`ts`).
- `pieria_audio::each_block_with_codec`: `each_block_threaded`, also handing out the stream's
  codec before the first block.
- `pieria-ac3`'s AC-3 and E-AC-3 encoder couples channels: frame by frame, from the lowest
  frequency where the channels share their high bands closely enough, with phase flags in
  stereo. On the encoder's comparison with ffmpeg, the SNR gap fell from 1.20 to 0.89 dB on
  average, its noise-to-mask lead kept.
- `pieria_aac::sbr::Bands`: the frequency bands an HE-AAC SBR header sets up at a core rate
  (where SBR's range starts and stops, its master, high- and low-resolution tables and its
  noise floor bands), from tables and rules measured with two AAC decoders.
- `pieria remux --dolby-vision-81` (and `pieria-remux`'s `Streams::dolby_vision_to_81` with
  `To81`) copies Dolby Vision profile 7 as profile 8.1: the base layer, each frame's RPU
  rewritten, the enhancement layer dropped, and a profile 8.1 record. Other profiles are copied
  as they are.
- `pieria-headers` reads and writes Dolby Vision RPUs (`dolby_vision::rpu`), from Dolby's
  published patents and observation, writes Dolby Vision configuration records, and puts
  emulation prevention bytes back into NAL unit payloads (`nal::emulation_prevented`).
- `pieria_aac::sbr::qmf`: HE-AAC SBR's analysis and synthesis filter banks, with a window
  measured from two AAC decoders. Through both banks the core comes out as ffmpeg gives it,
  sample for sample.
- `pieria_aac::sbr::Patches`: which of the core's subbands HE-AAC's SBR copies into each
  subband of its range, by a rule measured from two AAC decoders.
- `pieria_aac::sbr::Adjuster`: the gains that scale HE-AAC's SBR copies to the energies the
  envelopes ask for, with SBR's limiter and smoothing, measured from two AAC decoders.
- SBR's noise in `pieria_aac::sbr::Adjuster`: the noise floors' level, the table the noise is
  drawn from, and what the limiter and smoothing do to it, measured from two AAC decoders.
- SBR's sinusoids in `pieria_aac::sbr::Adjuster`: where a flagged band's tone sits, how it
  turns, how loud it is and what gives way to it, measured from two AAC decoders.
- Reading HE-AAC's SBR data in `pieria_aac::sbr::read`: headers, time grids of every class,
  envelopes, noise floors, coupled and uncoupled channel pairs, sinusoid flags, refusing what
  ffmpeg refuses and carrying the header's setup across frames as ffmpeg does; and the code book
  of a coupled pair's noise floor balances across time, measured from two AAC decoders.
- Decoding HE-AAC's SBR for one and two channels, with every frame class, coupled pairs and
  header changes, matching ffmpeg's output sample by sample in crafted streams. Inverse
  filtering is not decoded yet, and streams aren't yet recognised as HE-AAC on their own:
  `Decoder::new_sbr` takes a stream known to carry SBR.
- HE-AAC's SBR decodes inverse filtering: each copy of the core is whitened as the frame's
  modes ask, matching ffmpeg's output sample by sample in crafted streams.
- HE-AAC decodes end to end: `pieria_aac::Decoder` finds SBR in an AudioSpecificConfig, in
  ADTS and in the first frame, as ffmpeg does, and gives blocks at twice the core's rate. A mono
  core decodes to two channels, as in ffmpeg.
  AudioToolbox's HE-AAC test files decode within 3.2e-6 of ffmpeg's output. The audio jobs
  still refuse HE-AAC, now also where the probe can't tell it and in raw ADTS files.
- The audio jobs (`pieria loudness`, silence, conversion) decode HE-AAC in ADTS, MP4, Matroska
  and transport streams, cut as ffmpeg cuts it. A mono core gives the front pair's two
  channels.
- Reading HE-AACv2's parametric stereo data in `pieria_aac::ps::Reader`: its headers, envelopes,
  IID, ICC, IPD and OPD values and their ten code books, measured from ffmpeg's decoder. Streams
  that carry it are still refused until it is decoded.
- `pieria remux FILE DIR --audio N --starts ...` without `--video`: copies one audio stream
  (AAC, AC-3, E-AC-3 or MP3, from Matroska or MP4) alone into HLS MPEG-TS segments, byte for byte
  as ffmpeg's HLS muxer writes them, with ffmpeg's segment lengths in `segments.m3u8`.
- `pieria-remux`: `AudioTs`, which writes those segments, and `each_audio_packet` and
  `audio_clock`, which read an audio track alone.
- `pieria-ts`: the writer takes a single audio stream without video, its PES packets carrying
  the program clock.
- Parametric stereo's hybrid bands in `pieria_aac::ps::hybrid`: how the lowest QMF subbands split
  for the 10-, 20- and 34-band setups and join back, and the band every subband follows,
  measured from ffmpeg's decoder. Streams that carry parametric stereo are still refused.
- Parametric stereo's decorrelated signal in `pieria_aac::ps::decorrelate`: the all-pass chains,
  delays and transient gain of the 10-, 20- and 34-band setups, measured from ffmpeg's decoder.
  Streams that carry parametric stereo are still refused.
- Parametric stereo's two channels in `pieria_aac::ps::mix`: each band's mix of the mono and
  decorrelated signals by IID and ICC, turned by IPD and OPD, moving from envelope to envelope
  and across changes between the 20- and 34-band grids, measured from ffmpeg's decoder. Streams
  that carry parametric stereo are still refused.
- HE-AACv2 decoding: `pieria_aac::Decoder` makes a mono core's two channels with parametric
  stereo where its SBR data carries it, frame by frame as ffmpeg does, frames without the data,
  refused frames and frames without SBR included. Streams that carry parametric stereo, or
  whose config signals it, are no longer refused.
- `pieria-aac` decodes AAC at 7350 Hz, as ffmpeg does, with the scale factor bands and TNS reach
  measured from ffmpeg's decoder alone: the same as 8000 Hz's.
- AAC in LATM, as DVB broadcasts carry it: `pieria_headers::latm` reads LOAS frames and their
  AudioMuxElements as ffmpeg's decoder reads them. The probe names it `aac_latm`, in transport
  streams (stream type 0x11) and in ffmpeg's Matroska `A_MS/ACM` tracks, with profile, rate and
  channels as ffprobe reports them. `pieria-audio`, and so `pieria loudness`, decode it, AAC LC,
  HE-AAC and HE-AACv2. `pieria remux` copies it from Matroska into MPEG-TS segments, byte for
  byte as ffmpeg's HLS muxer does.
  Damaged streams are read frame by frame: a sync word found after damage counts only when
  another follows the frame, an element that doesn't read is stepped over, and a config that
  changes the stream ends the job as unsupported instead of shortening it.
- `pieria-aac` decodes AAC whose channel configuration is 0 by its program configuration, in
  the config (MP4, Matroska) or in a frame (ADTS, as ffmpeg's encoder writes 2.1, quad,
  hexagonal, 6.1, 7.1 wide and octagonal), with the channel order and speakers ffmpeg gives
  them, and programs that change from frame to frame, once their frame decodes, so a damaged
  frame can't change the channels of the rest. Programs ffmpeg lays out by its default layout
  or by dropping channels, and SBR with a program, are refused. `pieria-audio` gives their speakers, and
  `pieria-probe` their channel count in ADTS and transport streams.
- `pieria-aac` decodes AAC in channel configurations 11 (6.1, as Apple's encoder writes it) and
  12 (7.1, as ffmpeg's encoder writes it in MP4 and Matroska), with ffmpeg's channel order, and
  `pieria-audio` gives their speakers. Ordinary 7.1 AAC from ffmpeg was refused before.
- `pieria-aac` decodes AAC coupling channel elements, dependent and independently switched, as
  ffmpeg decodes them, learned from crafted streams. A frame without every coupling element its
  program lists is invalid, and a stream whose program changes to or from one with coupling
  elements is refused. `pieria-headers` gives the channel count of a program with coupling
  elements, without them, as ffprobe counts.
- `pieria_alac::decode_threaded`: decodes an ALAC stream's frames on several threads at once,
  handing each frame, or its error, to the caller in order as `Decoder::decode` gives it.
- `pieria-aac` decodes HE-AAC and HE-AACv2 whose channels a program configuration of one
  single channel or one pair gives, in the config or in frames, to the samples ffmpeg gives.
  `pieria-audio` names a mono core's two channels the front pair, as for configuration 1.
  SBR under a program of more elements, or one that changes the channels, stays refused.
- `Threads::free`: as many threads as the machine has cores free when a job starts, for hosts
  that run batch jobs. On Linux an idle machine is seen at once from `/proc/loadavg`, and a busy
  one is measured from `/proc/stat` over 50 ms.
- `pieria gpu`: lists the machine's Vulkan devices as JSON (name, vendor, driver and its
  version, Vulkan version, PCI bus) and, for each video codec operation the driver offers
  (H.264, H.265, AV1 and VP9 decoding; H.264, H.265 and AV1 encoding), the profiles, chroma
  formats and bit depths it accepts, picture sizes, reference picture counts, picture formats,
  and an encoder's rate control modes, quality levels and highest bitrate. A machine without a
  Vulkan library, driver or device gets a report saying so and exit status 4.
- `pieria-quality` scores raw video frames against their source with SSIM, written from the
  paper, with its Gaussian window or with the 8×8 blocks ffmpeg's `ssim` filter reports, and
  `pieria ssim REFERENCE COPY --width W --height H --format FORMAT` prints each frame's scores
  per plane, and their means, as JSON. For testing and benchmarking GPU encoders.
- `pieria-headers`: H.264's sequence and picture parameter sets in full (`h264::parse_sequence`,
  `h264::parse_picture`), with scaling matrices after their fall-back rules, the VUI's HRD
  parameters and bitstream restriction, and slice groups.
- `pieria-headers`: H.264 slice headers up to the slice data (`h264::parse_slice_header`), with
  reference list modifications, prediction weights, reference picture marking and where the
  slice data starts; and picture order counts of all three types (`h264::PicOrderCntState`).
- `pieria gpu-encode`: encodes raw 8-bit 4:2:0 pictures (NV12, or yuv420p converted on the CPU)
  to H.264 on a GPU through Vulkan Video, a segment at a time: each segment of `--gop` pictures
  starts with the parameter sets and an IDR picture and decodes on its own. Constant QP, CBR or
  VBR and the driver's quality levels, where the driver offers them; the high-quality tuning
  mode where it takes it. Prints a summary as JSON (device, level, sizes, pictures, bytes, and
  the time encoding took). Exit status 4 when no GPU here can encode the settings.
- H.264 encoding on NVIDIA GPUs through NVENC (`pieria-nvenc`): raw NV12 or planar 4:2:0
  pictures in fixed segments, each an IDR picture after the parameter sets then P pictures, at
  constant QP, CBR or VBR, with NVIDIA's presets and tunings and optional lookahead and adaptive
  quantisation; `pieria nvenc-encode` measures it.
- `pieria-headers`: H.264's decoded picture buffer for GPU decoding (`h264::Dpb`): a slot for
  each picture, reference picture marking with memory management operations, frames inferred
  for gaps in `frame_num`, and output in order; the buffer's size from the VUI or the level
  (`h264::dpb_frames`, `h264::slot_count`).
- `pieria-headers`: H.264's reference picture lists for each slice (`h264::Dpb::lists`), in
  their initial order for frames and fields and after the slice's modifications, with each
  entry's slot as a GPU decoder takes it.
- `pieria-gpu`: for H.264 decoding on a GPU, whether a device decodes a stream's profile,
  picture layout, sizes and level, and the stream's parameter sets as Vulkan's video headers
  describe them.
- `pieria-gpu`: the front end of H.264 decoding on a GPU (`decode::Stream`): takes a stream a
  NAL unit at a time, gathers each picture's slices, keeps the decoded picture buffer, and says
  what a GPU decoder must do next: decode a picture into a slot with its references, fill a
  frame inferred for a gap, or read a picture out in output order. Baseline, Main and High at
  4:2:0 and 8 bits, as frames (MBAFF included); what else a stream needs is refused with the
  reason.
- `pieria-gpu`: an H.264 decode session on a GPU through Vulkan Video: its device, pictures,
  buffers and queues, and session parameters that follow the stream's parameter sets.
- `pieria gpu-decode IN -o OUT [--device N]`: decodes an H.264 Annex B stream on a GPU through
  Vulkan Video and writes the pictures in output order as raw NV12, cropped, then prints a
  summary as JSON (device, profile, sizes, pictures, and the time decoding took). Exit status 4
  when no GPU here decodes the stream.
- `pieria-gpu`: `Gpu::h264_decoder`, an H.264 decoder that decodes on a GPU through Vulkan
  Video and hands on each picture as NV12, cropped, in output order, opening its session on the
  first device that decodes the stream. Checked picture by picture against ffmpeg's decoder on
  NVIDIA's driver and on AMD's RADV.
- `pieria-headers`: HEVC picture order counts (`hevc::PicOrderCntState`) and the decoded picture
  buffer (`hevc::Dpb`): slots for GPU pictures, reference picture sets with the pictures made up
  where a stream starts at a CRA or BLA picture, RASL pictures skipped after a random access,
  each slice's reference lists with their modifications, and output in order with the reorder
  count, latency and `pic_output_flag`.
- `pieria-headers`: HEVC video, sequence and picture parameter sets in full, for decoding on a
  GPU (`hevc::parse_video`, `hevc::parse_sequence`, `hevc::parse_picture`): profile, tier and
  level with sub-layers, buffering, scaling lists with prediction, short-term reference picture
  sets with prediction from each other, long-term pictures, PCM, VUI and HRD parameters, tiles,
  wavefronts, deblocking and the range extensions; and NAL unit headers (`hevc::nal_header`).
- `pieria-headers`: HEVC slice segment headers up to the slice data
  (`hevc::parse_slice_header`), dependent slice segments included, with the slice's own
  short-term set and its size in bits, long-term pictures, list modifications, prediction
  weights, entry points and where the slice data starts.
- `pieria gpu-decode` decodes H.265 too, telling the codec by the input's name or its first NAL
  unit, writes 10-bit pictures as P010, and writes a YUV4MPEG2 stream when the output is named
  `*.y4m`. Its summary gives the bit depth and the pictures left out where decoding starts.
- `pieria-gpu`: the front end of H.265 decoding on a GPU (`decode::hevc::Stream`): takes a
  stream a NAL unit at a time, gathers each picture's slice segments, keeps the decoded picture
  buffer, and says what a GPU decoder must do next: decode a picture into a slot with its
  references and reference picture set, or read a picture out in output order. Main and Main 10
  at 4:2:0; what else a stream needs is refused with the reason.
- `pieria-gpu`: `Gpu::hevc_decoder`, an H.265 decoder that decodes Main streams as NV12 and Main
  10 streams as P010 on a GPU through Vulkan Video, cropped, in output order. Checked picture by
  picture against ffmpeg's decoder on NVIDIA's driver and on AMD's RADV.
- `pieria-headers`: AV1 frame headers in full (`av1::parse_frame_header`): frame types,
  `show_existing_frame`, references sent or set from short signaling, sizes with superres and
  from references, tiles, quantization, segmentation, delta quantizers and loop filters, loop
  filter, CDEF, loop restoration, skip mode, global motion and film grain, with what each frame
  inherits from its primary reference frame; and the eight reference slots (`av1::Refs`).
- `pieria-headers`: AV1 OBUs in the length delimited format of annex B (`av1::annex_b`) and
  temporal units (`av1::temporal_units`), with where each OBU and payload starts; and sequence
  headers in full, for decoding on a GPU (`av1::parse_sequence`): timing, decoder model and
  operating points, frame sizes and IDs, coding tools and colour configuration.
- `pieria-headers`: AV1 streams a temporal unit at a time (`av1::Stream`): tile groups with each
  tile's offset and size, redundant frame headers, operating points, random access at key
  frames, the decoded picture buffer slots of each frame and its references, and the frames
  shown.
- `pieria-gpu`: the front end of AV1 decoding on a GPU (`decode::av1::Stream`): takes a stream
  a temporal unit at a time and says what a GPU decoder must do next: decode a frame into a slot
  with its references, each tile's offset and size and the frame's OBUs from its header on, or
  read a frame out as the next shown. The Main profile at 4:2:0, 8 or 10 bits; what else a
  stream needs is refused with the reason.
- `pieria-gpu`: `Gpu::av1_decoder`, an AV1 decoder that decodes Main profile streams as NV12
  (8-bit) or P010 (10-bit) on a GPU through Vulkan Video, frames of odd sizes included, without
  film grain, and stops with an error where the driver reports a frame it failed to decode.
  Checked frame by frame against ffmpeg's libdav1d decoder on NVIDIA's driver and on AMD's RADV.
- `pieria gpu-decode` decodes AV1 too, from OBUs in the low overhead format (`*.obu`, `*.av1`)
  or IVF (`*.ivf`), told by the input's name or its first bytes; its summary counts the frames
  whose film grain was left out.
- `pieria gpu` reports VA-API beside Vulkan: each DRM render node, whether its driver started,
  the VA-API version, the driver's description, and each profile it lists with what it does with
  it (decoding, encoding, video processing) and, for decoding, the picture formats and the
  largest picture it takes. libva is loaded at run time (`pieria-vaapi`, bindings of its own);
  a machine without it reports so. The exit status is 0 when a VA-API driver started.
- AV1 decoding on NVIDIA GPUs through NVDEC (`pieria_nvenc::nvdec::Av1Decoder`): Main profile
  streams as NV12 (8-bit) or P010 (10-bit), with the same front end and film grain policy as the
  Vulkan Video decoder, checked frame by frame against ffmpeg's libdav1d decoder. It decodes the
  streams of eight tiles or more whose inter frames NVIDIA's Vulkan driver fails.
- `pieria gpu-decode --api auto|vulkan|nvdec`: by default Vulkan Video first, and NVDEC takes an
  AV1 stream over where Vulkan Video can't decode it or fails partway, going on from the frames
  already written (`redecoded_frames` in the summary).
- `pieria-gpu`: the picture shader scales pictures (down to an eighth of their size along each
  axis, or up) with a bilinear or a bicubic (Catmull-Rom) filter, and moves chroma to another
  siting (H.273's chroma sample location types 0 to 5); odd sizes included.
- `pieria-gpu`: compute shaders on pictures, GLSL compiled offline with glslang 16.7.0 and
  checked with SPIRV-Tools' validator, the SPIR-V committed (`crates/pieria-gpu/shaders/`).
  `Gpu::picture_processor` runs the first on NV12 or P010 pictures from the host: a change of
  bit depth (8 or 10) or range (narrow or full), at any size, and reports the GPU's time in the
  shader.
- H.264, H.265 Main and H.265 Main 10 encoding through VA-API on AMD and Intel GPUs
  (`pieria-vaapi`), a segment at a time: each segment an IDR picture after the parameter sets,
  then P pictures (low-delay B pictures in H.265 where the driver asks for both reference
  lists). H.264 at constant QP, CBR or VBR where the driver offers them; H.265 at
  constant QP, on drivers that take packed headers. Pieria writes the parameter sets, and at
  constant QP the slice headers, itself where the driver takes packed headers.
  `pieria gpu-encode --api vaapi` uses it, with `--codec h265` and `--pixel-format p010` for
  H.265.
- DVB subtitles decode into pictures with `pieria_subs::Dvb`, from ETSI EN 300 743: 2-, 4- and
  8-bit pixel strings with map tables and reductions, CLUT definitions in both ranges and the
  default CLUTs, display definitions with windows, progressive objects and page time-outs.
- Picture subtitles: `pieria_subs::Picture`, timed rectangles of palette-indexed pixels on the
  video's frame, drawn onto a frame and written as PNG files by `pieria_subs::png`. Blu-ray's
  PGS decodes into them with `pieria_subs::Pgs`: palette updates, objects in pieces, cropping,
  forced objects, and the colours ffmpeg gives, exactly.
- `pieria subtitles FILE [STREAM] --pictures DIR` saves a picture subtitle stream's pictures as
  PNG files and lists them with their times as JSON, each ending no later than the next starts: PGS from Matroska and Blu-ray transport
  streams, DVB from Matroska and transport streams, VobSub from Matroska and MP4.
- The probe names PGS in Blu-ray transport streams (stream type 0x90) and VobSub in MP4
  (`mp4s`, object type 0xE0) as picture subtitles, and `pieria-mp4` reads an `mp4s` sample
  entry's atoms.
- DVD subtitles (VobSub) decode into pictures with `pieria_subs::VobSub`, from Matroska's
  `S_VOBSUB` tracks with their `.idx` palette and MP4's `mp4s` tracks: start and stop delays,
  forced starts, colours and contrasts.
- `pieria keyframes` lists an AVI video stream's keyframes, with H.264's presentation times
  worked out from its picture order counts.
- `pieria remux` copies H.264 with MP3, AC-3 or AAC from AVI files into MPEG-TS or fMP4 HLS
  segments, with presentation times worked out the same way.
- `pieria probe` describes AVI files: H.264, HEVC, MPEG-4 Part 2, MPEG-2 and Motion JPEG video,
  and PCM, MP2, MP3, AC-3, DTS and AAC audio, with each stream's codec details, frame rate,
  pixel shape and the file's duration and bit rate as ffprobe gives them. A file cut short lasts
  as long as the data it still holds.
- `pieria-avi` reads AVI files: the header list, OpenDML's indexes past 1 GB and `idx1`, or a
  walk of the data where a file has no usable index; every stream's chunks with their times and
  keyframes, and files cut short read up to their last whole chunk. Its `avi_packets` example lists
  every chunk.
- Decoding MPEG-2 video on the processor (`pieria-mpeg2`), written from ITU-T H.262: Main and
  4:2:2 profiles, field and frame pictures, every prediction type, with Annex A's exact inverse
  DCT, damaged slices concealed, and a picture's rows decoded on several threads.
- `pieria decode IN -o OUT [--threads N]`: MPEG-2 video from an elementary or transport stream to
  raw planes or YUV4MPEG2, in display order at the stream's frame rate.
- `pieria convert --to aac` writes a file's first audio stream as AAC, as Melete's music
  conversion has ffmpeg make it: an M4A file with the tags given, an edit list past the encoder's
  delay and the roll group AudioToolbox needs to trim by it, or a raw ADTS stream.
- `pieria-fmp4`'s audio files can put every sample in a roll group.
- `pieria-aac` encodes AAC LC: planar float PCM in, raw frames or ADTS out, mono, stereo, 3.0,
  5.0 or 5.1 at every AAC sample rate, at a constant or average bit rate or by quality, with
  window switching and mid/side stereo band by band, on several threads with the same bytes as on
  one.
- `pieria remux` copies HEVC from AVI files into MPEG-TS or fMP4 HLS segments, with
  presentation times worked out from its picture order counts, and `pieria keyframes` lists an
  AVI HEVC stream's keyframes at the times a copy from each shows it.
- `pieria_headers::config::write_hevc_config` writes HEVC's configuration record (`hvcC`) from
  its parameter sets, byte for byte as ffmpeg writes it for an `hvc1` sample entry.
- `pieria-ts` writes HEVC, so `pieria remux --format ts` copies HEVC from Matroska and MP4 too.
- `pieria-aac`'s AAC encoder shapes the noise in time with temporal noise shaping, in long and
  short windows whose lines predict each other well, such as a burst inside a window: 0.3 to 0.7
  dB lower noise-to-mask ratio on noise bursts and up to 1.7 dB on a drum-and-chords signal.
- `pieria gpu-decode` decodes H.264 (Constrained Baseline, Main and High) and H.265 (Main and
  Main 10) through VA-API on AMD and Intel GPUs, as NV12 or P010, from the same stream front ends
  as the Vulkan decoders. `--api vaapi` asks for it; with `--api auto`, the default, H.264 and
  H.265 go through VA-API where no Vulkan device offers the codec by default and a VA-API driver
  does. The summary names the interface (`api`).
- `pieria-gpu`: the picture shader converts colours: a change of matrix (SDR BT.601 to BT.709
  and back), and HDR (PQ or HLG, BT.2020) to SDR BT.709 with Report ITU-R BT.2390's EETF from
  the stream's mastering display and content light level (1,000 cd/m2 where it doesn't say),
  gamut mapping towards each colour's luminance, and BT.1886's gamma. The SDR white is
  203 cd/m2 by default, BT.2408's HDR reference white.
- `pieria-gpu`: `set_process` on the Vulkan Video decoders puts each decoded picture through
  the picture shader on its way out, without it leaving the GPU in between, and `shader_time`
  gives the GPU's time in the shader.
- `pieria gpu-decode` takes `--scale WxH`, `--filter bilinear|bicubic`, `--depth 8|10`,
  `--matrix bt709|bt601` and `--tonemap sdr|N` (through Vulkan Video only), reading the
  stream's colour description, chroma siting and HDR light (SEI messages, AV1 metadata OBUs)
  as it goes; its summary gives the output's size and the shader's time.
- `pieria-headers`: `hdr` reads mastering display and content light level metadata from SEI
  messages and AV1 metadata OBUs.
- `pieria-mkv` writes Matroska: `Writer` takes the tracks, chapters, tags and attached files,
  then the frames in storage order, and lays out a seek head, clusters at video keyframes and
  cues; `copy` copies a Matroska or WebM file whole into a new Matroska file.
- `pieria-mkv` reads the segment's title and date (`Matroska::title`, `Matroska::date_utc_ns`).
- Rendering ASS subtitles to pictures, `pieria_ass::Renderer`: the events showing at a time as
  RGBA bitmaps with their places in the frame, drawn to match libass, with the fonts attached to
  the video and a fallback font. Styles, wrapping, line breaks, the most used override tags
  (bold, italic, font, size, colours, alphas, outline, shadow, alignment, position, fade),
  events kept apart, and right-to-left text. `pieria_ass::blend` lays them over a frame.
- `pieria_subs::styles`: every column of a script's styles, and the `[Script Info]` settings
  that change how it's drawn.
- `pieria-quality` scores decoded audio against its source with a noise-to-mask ratio and a
  signal-to-noise ratio, the measures the AAC encoder was tuned with, and `pieria nmr REFERENCE
  COPY --channels C --rate HZ [--delay SAMPLES]` prints them, with each band's ratio, as JSON.
  Raw 32-bit float input, 40 kHz and up.
- `pieria-mkv` reads, and its writer and `copy` write, a video track's HDR mastering metadata,
  chroma subsampling and siting (`Colour::mastering` and others), stereo mode and projection
  (`Video::stereo_mode`, `Video::projection`), a track's highest BlockAddID and block addition
  names, each block's additions (`Frame::additions`, as `BlockMore`: HDR10+ metadata, VP9
  alpha), tag target type names (`Tag::target_type`), and linked segments
  (`Matroska::segment_uuid`, `prev_uuid`, `next_uuid`, `Chapter::segment_uuid`).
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
- `pieria gpu-decode --subtitles FILE --subtitle-stream N`: FILE may be a Matroska or WebM file,
  whose subtitle stream N (by its place in `pieria probe`'s streams; the first subtitle stream
  by default) is burned in. Text tracks (ASS, SSA, SubRip, WebVTT) are drawn as a file of
  them is, with the fonts attached to the file offered after those of `--fonts`. Picture
  tracks (PGS, DVB, VobSub) are decoded as their times come, their frame scaled to fit the
  output with its shape kept, centred and on the bottom edge, and coded as the video is. Times
  count from the video track's first picture put out, as the decoded stream's do;
  `--video-stream N` names the video stream where a file has several. The summary counts
  subtitle pictures left out as too large (`subtitle_pictures_skipped`) and times held
  (`subtitle_times_held`).
- `pieria-headers`: `hevc::Skipping`, which pictures a decoder skips where a sequence starts.
- `pieria-subs`: `Picture::fitted` lays a picture subtitle on video of another size, and
  `durations` times Matroska blocks without a BlockDuration as RFC 9559 says, and
  `reads_matroska` says which text codecs `from_matroska` reads.
- `pieria gpu-decode --subtitle-offset SECONDS`: draws on each picture the subtitles due that
  many seconds after its time, for text and picture subtitles, from a file or a Matroska
  track, so a stream cut from its file part-way in shows what it showed in the whole file. It
  takes the seconds Melete gives ffmpeg's `-ss` (digits, up to nine after a point); a sign,
  an exponent, `NaN`, infinity or a value past 292 years gives status 2.
- `pieria gpu-decode --subtitles` on PQ and HLG pictures that aren't tone-mapped: subtitles'
  white is placed at BT.2408's HDR reference white of 203 cd/m2 (a PQ signal of 0.58, an HLG
  one of 0.75), BT.709's primaries turned into BT.2020's in linear light, and laid over the
  picture's signal. A script's `YCbCr Matrix` moves colours as its codes would on BT.709
  video. Pictures whose primaries or matrix aren't BT.2020's, or with `--matrix`, are still refused.
- `pieria-gpu`: `Process::burn_in_hdr`, `PictureProcessor::set_burn_in_hdr` and
  `picture::burn::REFERENCE_WHITE`.
- `pieria gpu-decode` decodes the H.264, H.265 or AV1 video of a Matroska, WebM, MP4 or
  QuickTime file: the stream `--video-stream N` names, or the first. Of Dolby Vision, the base
  layer is decoded; profile 5 is refused. Subtitles are burned in at the file's timestamps.
- `pieria_remux::Elementary` and `each_video_frame`: a Matroska or MP4 video track as the units
  a decoder of its elementary stream takes.
- `pieria-gpu`'s stream readers and Vulkan Video decoders take a tag for the units pushed
  (`set_tag`), which each picture put out reports (`Step::Output::tag`,
  `Overlays::tagged_bitmaps`), so a picture can be tied to the frame of a file it came from.
- Decoding Dolby TrueHD to 24-bit PCM, bit-exact with ffmpeg: the presentation of up to eight
  channels a stream carries (the bed of a stream with Dolby Atmos), from raw files, Matroska, MP4
  and transport streams, with every check the stream carries made. `pieria convert`,
  `pieria loudness` and `pieria silence` take TrueHD input.
- `pieria-dolby-vision`, behind its `dolby-vision-5` feature, which is off by default and never
  in builds for the App Store: Dolby Vision profile 5 composed and converted to HDR10 on the
  processor. Each picture's RPU drives ETSI GS CCM 001's composer (polynomial and regression
  mappings) into 12-bit IPT-PQ-c2, then its matrices take that to 10-bit BT.2020 PQ Y'CbCr, and
  its `source_min_PQ` and `source_max_PQ` give the mastering display's luminance. Without the
  feature the crate is empty.
- `pieria gpu-decode --dolby-vision 5`, with the `dolby-vision-5` feature (off by default, never
  in builds for the App Store): Dolby Vision profile 5, from an H.265 stream or a Matroska or MP4
  file, decoded through Vulkan Video and turned into HDR10 on the GPU, or into SDR with
  `--tonemap`. Each picture gets the RPU of the access unit it came from. `pieria-gpu`'s
  decoders take the RPUs through `set_reshaping`, and its picture processor through
  `set_reshaped`.
- `pieria remux FILE OUT --format mkv [--streams N,N,...]` copies streams of a Matroska or MP4
  file into a Matroska file, as Melete's make-room compression copies the streams it doesn't
  encode, and prints what it copied as JSON.
- `pieria_remux::to_matroska` copies MP4 tracks into Matroska: codec records as codec private
  data, times on the movie's timeline with the edit list's priming as codec delay, languages,
  default flags, colour, HDR mastering metadata and light levels, rotation, Dolby Vision
  configuration and chapters.
- `pieria_mkv::copy_tracks` copies chosen tracks of a Matroska file.
- `pieria_mp4::matrices` reads each track's display matrix, and `Matrix::rotation` the quarter
  turns it makes.
- `pieria_mp4::Fragments::only` walks the fragments of chosen tracks alone, holding only their
  samples.
- `pieria-ass`: a fallback font for burned-in subtitles. `Renderer::with_sources` takes
  `FontSources`, searched in order for a family a script names and for a character the chosen
  face lacks: the fonts attached to the video, the font files the host gives, folders of fonts
  (`system_folders()` lists the system's) read only when something is missing and within bounds,
  then Noto Sans Regular 2.015 (Latin, Greek, Cyrillic; SIL Open Font License 1.1), built in.
  CJK text finds a CJK font among the system's.
- `pieria licences`: prints the built-in font's copyright notice and licence.
- A "Patents" section in the README: the licence covers copyright only and grants no patent
  licence; whoever builds, ships or uses Pieria is responsible for any patent licence their use
  needs.
- `pieria-jpeg`, a baseline JPEG encoder of Pieria's own from ITU-T T.81: 4:2:0 and greyscale,
  T.81's example quantization tables scaled by a setting, and Huffman tables made for each
  picture.
- `pieria trickplay`: Melete's seek-bar previews, keyframes decoded on a GPU (or MPEG-2 on the
  processor), resized as ffmpeg resizes them, tiled into JPEG sheets, with their times as JSON.
- `pieria black-frames`: each second's share of black over a window of a video, as Melete reads
  it from ffmpeg's `blackframe`.
- `pieria_vaapi`'s H.264 and H.265 decoders can leave pictures the caller won't look at on the
  GPU (`set_wanted`).
- `pieria-nvenc`: H.265 (Main and Main 10) and AV1 (8 and 10-bit) encoding through NVENC,
  with `open_codec` and `Codec`; 10-bit pictures come as P010. Segments start at an IDR picture
  or AV1 key frame, led by the parameter sets or the sequence header; AV1 is written as OBUs in
  the low overhead format, each temporal unit checked with `pieria-headers`' AV1 reader.
- `pieria nvenc-encode --codec h265|av1`, and `--pixel-format p010` for 10-bit.
- `pieria-av1enc`, Pieria's own AV1 encoder, written from the AV1 specification: shown key
  frames at a fixed quantizer, 8 and 10 bits 4:2:0, square blocks from 8 × 8 to 32 × 32 with
  every intra mode but chroma from luma, DCT and ADST transforms, no loop filters yet. Each
  stream decodes in dav1d to the encoder's own reconstruction, bit for bit. The example
  `av1_encode` writes IVF or OBU files; there is no command for it yet.
- `pieria-gpu`: H.265 Main encoding through Vulkan Video from NV12, in closed segments as for
  H.264 (Main 10 is refused for now): `Gpu::encoder` with `encode::Codec`, `VideoEncoder` (of which
  `H264Encoder` is now another name), `encode::plan_for`, `encode::h265` (levels, block sizes),
  `h265_parameter_sets`, `check_h265_picture` and `pad_p010`.
- Decoding DTS-HD Master Audio's lossless extension (XLL) to integer PCM, bit for bit as ffmpeg
  decodes it, in `pieria-dts` and through `pieria-audio`'s jobs. Audio coded over the lossy
  core, as Blu-ray streams carry it, is still refused: the core's fixed-point decoding isn't
  specified.
- `pieria transcode FILE DIR --video N --starts NS,... --codec h264|h265`: decodes a Matroska or
  MP4 file's H.264, H.265 or AV1 video on the GPU, scales, tone-maps and burns subtitles in there,
  encodes it again through Vulkan Video, VA-API or NVENC, converts an audio stream to AAC, and
  writes MPEG-TS or fMP4 HLS segments that start at the times given, each with an IDR picture.
- `pieria transcode FILE OUT --format mp4|mkv`: the whole stream as one MP4 file with its movie
  box first (offline copies), or one Matroska file with every other audio and subtitle track,
  attachment, chapter and tag copied (make-room compression), a keyframe every 6 s.
- `pieria-mkv` says whether a track's frames come out restored (`restored`).
- `pieria-vaapi` lists the render nodes and their GPUs' places on the PCI bus without opening a
  driver (`render_nodes`), each found through its device number rather than its name.
- `pieria-gpu`'s decoders say which device they opened (`device_index`).
- Decoded pictures carry the tag of the units they came from through VA-API's decoders too, as
  through Vulkan Video's.
- `pieria-nvenc`: `push_idr` starts a segment at any picture, and `flush` takes every picture
  submitted without ending the stream.
- `pieria-h264`: an H.264 decoder that runs on the processor, for servers without a GPU that
  decodes H.264. It decodes the Constrained Baseline, Baseline, Main and High profiles in
  progressive frames at 4:2:0 and 8 bits, and hands on frames as the GPU decoders do (NV12,
  cropped, in output order, with tags). Field pictures, MBAFF, High 10, 4:2:2 and 4:4:4 are
  refused. Bit-exact frame by frame against ffmpeg's C decode (`-cpuflags 0`), weighted streams
  included.
- `pieria decode` takes H.264 Annex B streams and writes raw planes; exit status 4 for what the
  decoder refuses. It decodes on one thread and refuses `--threads` for H.264; its summary lists
  the frames' sizes where a stream changes size.
- `pieria convert --to opus` writes a file's first audio stream as Ogg Opus, as Melete's music
  conversion has ffmpeg's libopus make it, with the tags given as ffmpeg's Ogg muxer names them.
- `pieria_opus::ogg::Writer` puts Opus packets in Ogg pages, with the pre-skip and the end trim
  that make the decoded length exact.
- `pieria-opus` encodes Opus: 48 kHz mono or stereo as CELT frames of 20 ms at a variable bit
  rate from 6 to 510 kbit/s, with the reference encoder's pre-filter, transient, energy,
  allocation, spreading and stereo decisions; every packet decodes to the encoder's final range.
- Decoding DTS-HD Master Audio's lossless audio coded over the lossy core, as Blu-ray streams
  carry it, bit for bit as ffmpeg decodes it: `pieria-dts` decodes the core in the fixed-point
  arithmetic the lossless channels were coded against (`FixedDecoder`), and `pieria-audio` uses
  it. Cores using the perfect reconstruction filter, LFE interpolation by 128, joint intensity,
  sum and difference coding or scale factor adjustments are still refused.
- `pieria convert FILE OUT --to flac` writes a file's first audio stream as a FLAC file, as
  Melete's music conversion has ffmpeg make it, folded to one or two channels with `--channels`.
- `pieria convert ... --copy-tags` copies the source's tags, as Melete's `-map_metadata 0`
  does, into FLAC, ALAC, AAC, MP3 and Opus conversions; `--tag` values win for the same name.
- `pieria_probe::tags::read` reads a music file's tags as ffmpeg names them: Vorbis comments in
  FLAC and Ogg files, ID3v2.2 to 2.4 tags in MP3 files, and MP4 metadata items
  (`pieria_mp4::items`).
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
- `pieria level FILE OUT --gain DB --true-peak DBTP` levels a trailer's sound by one gain under
  a true-peak ceiling, encodes it as AAC and writes it beside the copied video in one MP4 file,
  for Melete's trailer levelling.
- `pieria_compress::limiter`, a look-ahead true-peak limiter.
- `pieria_fmp4::whole_movie` and `file_type` write a whole MP4 file of several tracks, video
  among them, its index first.
- `pieria_h264::decode_threaded` decodes H.264 pictures on worker threads, several at once, each
  waiting only for the rows of its references it predicts from; every thread count gives the same
  frames. `pieria decode` takes `--threads N` for H.264, and without it uses the cores free.
- `pieria-av1enc` codes inter frames: `Gop` puts a key frame every so many frames and inter
  frames between, each predicting from the frame before (`Encoder::encode_inter` codes one).
  Blocks are intra, or inter blocks with the motion vector stack's candidates or a vector
  found by a motion search to a quarter sample, and 64 × 64 squares may be inter blocks
  without residual. Loop filters stay off. Each sequence decodes in dav1d to the encoder's
  own reconstruction, bit for bit. The example `av1_encode` takes a key frame interval.
- `--api cpu` in `pieria gpu-decode`, `trickplay`, `black-frames` and `transcode`: H.264 decoded
  on the processor by `pieria-h264`, with the same output as the GPU path. With `--api auto`,
  the default, H.264 goes to the processor only where the machine has no GPU interface at all
  (no render node, no NVDEC library, no Vulkan device that decodes video). Fields, MBAFF frames
  and other codecs are refused with status 4; processing on the GPU with status 2.
- `pieria-av1enc` can run CDEF (`Tools::cdef`): strengths chosen per frame and a set per
  64 × 64 block, by squared error and the bits they cost. Streams decode in dav1d to the
  encoder's own reconstruction, bit for bit, with CDEF alone or after the deblocking filter.
- `pieria-av1enc` can run the deblocking loop filter: `Tools` switches it on
  (`Encoder::with_tools`, `Gop::with_tools`), with levels chosen per frame by squared error.
  Streams decode in dav1d to the encoder's own filtered reconstruction, bit for bit. Without
  it, the encoder codes what it did before.
- `pieria-av1enc` can size frames to a target bit rate (`Gop::with_rate`,
  `Rate::TargetBitrate`): each frame's quantizer is chosen from a model of its bits and a
  buffer of the bits spent so far. `Rate::ConstantQuality`, the default, keeps every frame at
  the settings' quantizer. `Encoded::quantizer` reports the quantizer a frame took. The
  example `av1_encode` takes a target as `BITS@FPS`.
- `pieria-av1enc` can run loop restoration (`Tools::restoration`): the Wiener filter, the self
  guided filter or none for each unit, with Wiener coefficients and self guided projections
  estimated by least squares and each plane's type chosen by squared error and bits.
  `Tools::ALL` now turns on the deblocking filter, CDEF and loop restoration. Streams decode in
  dav1d to the encoder's own reconstruction, bit for bit, with each filter alone and all
  together.
- AV1 encoder speed presets: `Encoder::with_preset` and `Gop::with_preset` take a `Preset`
  from 0 (every choice tried, as before) to 4. `Preset::default()`, preset 2, codes 1080p
  clips about three times faster than preset 0 for about 5% more bytes at equal quality.
- AV1 encoder threads: `Encoder::with_threads` and `Gop::with_threads` search a frame's
  superblock rows as a wavefront, write its tiles in parallel and measure the CDEF and loop
  restoration choices in parallel. Every thread count codes the same stream.
- AV1 encoder tiles: `Encoder::tiled` and `Gop::tiled` split frames into uniform or sized
  tiles, in one or more tile groups, and can carry each frame's adapted CDFs to the next
  (`Tiling`). Frames wider than 4096 samples or past 4096 × 2304 in area are coded with the
  tiles they need.
- Field pictures (PAFF) in `pieria-h264`, alone or among frames: each frame's two fields are
  decoded apart and handed on woven into one frame, bit for bit as ffmpeg's decoder gives them,
  so `pieria decode` and the `--api cpu` jobs no longer refuse them. A field whose other field
  never comes isn't handed on, as ffmpeg doesn't hand one on. MBAFF frames are still refused.
- MBAFF frames in `pieria-h264`, alone or among field pictures, bit for bit as ffmpeg's
  decoder gives them, so `pieria decode` and the `--api cpu` jobs decode every interlaced H.264
  stream of the Main and High profiles at 4:2:0 and 8 bits.
- VC-1 in Matroska (`WVC1` and `WMV3`) and transport streams is described from its own headers:
  profile, level, size, aspect ratio, frame rate, interlacing and colour; a transport stream's
  VC-1 keyframes are its entry points.
- VC-1 decoding on GPUs, for `pieria gpu-decode` and `pieria transcode` with `--api vaapi`, and
  for `gpu-decode` with `--api nvdec`: the Simple, Main and Advanced profiles, progressive and
  interlaced frame pictures, from `*.vc1` elementary streams and from Matroska. `auto` doesn't
  choose an interface for VC-1 yet, as neither has been seen to decode it exactly.
- `pieria probe` describes files that are one audio stream: FLAC, WAV, AIFF, WavPack and MPEG
  audio files, and raw ADTS, AC-3, E-AC-3, DTS and TrueHD streams, each with its codec, rate,
  channels, speakers and depth from its own headers, and its length where the file tells it or
  its frames add up to it. `pieria_wavpack::layout` reads a block's channel and rate
  sub-blocks without decoding it.
- Blu-ray LPCM 7.1 decodes, its channels stored as front left, front right, centre, side left,
  the back pair, side right and LFE, as observed from ffmpeg's encoder and decoder. It was
  refused before, its order not observed.
- `pieria-wavpack` decodes WavPack's hybrid mode: hybrid files alone to their lossy samples,
  sample for sample as `wvunpack -i` gives them, and with their correction files (`.wvc`,
  through `each_frame_corrected`, `each_frame_threaded_corrected` and
  `Decoder::block_corrected`) to the lossless samples. Its `wavpack_decode` example takes
  `correction WVC`.
- `pieria_core::Source::companion`: a second file that completes a source, such as a WavPack
  correction file. `pieria-audio` decodes a WavPack file with its companion, and the command
  line's audio commands (`pcm`, `loudness`, `convert`, `transcode` and the others) give a
  `.wv` file the `.wvc` file beside it.
- `pieria-wavpack`'s `MatroskaCorrections` reads the correction blocks a hybrid WavPack track's
  Matroska blocks carry (BlockAddID 1, as the Matroska codec mappings lay them out), for
  `Decoder::block_corrected`. `pieria-audio`, and so the audio commands, decode such tracks to
  their lossless samples, and lossy where a block carries none.
- `pieria-dts` decodes the DTS core's extensions: XCH (6.1), XXCH (channels beyond 5.1) and X96
  (96 kHz), in the core frame or a DTS-HD substream, and each decoded frame names its channels'
  speakers and says whether it holds all of the frame's audio, and whether damaged extension
  data were left silent, the core kept. `pieria-audio` now decodes DTS
  ES, DTS 96/24 and DTS-HD High Resolution streams without XBR rather than refusing them.
- `pieria-dts` decodes XBR, the DTS-HD extension substream's extra resolution for the core's
  channels and those XCH and XXCH add, so `pieria-audio` decodes DTS-HD High Resolution streams
  with XBR rather than refusing them.
- `pieria_dts::FixedDecoder` decodes the core's XCH, XXCH and XBR extensions in fixed point, so
  DTS-HD Master Audio over a core with them decodes bit for bit; over X96 it is still refused.
- `pieria_dts::FixedDecoder` decodes a 48 kHz core at 96 kHz, through X96's 64-band filter bank
  in fixed point, under DTS-HD Master Audio's lossless audio at 96 kHz, with or without X96, so
  `pieria-audio` decodes such streams bit for bit rather than refusing them.
- `pieria-dts` decodes XBR over X96, so DTS-HD High Resolution streams at 96 kHz with XBR
  decode rather than being left to ffmpeg.
- `pieria_h264::Decoder::set_planar` hands frames on as three planes, Y, Cb then Cr, rather than
  as NV12; `pieria decode` uses it for H.264, so its frames are no longer interleaved and split
  again on their way to the output.
- `pieria_dts::LbrDecoder`: the tonal part of DTS Express (DTS-HD LBR) streams' embedded stereo
  downmix, as measured from ffmpeg's decoder. Every frame is marked incomplete until the residual
  part is decoded too; hosts still leave DTS Express to ffmpeg.
- VP9 decoding on GPUs, for `pieria gpu-decode` with `--api vaapi` or `--api nvdec`: profile 0,
  and profile 2 at 10 bits, from IVF and from Matroska, WebM and MP4. `auto` doesn't choose an
  interface for VP9 yet, as Pieria has no Vulkan Video VP9 decoder.
- `pieria-gpu`: AV1 encoding through Vulkan Video (`VK_KHR_video_encode_av1`), Main profile at 8
  bits from NV12 and 10 bits from P010, in closed segments with constant quantizer index, CBR or
  VBR: `encode::Codec::{Av1, Av1_10}`, `encode::plan_av1`, `encode::av1` (the driver's answers,
  levels, the sequence header asked for, each frame's plan and its check, and the checks on the
  sequence header and frames the driver writes), `Segment::av1` and `Plan::picture_extent`. Every
  inter frame is predicted from its segment's key frame alone, as the one driver tried kept
  reconstructions of inter frames that its own stream doesn't decode to.
- `pieria gpu-encode --codec av1` (with `--pixel-format p010` for 10 bits) writes AV1 OBUs in the
  low overhead format through Vulkan Video; `--qp` is the quantizer index, 90 by default, and a
  segment holds at most 128 pictures. Under a constant quantizer the stream claims the level of its
  size and frame rate, as NVENC's AV1 does.
- `pieria_dts::LbrDecoder` adds the residual part's noise in subbands 2 to 9, scaled by grid 1,
  as measured from ffmpeg's decoder. Frames stay incomplete and hosts still leave DTS Express to
  ffmpeg.
- `pieria transcode --codec av1 --encoder vulkan` encodes AV1 through Vulkan Video into fMP4
  segments, MP4 or Matroska (`av01` with `av1C`, `V_AV1`); `--encoder auto` and MPEG-TS don't
  take AV1 (status 2). Without `--qp` or `--bitrate` it's VBR at a quarter of the bitrate the
  level of the picture's size and rate allows (3 Mbit/s at 1080p30, level 4.0).
- `pieria-fmp4`: `VideoCodec::Av1`, an `av01` sample description with its `av1C` record, and
  the `av01` brand in the file type of files and init segments that carry AV1.
- `pieria-headers`: `av1::write_av1_config`, the AV1 configuration record around a sequence
  header OBU.
- `pieria_dts::LbrDecoder` adds the residual part's noise in subbands 10 to 31 as well, with
  the aliasing cancellation between subbands, as measured from ffmpeg's decoder. Frames stay
  incomplete and hosts still leave DTS Express to ffmpeg.
- `pieria_dts::LbrDecoder`: DTS Express (DTS-HD LBR) time samples of subbands 2 to 5, under every
  quantizer, with the high resolution grids' grid 2 and grid 3 values that scale them, as measured
  from ffmpeg's decoder. Frames stay marked incomplete; hosts still leave DTS Express to ffmpeg.
- `pieria_dts::LbrDecoder`: DTS Express (DTS-HD LBR) time samples of subbands 0 and 1 and the LPC
  synthesis of subbands 0 to 2, as measured from ffmpeg's decoder; its left and right channels
  now differ. Frames stay marked incomplete; hosts still leave DTS Express to ffmpeg. LPC filters
  that diverge in single precision leave their frame's samples as read, so output stays finite,
  and frames whose LPC synthesis can't be relied on to match ffmpeg's are marked so that they
  stay incomplete.
- `pieria_dts::LbrDecoder`: DTS Express (DTS-HD LBR) second time samples chunk, the time samples
  of up to 12 subbands from 6 to 31 with their grids 2 and 3, as measured from ffmpeg's decoder.
  Frames stay marked incomplete; hosts still leave DTS Express to ffmpeg.
- `pieria_dts::LbrDecoder`: DTS Express (DTS-HD LBR) grid 1's stereo part, the gains that set the
  embedded stereo downmix's left and right residual apart, as measured from ffmpeg's decoder.
  Frames stay marked incomplete; hosts still leave DTS Express to ffmpeg.
- `pieria_dts::LbrDecoder`: DTS Express (DTS-HD LBR) frames without grid 1 get the floor of noise
  ffmpeg's decoder adds there. Frames stay marked incomplete; hosts still leave DTS Express to
  ffmpeg.
- VP9 decoding through Vulkan Video, for `pieria gpu-decode --api vulkan` and
  `Gpu::vp9_decoder`: profile 0, and profile 2 at 10 bits, on a device whose driver offers
  `VK_KHR_video_decode_vp9`. `auto` still doesn't choose an interface for VP9.
- VP9 in `pieria transcode`, `pieria trickplay` and `pieria black-frames`, decoded as
  `gpu-decode` decodes it; VP9 pictures through the picture shader (`--scale`, `--depth`,
  `--matrix`, `--tonemap`) and subtitle burn-in on Vulkan Video, with the colour the frames'
  headers signal and the container's primaries and transfer.
- AV1 encoder preset 5, a fast search for encoding while playing: each block of an inter
  frame is decided once from a cheap motion search. On 1080p clips it takes about a tenth of
  preset 4's processor time for about a fifth more bytes at equal quality.
- `pieria transcode --api nvdec` decodes AV1, VC-1 and VP9 through NVDEC, each picture at its
  frame's time in the file, and processes NVDEC's pictures (scaling, tone mapping, a change of
  depth, burned-in subtitles) through the picture shader on the same GPU's Vulkan device.
- `pieria transcode` with `--api auto` decodes VC-1's Advanced profile through NVDEC where
  NVIDIA's libraries load; the Simple and Main profiles stay refused with status 4.
- `pieria probe` reports VP9's bit depth and colour, read from its first key frame's header
  with the container's colour beside it.
- Tone mapping VP9 takes the mastering display and MaxCLL from Matroska's and WebM's `Colour`
  element.
- `pieria-aac`: `Encoder::numbered_from` numbers an encoder's frames from a later frame of a
  stream, and `encoder::BATCH` is public. `pieria-resample`: `Resampler::blocks` gives the FFT
  block sizes.
- `pieria probe` gives a file's tags (`tags`), each name in lower case: title, artist, album,
  album artist, composer, narrator and the rest, for FLAC, Ogg, MP3, MP4 and M4A files, and
  for Matroska and WebM files their segment title and the tags about the whole file, named as
  ffprobe names them.
- MP4 tags read for conversions include the description, synopsis, show, episode, network,
  keywords, season, media type, HD and gapless flags.
- `pieria probe` numbers attachments as ffprobe numbers its streams (`index`) and marks cover
  pictures (`attached_pic`), and lists the cover pictures of FLAC, MP3 and MP4 files.
- `pieria packets FILE [STREAM] [--intervals SPEC]` lists one stream's packets, with
  presentation and decode times and keyframe flags, within stretches of time written as
  ffprobe's `-read_intervals`, read from a seek point: Matroska's cues, MP4's and AVI's
  indexes, and a bisection of transport streams. Matroska's decode times are worked out from
  the order frames are shown.
- `pieria probe` gives Ogg Opus and FLAC files' start time (`start_ns`) as ffprobe gives it.
- `pieria probe` tells H.264 and AV1 streams whose configuration record holds no parameter sets
  (`parameter_sets_in_stream_only`), as it did for HEVC, and reads their details from the first
  frame.
- `pieria probe` gives the chapters of MP3 files' ID3v2 chapter frames, FLAC and Ogg files'
  `CHAPTERxxx` comments, and MP4 files' Nero chapter lists, as ffprobe reads them.
- `pieria probe` gives MP4 tracks' names and their forced, commentary, hard-of-hearing and
  audio-description roles, and Ogg streams' languages and titles from their comments.
- `pieria probe` gives each stream's duration (`duration_ns`): Matroska's `DURATION` tags, MP4
  tracks' media headers and edits, transport streams' first and last packets, Ogg streams' last
  granule positions and AVI stream headers, as ffprobe gives them.
- `pieria probe` gives each video stream's average frame rate (`average_frame_rate`) beside its
  base rate, as ffprobe gives `avg_frame_rate`: from an MP4 track's samples, Matroska's
  `DefaultDuration`, an AVI stream's header, or a transport stream's codec timing. HEVC's VUI
  timing is read too.
- `pieria probe` gives each stream's bit rate (`bit_rate`) where a header or table gives it, as
  ffprobe gives a stream's `bit_rate`: from AC-3, E-AC-3 and DTS frame headers, PCM's format,
  MP4 sample tables, AVI audio formats, MPEG audio's first frame in Matroska and AVI, and
  Vorbis's nominal rate.
- `pieria probe` tells HDR10+ apart from plain HDR10 (`hdr10_plus`): HDR10+ metadata in the
  first frame's H.264 or HEVC SEI messages or AV1 metadata OBUs, or in Matroska block additions.
- `pieria probe` gives the speakers of Blu-ray LPCM, and of AAC whose program configuration
  places its channels (quad, 2.1, hexagonal, 7.1 wide and others), as ffprobe names their
  layouts.
- `pieria probe` reports VP9's profile and chroma format, and takes the colour of VP9 in MP4 from
  its `vpcC` box where the file has no `colr`.
- Tone mapping VP9 from MP4 takes the mastering display and MaxCLL from the file's `mdcv` and
  `clli` boxes, or `SmDm` and `CoLL`.
- Decode wrapped DTS-HD files through the native Rust audio path. Apply
  presentation trim and preserve the lossless channels of supported
  Master Audio streams.
- Decode 48 kHz DTS-HD Master Audio when a lossless frame spans
  extension substreams, including indexed Matroska and MP4 seeks
  within the supported buffer and delay limits.
- Request all eight speakers of a compatible TrueHD or DTS-HD Master
  Audio 7.1 bed as AAC LC when copying HEVC to host-served fragmented
  MP4. Side and rear speakers stay separate. Other requests are unchanged.
- Copy compatible H.264 from Matroska into host-served fragmented MP4
  when requesting 7.1 AAC. Keep distinct side and rear speakers with
  channel configuration 12. MPEG-TS requests are unchanged.
- Host fMP4 requests can opt into Dolby Vision profiles 5, 7, 8.1 and 8.4.
  Keep both layers of single-track profile 7 and check their framing.
  Preserve the configuration and each picture’s RPU, recover complete
  in-band MP4 parameter sets and keep interleaved audio at seek boundaries.
- Keep stereo or 5.1 when converting a 48 kHz DTS-HD Master Audio track
  to AAC alongside copied AVC or HEVC video from host-supplied ranges.
  The host now stages at most eight AAC frames of decoded samples at once.
- Host-read HEVC HLS initialization segments and individual fMP4 fragments
  from indexed Matroska and MP4 sources, with HDR colour and light metadata
  and optional AAC, AC-3 or E-AC-3.
- `probe-source` and `keyframes-source` let a host supply requested byte ranges over
  standard input and output, so remote files can be inspected without a full local copy.
- `subtitles-source STREAM --to webvtt` reads an embedded text track over the
  same pipes and returns up to 8 MiB of WebVTT.
- Ask for 5.1 AAC on a selected 48 kHz TrueHD 5.1 track when copying
  AVC or HEVC video from host-supplied ranges. The stereo preview stays
  available as a separate choice.
- Request a stereo AAC preview of a selected TrueHD track while copying
  AVC or HEVC video from host-supplied ranges. The host must opt in on
  each request. Existing copy and video-only requests stay unchanged.
- `segment-source` returns a single MPEG-TS segment from MP4, QuickTime or Matroska using byte ranges supplied by the host.
- Request Profile 8.1 from a single-track Dolby Vision Profile 7 source,
  or keep only the compatible HDR10 or HLG picture of Profile 7 or 8,
  in host-supplied fragmented MP4. Both choices discard the enhancement
  layer. The original copy option still preserves it.
- Probe the length and first audio presentation of a DTS-HD file.
- `pieria-hevc`: decoding HEVC on the processor, written from ITU-T H.265: the Main and
  Main 10 profiles (4:2:0, 8 and 10 bits) with tiles, wavefronts, dependent slice segments and
  PCM, handing on NV12 or P010 frames in output order. A first stage on one thread, not yet
  reached from the command line.
- Hosts can ask for AVC IDR entry points in indexed Matroska with
  `keyframes-source STREAM --avc-idr`. A 7.1 AAC fragment can now
  include open groups of pictures after its initial IDR.
- Hosts can request independent AVC cuts and a 7.1 AAC preview from
  indexed MP4 files. The new route checks each sync sample for an IDR
  and keeps the original video timescale and configuration.
- Hosts can request an IDR index and MPEG-TS cuts from short M2TS
  clips carrying H.264 and stereo AAC. The opt-in commands use the
  existing byte range protocol and read at most 12 MiB per job.
- `pieria-av1dec`: decoding AV1 on the processor, written from the AV1 Bitstream & Decoding
  Process Specification: the Main profile (4:2:0 and monochrome, 8 and 10 bits) with every
  coding tool, the loop filters, superres and film grain, handing on NV12 or P010 frames in
  output order. A first stage on one thread, not yet reached from the command line.
- `pieria-av1-tables`: the tables of the AV1 specification, copied from its text by a script,
  for the decoder and, later, the encoder.
- `pieria_hevc::decode_threaded` decodes HEVC pictures on several threads at once, with the same
  frames, stats and errors as one thread, and `pieria_hevc::default_threads` gives the count
  ffmpeg's decoder takes.
- `--api cpu` in `pieria gpu-decode`, `trickplay`, `black-frames` and `transcode` decodes H.265
  Main and Main 10 on the processor with `pieria-hevc`, with the same output as the GPU path.
  With `--api auto`, the default, H.265 goes to the processor where H.264 does: only where the
  machine has no GPU interface at all.
- `pieria_av1dec::decode_threaded` decodes AV1 frames on several threads at once, with the same
  frames, stats and errors as one thread, and `pieria_av1dec::default_threads` gives a count for
  the machine.
- `--api cpu` in `pieria gpu-decode`, `trickplay`, `black-frames` and `transcode` decodes AV1's
  Main profile on the processor with `pieria-av1dec`, with the same output as the GPU path, film
  grain left out and counted. With `--api auto`, the default, AV1 goes to the processor where
  H.265 does: only where the machine has no GPU interface at all.
- Propose cuts and seek through long M2TS files with regular H.264
  groups and stereo AAC over bounded host reads. Each cut checks its
  own entry point and timestamps before returning any output.
- `pieria keyframes`, `loudness`, `pcm`, `silence`, `convert`, `trickplay` and `black-frames` read
  MPEG program streams (`.mpg`, `.mpeg`, `.vob`): MPEG-2 video, and AC-3, DTS, MPEG audio, AAC and
  DVD's LPCM.
- `pieria probe` describes MPEG program streams (`.mpg`, `.mpeg`, `.vob`): MPEG-2 video with
  AC-3, DTS, LPCM and MPEG audio, and DVD subpictures, each with its details and times as ffprobe
  gives them. VOB files joined end to end last as long as all their parts. MPEG-1's system
  streams and copy-protected files are refused.
- `pieria remux --audio-codec flac|alac` converts the audio beside copied video without loss, in
  fMP4, with `--channels`, `--levels` and `--compress` as `pieria transcode` takes them. Copies
  started from a later segment write the from-start copy's audio frames. Sound after a gap in the
  source's audio stays at its own time.
- `pieria-remux`: `Fmp4::add_audio` adds an audio track made anew, and `Segmenter::end_audio` lets
  video go on once the audio has ended.
- `pieria transcode --audio-codec copy|flac|alac`: audio copied beside the converted video, placed
  and timed as `pieria remux` copies it, or converted without loss in fMP4 and MP4. Runs started
  from a later segment write the full run's audio frames.
- `pieria-remux`'s `AudioCopy`, one audio track's frames with their times and its description for
  MPEG-TS or MP4, and `pieria-flac`'s `Encoder::numbered_from`.
- `pieria transcode` takes MPEG-2 video in 4:2:0 from Matroska and transport streams. It decodes it
  on the processor, and scales, tone-maps or burns subtitles into its pictures on the encoder's GPU
  where that is a Vulkan device.
- `pieria-mpeg2`'s `Decoder::set_tag` and `Picture::tag`: each frame carries the tag its bytes were
  pushed with.
- `pieria_audio::each_block_timed`, which places each block by its container's time.
- `sample_aspect_ratio` in `pieria-gpu`'s and `pieria-nvenc`'s encoder settings, and
  `pieria_remux::transport_rises`.
- `PictureProcessor::queue` and `finish` in `pieria-gpu`, and `encode_segment_from_buffers` in
  `pieria-vaapi`'s encoder.
- `pieria transcode` reads H.264 and H.265 from MPEG transport streams, M2TS among them, and from
  AVI, whose audio can only be copied. A run from a later segment of a transport stream finds its keyframe without reading what
  comes before it.
- `pieria-remux`'s `File::Ts`, `transport_start` and `transport_time`, and `Elementary::read`, which
  reads an AVI file's parameter sets.
- `pieria transcode` scales H.264 and H.265, and turns 10 bits into 8, through VA-API on GPUs whose
  driver doesn't offer Vulkan Video decoding. Such runs were refused before.
- `pieria-vaapi`'s decoders can lend their pictures on the GPU (`set_lending`, `Picture`) and
  change their size and bit depth there (`set_process`, `Process`), and its encoder takes pictures
  lent (`encode::open_beside`, `Encoder::encode_segment_from`).
- `pieria remux --audio-codec aac` turns the audio beside copied video into AAC, in fMP4 and
  MPEG-TS, at `--audio-bitrate`.
- `pieria_remux::Ts::add_aac`, for AAC made anew beside copied video.
- M2TS copies with 48 kHz AAC LC can keep mono and 5.1 sound. A
  complete packed audio packet at the edge of a seek can now supply
  the requested samples without another read.
- Melete can copy supported M2TS video at 24000/1001 fps through the
  host interface, including seeks that begin between whole clock ticks.
- `pieria gpu-decode`, `trickplay`, `black-frames` and `transcode` decode H.264 of 9 and 10 bits
  (High 10, 4:2:0), and of 8 bits in a stream that says High 10 or High 4:2:2, on the processor,
  on every machine: no GPU interface decodes it, so without a named `--api` (or `--device` in
  `gpu-decode`) it goes there by itself, where it ended with status 4 before. `transcode` brings
  its pictures to 8 bits for an H.264 output on the encoder's GPU.
- H.264 of 9 and 10 bits (High 10 and High 10 Intra, 4:2:0) in `pieria-h264` and
  `pieria decode`: frames, MBAFF frames and field pictures, bit for bit as ffmpeg's decoder
  gives them, handed on as P010. The summary of `pieria decode` gives the bit depth, of the
  stream and of each run of frames in `sizes`: above 8 bits a sample takes two bytes.
- `pieria loudness`, `pcm`, `silence` and `convert` read audio from AVI files (PCM, MP3, MP2,
  AC-3, DTS and AAC), and `pieria transcode` makes AAC, FLAC or ALAC of it. Frames that don't
  decode leave silence for as long as the file says they lasted. A variable-rate stream counted in
  bytes may not say, and sound after damage in it can then be early or late. Empty chunks take no
  time, as in ffmpeg, so sound after a gap written as such is early by the gap.
- `pieria transcode` reads MPEG program streams (`.mpg`, `.vob`): MPEG-2 video, and their audio as
  AAC, FLAC or ALAC. Lost audio is filled with silence. Files whose clock starts again, as joined
  VOB files' does, MPEG-1 video and copied audio are refused with status 4.
- `pieria_ts::ps::keyframe_before` and `each_picture_at`, and `pieria_remux::program_start`,
  `program_rises` and `program_time`.
- `pieria-h264enc`, an H.264 encoder on the processor, written from the specification: High
  profile with B pictures, at a constant quantiser or to a bit rate with a cap and a decoder's
  buffer, key pictures where asked for and at scene cuts, coded on any number of threads with the
  same bytes.
- `pieria transcode` decodes MPEG-2 through VA-API, and scales it there, where VA-API encodes it, the
  driver is Intel's iHD and it takes the stream; the pictures stay on the GPU. The processor decodes
  it elsewhere, as before. As the driver scales it, files at a fixed QP change size: two
  films came out 2 to 10 % smaller at 720 rows and up to 32 % larger at 360, a noisy test pattern
  14 % larger and three times as large.
- `pieria-mpeg2`'s `jobs::Stream` hands on a stream's pictures as a GPU decoder needs them, and
  `pieria-vaapi`'s `Vaapi::mpeg2_decoder` decodes them.
- `pieria_h264::Frame::write_planar` and `Decoder::set_in_place`: a decoded H.264 frame written
  as planes straight from the picture, with no copy of the whole frame made for it.
- A host copying video can request stereo AAC from three front speakers
  or a side-quad DTS-HD Master Audio track.
- Hosts can request a stereo AAC mix of 5.1 and 7.1 TrueHD or DTS-HD
  Master Audio when copying AVC to MPEG-TS or HEVC to fragmented MP4.
  This keeps the centre at the level of the fronts and includes the LFE.
- M2TS copies can now retain AAC LC with 3.0, 4.0 or 5.0 speakers at
  48 kHz. The helper still checks each ADTS header against the opening.
- A host can request independently playable HEVC fragments from long
  M2TS files with regular closed groups and AAC. Copies preserve BT.709
  SDR, HDR10 or HLG signalling and static HDR10 metadata.
- `pieria transcode --encoder cpu` encodes H.264 on the processor, and `--encoder auto` does where
  no GPU's encoder is usable, so a server without a GPU can convert video. With pictures decoded
  on the processor, `--scale`, `--height`, `--matrix`, `--tonemap`, `--subtitles` and 10-bit sources
  need no GPU either (`pieria-scale`).
- `pieria transcode` takes sources of an odd width or height, whose pictures it scales to the even
  size below.
- `pieria transcode --dolby-vision 5` turns Dolby Vision profile 5 into SDR with `--tonemap`, in
  builds with `dolby-vision-5`: without a GPU all of it on the processor.
- `pieria audio-check` lists timestamps to inspect for brief audio dropouts, jumps, repeated
  passages, sustained peaks and gaps or overlaps in the decoded sample timeline.
- When copying video, host requests can now convert 96 kHz stereo and
  5.1 TrueHD or DTS-HD Master Audio to 48 kHz AAC. A stereo request
  can keep the normal centre and bass mix from a 5.1 track.
- A host requesting MP4 subtitles on the movie timeline can keep bold,
  italic and underlined text in WebVTT, including after an initial delay.
- Hosts can request plain MP4 subtitles with a leading delay applied by adding
  `--mp4-timeline` to `subtitles-source STREAM --to webvtt`.
- `pieria book-source` checks a single audiobook tag area in an MP4 or FLAC before
  returning a report to the host. Ambiguous and partial metadata can use a fallback.
- `pieria transcode-source` reads video and optional copied audio from
  the host by byte range and writes HLS in a private job directory.
- Stage the tracked source of a clean release commit alongside the Linux CLI and include its digest in the release checksums.
- A local packaging check for Linux CLI builds verifies the version and architecture and stages notices and checksums for release review.
- Check a chosen VA-API, Vulkan or CPU video path with generated AVC and HEVC clips, including a seek and an independent decode of each segment.
- Check 1080p to 720p conversion and late seeking with generated six-second and one-minute video, optionally requiring playback speed.
- Maintainers can request GitHub attestations for a reviewed Linux x86-64 release tag.
  A separate read-only job checks the build, source archive and manifest against the
  new signed bundle and the public service before reporting the CLI digest for review.
- `pieria licences` prints the notices of every library linked into the program, beside the built-in
  font's.
- `pieria remux` copies H.264 and H.265 video from transport streams (`.ts`, `.m2ts`) into MPEG-TS and
  fMP4 segments, with AAC, AC-3, E-AC-3 or MPEG audio copied, or any audio Pieria decodes converted.
- Hosts can opt into 256 KiB pages for a complete input by passing
  `--batch-reads` directly after `transcode-source` with copied audio.
  The shared cache still holds at most 12 MiB.
- `transcode` and `gpu-encode` make H.265 through VA-API at a bit rate, constant or variable. It took a
  constant QP only.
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
- `pieria-vp9`: decoding VP9 on the processor, from the specification: profiles 0 and 2 at 8,
  10 and 12 bits, with frames reconstructed on worker threads. Every frame of the official
  test vectors of profile 0 is the reference's. Its loop filter, transforms and interpolation
  run on NEON and SSE4.1, and a frame is decoded in place in the planes other frames read.
  At the default threads on a small x86-64 machine it takes 0.96 times ffmpeg's time at 8 bits, 0.95
  at 10 and 1.4 at 12, in less memory.
- `pieria gpu-decode`, `trickplay`, `black-frames` and `transcode` decode VP9 of 8 and 10 bits on
  the processor with `pieria-vp9` where no GPU here decodes it, instead of ending with status 4:
  under `--api auto`, the default, with no `--device`. With `--api cpu` they decode it there
  whatever GPUs the machine has.
- `pieria transcode --api auto` resizes VP9 and changes its bit depth on Intel's VA-API driver, where
  that driver decodes it and a VA-API encoder takes the pictures, as it does for H.264 and H.265.
  Such a run ended with status 4.
- HEVC M2TS previews can copy up to sixteen independent slices per
  picture when every picture uses the same slice starts. The copy
  keeps the original AAC, colour information and HDR10 metadata.
- Copy 60000/1001 fps H.264 and HEVC from supported M2TS sources, keeping
  picture timing on seeks even when a group has an odd number of pictures.
- `pieria probe` gives Ogg Vorbis files' `start_ns`, as ffprobe's `start_time`.
- `pieria-mpeg2` and `pieria decode` decode MPEG-1 video, on the processor.
  `pieria_mpeg2::Sequence::mpeg1` says which a stream is.
- MPEG-1's `.mpg` files, and MPEG-1 video in the other containers: `pieria probe`, `keyframes`, the
  audio jobs, `trickplay`, `black-frames` and `transcode` read them.
- `pieria_headers::mpeg2::Mpeg2Sequence::mpeg1`.
- `pieria transcode --encoder cpu --codec h265` encodes H.265 at 8 and 10 bits on the processor, to a
  bit rate or at a constant quantiser, into segments and files. `--encoder auto` takes it where no
  GPU's encoder is usable, instead of ending with status 4.
- `--quality N` with them codes to a constant quality in as few bits as it takes, for making a file
  smaller: `N` is about what `-crf` is to libx265.
- Those H.265 streams say their colours, range and chroma siting and, while the pictures stay HDR,
  the source's mastering display and content light level.
- Pictures decoded on the processor are scaled, given 10 bits and have subtitles burned in at 10 bits
  there, for the processor's H.265 encoder.
- `pieria identify FILE [--full]`: says what a file really is, whatever its name, as JSON: media,
  subtitles, pictures, books and comics, or a program, shortcut, script, installer, disk image or
  archive, whether that fits the name's extension, whether a media file is all there, which data
  in it no stream or header accounts for, what its attachments and pictures really are, and
  what a text subtitle holds besides timed text, such as commands. The crate is `pieria-identify`.
- `pieria-asf` reads ASF files (`.wmv`, `.wma`, `.asf`): the header, the index, and each stream's
  frames with their times and keyframe flags. It reads the packet layouts ffmpeg writes and those that
  rewritten files showed ffprobe reading, and passes over header objects it doesn't know. Encrypted
  files aren't recognised as such.
- `pieria probe` and `pieria keyframes` read ASF files, and the jobs on sound (`pcm`, `loudness` and
  others) decode their PCM, MPEG audio, AC-3, DTS and AAC. Windows Media Audio isn't decoded.
- `pieria-mpeg4` decodes MPEG-4 Part 2 video, that of DivX and Xvid files: Simple and Advanced Simple
  Profile, on one thread or several.
- `pieria transcode`, `trickplay` and `black-frames` take MPEG-4 Part 2 video, that of DivX and Xvid files,
  from AVI, Matroska (made from AVI or not) and MP4, decoded on the processor. DivX's packed frames are taken
  apart, and frames are shown in their order.
- `pieria trickplay` and `black-frames` read AVI files.
- `pieria probe` gives MPEG-4 Part 2's pixel shape, colour and interlacing from the stream.
- `pieria gpu-decode`, `transcode` and `trickplay`: `--api nvdec` decodes H.264 (8 bits) and H.265 (8 and
  10 bits) too.
- `pieria-nvenc`: `H264Decoder` and `HevcDecoder`, NVDEC's decoders for them.
- `pieria-h264enc`: `encode_described` and `Signal`.
- `pieria-headers`: `h264::shown_as_fields`.
- `pieria-probe`: an AVI file's title, artist, date and other texts are in the report's tags.
- `pieria-avi`: `Avi::info`.
- The probe's `rotation` and `mirrored`: how a video stream's display matrix, or its Matroska
  projection, turns its pictures, as ffprobe gives it.
- `pieria_fmp4::init_segment_shown`: an init segment whose tracks have display matrices, and
  `whole_movie_shown`, a whole file's movie box with them.
- `pieria-ape` decodes Monkey's Audio files (`.ape`) of version 3.93 and later, at every level, with
  8, 16, 24 and 32-bit integers or 32-bit floats and up to 32 channels, sample for sample as their
  sources. It is ported from the maker's own decoder, under its BSD licence.
- Commands that take a file's audio take Monkey's Audio files: `pieria pcm`, `convert`, `loudness`,
  `silence` and `audio-check`. `pieria pcm --from` starts at the frame that holds the time.
- `pieria probe` describes Monkey's Audio files with their tags and pictures, and `pieria identify`
  tells them and finds those cut short.
- `pieria-mpc` decodes Musepack files (`.mpc`) of stream versions 7 and 8, trimmed to the sound's
  start and end. It is ported from the makers' own decoder, under its BSD licence.
- Commands that take a file's audio take Musepack files: `pieria pcm`, `convert`, `loudness`,
  `silence` and `audio-check`. `pieria pcm --from` starts at the packet that holds the time.
- `pieria probe` describes Musepack files with their tags and pictures, and `pieria identify` tells
  them and finds those cut short.
- `pieria-vp8`: decodes VP8 on the processor, on one thread or several.
- `gpu-decode`, `transcode`, `trickplay` and `black-frames` take VP8 video from WebM, Matroska, MP4 and
  (`gpu-decode`) IVF, always on the processor. A WebM file's alpha layer is ignored.
- `probe` gives VP8's profile, bit depth, chroma format and size.
- `pieria-h264`: `Frame::write_packed` writes a frame as NV12 or P010 from the decoded picture,
  with no copy of all of it made first.
- `pieria transcode`, `gpu-decode`, `trickplay` and `black-frames` take the video of ASF files (`.wmv`,
  `.asf`): H.264, H.265, MPEG-1, MPEG-2, MPEG-4 Part 2, VC-1 (WMV 9), VP8, VP9 and AV1, each frame at the
  time ffmpeg's decoder shows it. `transcode` takes their PCM, MPEG audio, AC-3, DTS and AAC sound.
- `pieria remux` copies H.264 and H.265 with AAC, AC-3 or MP3 from ASF into HLS segments.
- A job that writes one whole file refuses an ASF file cut short, and one that writes segments says where
  the file ends.
- `pieria transcode --speed live` has H.265 encoded on the processor keep up with playing: 1920x1080
  at 24 pictures a second on four slow x86-64 cores, in less than half the time of ffmpeg's libx265
  `ultrafast` and at better quality for the same bits. Nothing changes without it.
- `pieria transcode --api nvdec` decodes MPEG-2 (the Main and Simple profiles, 4:2:0) too.
- `pieria-nvenc`: `Mpeg2Decoder`, NVDEC's decoder for it.
- `pieria-mpeg2`: `jobs::Stream::checked`, which hands a GPU's decoder only whole pictures, with what
  damage hides made up.
- `pieria transcode --encoder cpu --codec av1` encodes AV1 at 8 and 10 bits on the processor, to a
  bit rate or at a constant quantizer, into fMP4 segments and MP4 and Matroska files.
  `--encoder auto` still refuses AV1 with status 2: the encoder has to be named.
- Those AV1 streams say their colours, range and chroma siting and, while the pictures stay HDR,
  the source's mastering display and content light level.
- VC-1 is decoded on the processor (`pieria-vc1`, written from SMPTE ST 421:2013): the Simple,
  Main and Advanced profiles' progressive pictures and the Advanced profile's interlaced frame
  and field pictures, with B pictures decoded on worker threads. `pieria gpu-decode --api cpu` takes it
  from an elementary stream, Matroska and ASF; `pieria trickplay` and `black-frames` from
  Matroska, ASF and transport streams.
- `pieria transcode` reads VC-1 from a transport stream.
- `pieria lock` prints which parts of the command's lock are on: files, network, programs.
- `pieria --require-lock COMMAND ...` runs a command only where every part of the lock is on, and
  gives status 6 otherwise.
- `pieria-av1enc`: `Preset::LIVE`, the fast search with each block's residual weighed.
- `pieria-av1enc`: `Gop::with_between` codes the pictures of preset `LIVE` in groups of up to
  2, 4 or 8, the last of a group first and the rest between two frames coded already, from
  either or from both; `Gop::push` and `Gop::flush` give the temporal units in the order the
  pictures came. On film a group of 2 takes about a tenth fewer processor cycles on one thread and
  fewer bytes at the same SSIM and PSNR, a few more at the same VMAF.
- `pieria-av1enc`: `Gop::push_planes` takes over a picture's planes, and `Gop::push_shared`
  reads a picture of 8 bits where its decoder holds it.

### Changed

- `pieria-ts`'s writer reuses its buffers between frames, and `pieria-mkv`'s `each_frame` hands
  on a block's single frame without copying it.
- `pieria-probe`: WebM's `D_WEBVTT/SUBTITLES` and `D_WEBVTT/CAPTIONS` tracks, which ffmpeg
  writes for WebVTT, are named WebVTT text subtitles.
- The planar block of decoded audio moved from `pieria-flac` to `pieria_core::audio`, beside a
  new `FloatBlock`; `pieria_flac::Block` still names it, and `BlockMd5` gives its FLAC MD5.
- Checking decoded FLAC audio against STREAMINFO's MD5 takes about a fifth less time.
- `pieria-flac` decodes in less time: 20 to 33 % less on files from libFLAC's `-8`, 1 to 29 %
  less on files from ffmpeg's level 8, measured on an aarch64 desktop and a low-power x86-64
  machine. Stereo frames of up to 30 bits are worked out in 32 bits, two channels' predictions
  run side by side, and the frame CRC and part of each prediction use vector and carry-less
  multiply instructions where the processor has them, with the same results.
- `pieria-loudness` measures the true peak itself, by ITU-R BS.1770-5's Annex 2 with a
  128-tap filter for the value halfway between samples, then shorter ones to 192 kHz or more.
  It reads within 0.25 dB of the band-limited peak on every test signal tried, where the
  `ebur128` crate's read up to 2 dB low on full-band noise and clipped mixes, so
  `pieria loudness` gives a ReplayGain peak that keeps bright masters from clipping.
- `pieria-mp3` decodes in less time: 56 % less on an arm64 desktop and 49 % less on a low-power
  x86-64 machine, now less than ffmpeg's wall time on both. Huffman codewords and their sign
  bits come from one table lookup, the long-block inverse MDCT runs four subbands at a time
  through a nine-point FFT, and the filter bank's DCT-II is halved down to small matrices. The
  output stays within the same distance of ffmpeg's.
- `pieria convert --to eac3|ac3` folds 7.1, 6.1, 7.0 and other layouts AC-3 has no place for
  into 5.1 or 5.0 with the side pair, as ffmpeg does, instead of refusing them.
- `pieria-opus` decodes in less time, now less than ffmpeg's wall time on an arm64 desktop and
  a low-power x86-64 machine: the PVQ walk takes four steps at a time with closed forms at the
  end, and the inverse MDCT's FFT works on four values at a time. A packet whose streams don't
  split is now an error no stream decodes, and a stream that fails to decode lets the others
  decode their parts before the error.
- The probe tells HE-AAC from a stream's first frame, as ffmpeg does, with its rate at any core
  rate. A mono core with SBR is reported as two channels, and as HE-AAC or HE-AACv2 by what its
  first frame carries.
- SBR's filter banks run their sums in an order the compiler turns into vector instructions,
  with the same output to the bit: HE-AAC decodes 3.3 times as fast as before.
- AAC in MP4 files from Apple's own writer, which carry an `iTunSMPB` note instead of an edit
  list, now starts after the encoder's priming and ends before its padding, as in ffmpeg. Before,
  Pieria kept both (2,112 samples more at the start of each file Apple's encoder wrote).
- An AAC stream the decoder refuses whole ends the job with an error instead of a shorter
  stream, in raw ADTS too.
- `pieria-aac` decodes HE-AAC 2.6 to 2.7 times as fast as before, now faster than ffmpeg: SBR's
  filter banks run on FFTs of 32 points instead of plain sums, the output the same but for
  rounding.
- `pieria remux` with video fails (status 5) when a start isn't a keyframe the copy meets,
  where it put the rest of the file into one segment and exited 0.
- `pieria remux` into fMP4 caps a last frame's duration at what a sample holds, where a huge
  BlockDuration failed the copy before its last segment.
- `pieria remux` without video no longer holds each Matroska block until the next frame: an
  AC-3 file copied in 37% less time on the static x86-64 build.
- `pieria-mkv`: every frame says where it sits in its block's lace (`Frame::lace`).
- `pieria-remux`: `Tracks::audio_samples` and `audio_samples` ask for audio times counted in
  samples.
- Transport stream types 0x81 (AC-3, or E-AC-3 when its frames are), 0x87 (E-AC-3) and 0x8A
  (DTS) are named by type, and type 0x05 isn't named from its packets, as ffprobe names them.
- Jobs on native FLAC files (silence, loudness, conversion) decode its frames on the job's
  threads, as they did FLAC in Ogg and WavPack files, with the same results as on one thread.
- The AC-3 and E-AC-3 encoder takes about a sixth less time for AC-3 and a tenth less for
  E-AC-3, writing the same bytes: mantissa bits are counted with one addition a bin, an AC-3
  frame's SNR offsets aren't counted twice, and the first CRC's leading word is found a byte at
  a time.
- The ALAC encoder tries its three predictor orders side by side and moves each predictor's
  coefficients at once, writing the same bytes: a quarter to a third less time on one thread on
  wide processors, 8% less on a low-power x86-64 one.
- AC-3 and E-AC-3 decode in about a tenth less time on x86-64 processors with AVX2 and BMI2:
  the inverse transform and the reading of mantissas run compiled for those instructions, with
  the same samples as before.
- DTS decodes in about a tenth less time on x86-64 processors with AVX2: the synthesis filter
  bank runs compiled for those instructions, with the same samples as before.
- Vorbis decodes in about a tenth less time: floor 1's lines are drawn in four runs side by
  side, and residues of two, four or eight values a vector are added straight into place. The
  samples are the same as before, bit for bit.
- The inverse MDCT Vorbis and AAC share takes about half the time it did on x86-64: its FFT
  works four values at a time, and its rotations read and write in order. Vorbis decodes in
  about a sixth less time and AAC-LC in about a tenth less, with the same samples, bit for bit.
- Jobs on ALAC in MP4 and Matroska (silence, loudness, conversion) decode its frames on the
  job's threads, as they did FLAC and WavPack files, with the same results as on one thread.
- `pieria silence` and `convert` use every core the machine has free when `--threads` isn't
  given, and `loudness` up to 4 of them, instead of at most 4 threads. Where the system doesn't
  report processor time, they keep at most 4. `Threads::default` is unchanged.
- The ALAC encoder batches at most 32 frames however many threads it has, and threaded FLAC
  decoding hands its workers 32 KiB of frames at a time instead of 64 KiB, so more threads hold
  less memory.
- Opus decoding takes 7 to 9 % less time on x86-64 processors with AVX2 and FMA, and 5 to 9 %
  less on arm64: CELT's synthesis and its spreading rotation fuse each multiplication with the
  addition it feeds there. The samples differ from before by rounding alone, at most 1.2e-7 of
  full scale on the test files, and are as close to ffmpeg's as before, give or take rounding
  in the last bit. Other processors give the same samples as before, bit for bit.
- Vorbis decodes in about an eighth less time on x86-64 processors with AVX2, level with ffmpeg
  on one thread, and HE-AAC in about a tenth less on every x86-64 processor: a packet's decode
  and the inverse MDCT the two share run compiled for AVX2 where the processor has it, with the
  same samples, bit for bit.
- AAC's temporal noise shaping no longer calls the C library to shift its history after every
  line. On x86-64 Linux, AAC-LC decodes in 29 % to 48 % less time and HE-AAC in up to 18 %
  less, with the same samples, bit for bit.
- AAC reads its spectral codewords with one table lookup each, the sign bits with the codeword
  and the frame's bits kept in a register, and looks up scale factor gains in a table: AAC-LC
  decodes in about 5 % less time on x86-64, with the same samples, bit for bit.
- HE-AAC's SBR works out the predictions of its inverse filtering four subbands at a time, only
  where a copy is whitened, and whitens neighbouring copies together: HE-AAC decodes in 4 % to
  9 % less time on x86-64, with the same samples, bit for bit.
- HE-AAC's SBR filter banks reorder each slot's values for their FFTs before turning them, and
  turn the FFTs' outputs all at once, so the turns vectorize: HE-AAC decodes in 2 % to 7 % less
  time on x86-64, with the same samples, bit for bit.
- HE-AAC's SBR adjusts each slot's subbands together, smooths its gains over its range alone,
  sums energies slot by slot and takes its levels' powers of two from tables: HE-AAC decodes in
  2 % to 9 % less time on x86-64, with the same samples, bit for bit.
- HE-AAC decodes in about a tenth less time on x86-64 processors with AVX2: SBR's frame decode,
  parametric stereo included, and the loops it keeps out of line run compiled for AVX2 where the
  processor has it, with the same samples, bit for bit.
- HE-AAC's SBR writes each part of the slots it joins for synthesis once, in place: HE-AAC
  decodes in 1 % to 5 % less time on x86-64, with the same samples, bit for bit.
- HE-AAC's SBR keeps each envelope's smoothing levels once instead of copying them to every
  slot: HE-AAC decodes in 1 % to 4 % less time on x86-64, with the same samples, bit for bit.
- Parametric stereo marks its conjugated bands once a frame, mixes the subbands above the split
  in one pass and reads each decorrelator input once: HE-AACv2 decodes in up to 1.6 % less time
  on x86-64, with the same samples, bit for bit.
- Decoding HE-AACv2 is about 15 % faster: parametric stereo's decorrelation, mixing and hybrid
  filters run their bands and channels side by side, with the same output.
- `pieria-headers`: `hevc::parse_sps`, the probe's reader, now reads through the full parser
  with its range checks off.
- `pieria-gpu`: `decode::Format` names the codec and bit depth, `decode::Step` takes the
  codec's picture as a type parameter (H.264's by default), and `decode::Stats` counts the
  pictures H.265 leaves out where decoding starts.
- AAC decodes faster on one thread, with the same samples: temporal noise shaping runs a copy
  of its filter for each order, with its history in registers, and a frame's last bytes are
  read without a call to the C library. `pieria-aac`'s `aac_decode` example writes stereo samples
  in one pass, into buffers it writes over rather than clears.
- AC-3 and E-AC-3 decode faster on one thread, with the same samples: exponents are written
  without a call to the C library for each group, and the mantissas' check that a frame holds
  their bits counts them only when a quick bound doesn't settle it. `pieria-ac3`'s `ac3_decode`
  example interleaves channels with each one's place in a frame fixed at compile time.
- HE-AACv2 decodes faster on processors with AVX2, with the same samples: parametric stereo
  mixes every hybrid band and subband of a slot side by side.
- HE-AAC and HE-AACv2 decode faster on one thread on x86-64 processors with AVX2, with the
  same samples: SBR's filter banks' modulation and parametric stereo's mixing are written out
  in AVX2 instructions, and parametric stereo's decorrelation and the AAC core's spectra and
  synthesis are compiled a second time for AVX2. Other processors run the code they ran
  before.
- AC-3 and E-AC-3 decode faster on one thread on x86-64 processors with AVX2, with the same
  samples: the 512-point inverse transform up to its windowing is written out in AVX2
  instructions. Other processors run the code they ran before.
- `pieria-headers`: `av1::parse_sequence_header`, the probe's reader, now reads through the full
  parser with its range checks off.
- `pieria-gpu`: `decode::Codec` has AV1, and `decode::Stats` counts the AV1 frames put out
  without the film grain their header asks for.
- `pieria-gpu`'s Vulkan tests run on one shared thread, so running them in parallel can't
  deadlock NVIDIA's driver; NVIDIA's limit of 18 Vulkan instances a process is recorded in
  `docs/observations/vulkan-video-capabilities.md`.
- Splitting H.264 and HEVC streams into NAL units skips through data that can't hold a start
  code, mostly three bytes at a step rather than one.
- MPEG-2 video decodes in about 40 % less time on one thread on aarch64 and 55 % less on a
  low-power x86-64 processor, with the same frames, bit for bit: the inverse DCT takes shorter
  ways for blocks of few coefficients, and it and forming predictions use SSE4.1 or NEON where
  the processor has them.
- `pieria-aac`'s AAC encoder spends its bits closer to where they lower the noise against the
  masks: its model's offsets are measured for AAC (14 dB below the masking energy for tones at
  every frequency, less for noise), the higher bands give way less when bits are short, and
  mid/side is taken a little more often. Average and constant bit
  rates now steer the decoder's buffer to 30% full, so they spend 99% or more of their bits
  rather than 97 to 99%, and a constant rate's stream ends on its bits to the byte.
- Release builds use link-time optimization across crates with one code unit per crate: MPEG-2
  decoding on one thread takes 3 % to 6 % less time, with the same frames, bit for bit, and the
  `pieria` binary is about 1.5 MB smaller. A full release build takes several times longer.
- `pieria-gpu`: the picture shader scales in two passes, across then down, through an
  intermediate buffer, reads the input's planes through gathers, and shapes its workgroups per
  GPU. On a low-power Intel integrated GPU it is 3.5 to 12 times faster (1080p PQ to 720p SDR:
  33 to 6.5 ms a picture), and `pieria gpu-decode` with scaling and tone mapping is faster than
  ffmpeg there. Output is unchanged within the existing test tolerances. The intermediate
  takes up to 32 MiB of GPU memory, with larger pictures done in bands.
- `pieria subtitles`: a Matroska text block without a BlockDuration lasts the track's
  DefaultDuration, else until the next block that starts later, else to the segment's end,
  rather than no time at all; picture packets without one take the track's DefaultDuration.
- `pieria gpu-decode --video-stream N` no longer needs `--subtitles`: it names the stream to
  decode from a file, and the one the subtitles of the same file are timed from.
- `pieria-aac`'s AAC encoder no longer leaves holes in the higher bands at low bit rates, which
  made voices sound rough at 64 and 96 kbit/s: noise-like bands from 4 kHz up that would be
  coded too coarsely are sent as noise bands (perceptual noise substitution), and quiet bands
  above 12 kHz are kept. Average bit rates spend what the decoder's buffer saved before the
  stream ends, so they come out at the rate asked for rather than 0.2 to 0.4% under.
- `pieria-aac`'s AAC encoder spreads its bits more evenly at average and constant bit rates below
  64 kbit/s a channel: its masks keep the low bands less far under them, so loud highs such as a
  voice's sibilants keep more of their shape in time. 128 kbit/s stereo and above, and the
  qualities, are unchanged.
- Vulkan Video's H.264, H.265 and AV1 decoders decode the next pictures while earlier ones go
  through the picture shader (scaling, tone mapping, burn-in, Dolby Vision profile 5's pass),
  where the device's decode and compute queues are separate: each picture's processing runs on
  the compute queue under a second timeline semaphore, after its copy out of the decoded
  picture. The pictures put out are the same, byte for byte, in the same order. On the two GPUs
  measured, `pieria gpu-decode` with processing took 5 to 23 % less wall time; decoding without
  processing is unchanged.
- `pieria gpu-decode --subtitles FILE [--fonts DIR]`: text whose family or characters neither
  the Matroska file's attached fonts nor `--fonts DIR` have is drawn with the system's fonts,
  else with Noto Sans, rather than not at all. A Matroska file's attached fonts are now searched
  before those of `--fonts`.
- `pieria-ass`: text after italic text moves on by how far the last italic glyph reaches past its
  advance (left to right), and a line fits its width when its ink does, as libass draws them.
  Its licence is `GPL-3.0-or-later AND OFL-1.1`, for the font built in.
- `pieria gpu-encode --codec h265` encodes through Vulkan Video by default; it was refused unless
  `--api vaapi` was given. Main 10 through Vulkan (`--pixel-format p010`) is still refused.
- `pieria black-frames` measures each chosen frame on a thread of its own while the next are
  decoded, copies only the luma where the grey needs no more, and works out a tagged frame's
  R'G'B' grey a row at a time on several threads, with the same values bit for bit. H.265's
  sub-layer non-reference pictures of the highest sub-layer are left out of decoding where they
  can't be a second's last, as H.264's and MPEG-2's are, until a frame shows more sub-layers
  than the configuration allows.
- TrueHD decoding is faster, with the same samples: 0.84 to 0.94 times ffmpeg's wall time on
  low-power x86-64, where it took up to 1.11 times, and about half its earlier time on aarch64.
- H.264 decodes on the processor 1.5 to 2 times faster: CABAC keeps its registers in locals and
  reads ahead a word at a time, the deblocking filter works out each edge's strength once and
  filters whole edges in vectorized loops, and interpolation filters a window of the reference
  by rows. Clean streams decode to the same pictures, bit for bit.
- H.264 decodes on the processor 7 to 12 % faster on one thread, with the same pictures: NEON
  and SSE2 turn vertical edges' samples into lanes for the deblocking filter and do the 4x4
  inverse transform.
- The AV1 encoder uses NEON or SSE4.1 where the processor has them for its forward
  transform, inter prediction filters and sums of differences, and measures CDEF strengths
  from neighbours gathered once per block; the streams are unchanged.
- Dolby Vision profile 5 on the GPU: conversions that need double-float arithmetic are queued
  and done by a dispatch of their own, so the few in a picture no longer hold up the rest. A
  synthetic 4K stream on a low-power GPU took 4.77 s for 60 pictures, against 5.09 s; output is
  unchanged.
- GPU processing that keeps pictures as they are (the same size, depth, range and chroma
  siting, colours kept, nothing burned in) skips the picture shader and copies the pictures out
  directly where that gives the same bytes: at 8 bits, and after Dolby Vision profile 5's pass,
  so profile 5 to HDR10 at the stream's size does. A synthetic 4K profile 5 stream on a
  low-power GPU took 4.36 s for 60 pictures, against 5.09 s; output is unchanged.
- H.264 decodes on the processor 10 to 18 % faster on one thread, with the same pictures: the
  deblocking filter's arithmetic runs in NEON and SSE2, 16 lines of an edge at a time, and
  MBAFF frames filter the left edges between pairs of one kind whole.
- H.264 decodes on the processor faster where much of a picture predicts from whole samples or
  without weights, as in clean sources, with the same pictures: motion compensation writes each
  block by its width and copies whole-sample blocks straight from the reference.
- H.264 decodes on the processor a few percent faster for streams with 8x8 transforms, with the
  same pictures: the 8x8 inverse transform runs in NEON and SSE2.
- MBAFF frames decode faster on the processor, with the same pictures: a macroblock's
  neighbour lookups are kept while it decodes, and the samples left of a block are checked once
  rather than line by line where constrained intra prediction is off.
- `black-frames` on H.264 decoded on the processor leaves out the frames after the last one it
  measures before each IDR picture, reference frames too, with the same values printed.
- H.264 decoded on the processor without `--threads` takes one worker more than the cores free
  where 2 to 4 are, which on a 4-core machine decodes up to 7 % faster.
- WavPack decodes faster, with the same samples: in stereo, up to five of a block's
  decorrelation passes run through it together, a frame at a time, instead of one pass and one
  channel at a time; the entropy coder reads a frame's two residuals in turn with each
  channel's state at hand, in hybrid and lossless blocks; a residual's logarithm is found
  without branches; the block checksum takes four samples a step; and a stereo block's
  channels are copied out in one pass. Hybrid lossy decoding takes 0.57 to 0.84 of main's
  time.
- Lossless WavPack decodes faster, with the same samples: the entropy coder takes a residual
  from the next 56 bits or more at once, topped up eight bytes at a time, where it fits there,
  instead of topping up and reading its count, code and sign one at a time; and the block
  checksum runs in eight independent lanes instead of one chain.
- `pieria pcm` writes DTS 6.1 and 6.1.1 in ffmpeg's order, the centre surround before the side
  surrounds; `pieria_audio::Decoded` counts frames handed out with damaged extension data.
- H.264 decodes on the processor faster, with the same pictures: each residual level is scaled
  as it is read instead of every coefficient of its block afterwards, and CABAC's significance
  maps are read with their contexts picked once per block.
- H.264 decodes on the processor faster, with the same pictures: inter prediction's luma and
  chroma interpolation runs in NEON and SSE2, reading a block's reference samples straight from
  the reference picture's lines where they lie inside it rather than copying them out first.
- H.264 decodes on the processor a little faster, with the same pictures: the deblocking
  filter works out each macroblock's place once rather than dividing for every edge, and sets
  up chroma edges with fewer steps.
- `pieria-dts` marks a frame incomplete where XXCH gives a layout ffmpeg's decoder doesn't decode:
  more than one channel set, an XXCH header naming speakers other than the core's, or a set's
  side surround beside the core's surround on that side. `pieria_dts::FixedFrame::complete` says
  the same for the fixed-point core, and `pieria-audio` refuses such frames, lossless audio over
  them included, so a host falls back to ffmpeg.
- H.264 decodes CABAC streams on the processor faster, with the same pictures: the arithmetic
  decoder takes a context's next state and `codIRange`'s LPS share from tables its whole state
  indexes, picks them without a branch, and holds the shared context of a level's prefix in a
  register through its bins.
- H.264 decodes on the processor faster, with the same pictures: the bit reader's load of a
  slice's last few bytes is kept out of line, away from the loops that read every bin and code.
- H.264 decoded on the processor without `--threads` takes the worker count ffmpeg's decoder
  takes by default: one more than the processors offered, at most 16, and 1 on one processor,
  whatever the load. It took one more than the free cores only where 2 to 4 were free, and 5 on
  systems without `/proc`.
- H.264 decoded on the processor's worker threads holds, on each worker, only the rows of its
  picture still being worked on, rather than the whole picture beside the copy of its rows
  that other pictures read: peak memory falls by 37 to 49 MiB for 1080p on 16 threads and by
  4 to 13 MiB on 5, below ffmpeg's at the defaults, with the same pictures.
- H.264 decoded on the processor's worker threads reads its reference pictures from whole
  planes shared with the thread decoding them, rather than line by line from copies of their
  rows, which takes 4 to 6 % off the wall time at the defaults on a 4-core machine.
- `pieria_dts::LbrDecoder` reads a DTS LBR grid 1 chunk cut short as ffmpeg's decoder does, so
  that damaged frames give the same noise.
- DTS Express (DTS-HD LBR) is decoded for hosts: `pieria_dts::Decoder` decodes a DTS-HD frame of
  LBR alone to its stereo downmix at 48 kHz, and `pieria-audio` takes DTS Express streams instead
  of refusing them up front. A frame not taken as matching ffmpeg's decoder is marked incomplete,
  and a `pieria-audio` job ends at the first such frame as unsupported, so the host leaves the
  stream to ffmpeg.
- `--api auto` decodes VP9 through NVIDIA's Vulkan Video driver, or else Intel's VA-API driver,
  the drivers seen to decode it exactly; where neither is, it still refuses VP9 (exit status 4).
- VC-1 through NVDEC in `pieria transcode` is timed by each picture's place in output order
  among the file's timestamps, so Matroska files that store VC-1's decoding times, as ffmpeg
  writes them, give the right picture times.
- AV1 frames decoded through NVDEC carry the tag of the temporal unit that shows them.
- H.264 decoding on the processor works out a macroblock's deblocking strengths all at once,
  from bit masks of its coded blocks, and an edge's thresholds once per macroblock: 2 to 5 %
  less time on one thread on x86-64.
- The AV1 encoder is 9 to 18 % faster at preset 5 with the same streams: a superblock row
  copies only the newly finished part of the row above, the picture is copied in by rows,
  inter prediction skips the filter pass of a whole-sample vector component, and the
  deblocking filter steps over places that hold no edge.
- The AV1 encoder applies the deblocking filter on its threads, with the same streams: 2 to
  4 % less wall time on 4 threads at preset 5, more on 16.
- AV1 encoder preset 5 codes blocks its motion search predicts well without residual and
  without trying their transform: about 4 % fewer bits at equal quality on 1080p clips and
  13 % less time.
- H.264 inter prediction on the processor runs fewer instructions, with the same pictures: a
  predicted block is written to the picture with its lines taken a stride at a time and each
  case's loop compiled in place, a block at a whole-sample vector is copied the same way from a
  reference plane held whole, and whether a macroblock moves as one is found by comparing rows
  of the motion grids.
- AV1 encoder preset 5 searches an inter frame's superblocks apart from one another, so they
  run on every thread at once instead of as a wavefront, and the tile's writer picks each
  block's inter mode. Streams at preset 5 change.
- H.264 decoding on the processor runs fewer instructions, with the same pictures: the luma
  and chroma interpolation filters keep each row's work for the rows after it, CAVLC residual
  blocks are read with the bits ahead held in a register, an intra-predicted block is formed
  mode by mode and written a row at a time, and emulation prevention bytes are found by a
  search that looks at one byte in three.
- The AV1 encoder filters and copies a frame's samples in place on its threads, which start
  four or five times an inter frame at preset 5 where they started nine or ten times, and deblocks an
  edge's four lines of samples at once: the same streams in less time.
- H.264 decoding on the processor runs fewer instructions again, with the same pictures: under
  `direct_8x8_inference_flag` the motion of a direct-predicted 8x8 block is worked out once
  where it was worked out for each of its four 4x4 blocks, the directional intra modes read
  their samples off one filtered line, the 4x4 inverse transform adds its residual to the
  prediction without leaving the registers, and a CAVLC block's levels are put in a loop of
  their own.
- `pieria-av1enc`: preset 5 decides each square of a key frame once, from the intra mode
  nearest its source, where it searched key frames as preset 4 does: a 1080p key frame takes
  about a third of the processor time, for 1 to 5 % more bytes at the same luma SSIM.
- H.264 decoding on the processor filters a vertical deblocking edge where its lines lie in the
  plane, from the plane's rows into vector registers and back with no copy between: 1 to 3 %
  less time on one thread on x86-64.
- `pieria-av1enc`: faster with the same streams. The inverse transform runs on four rows
  or columns at once, the quarter-sample refinement shares its interpolation's first pass
  and hands its prediction on, the eight-tap filters have x86-64 code, and the NEON filters
  skip taps that are zero: 7 to 18 % less processor time for preset 5 on one thread.
- H.264 decoding on the processor filters horizontal deblocking edges where they lie in the
  plane too, works the filter at strengths below 4 in bytes, looks an edge's thresholds up in
  a table made once for a slice's offsets, and reads the blocks across a macroblock's left and
  top edges once when it works out strengths: 3 to 6 % fewer instructions on one thread on
  x86-64.
- H.264 decoding on the processor decodes a CABAC bin with fewer instructions (the bin read
  beside the next state, the range table by range bits then state, an 8x8 block's contexts
  held on the stack through its significance map) and reads a block's neighbours inside its
  macroblock straight from the grids: 5 to 7.5 % fewer instructions on one thread on x86-64
  for CABAC streams with residual in most macroblocks.
- `pieria-av1enc`: preset 5 takes CDEF's strengths from the quantizer instead of measuring
  them, and every preset filters with CDEF on the frame's threads. At preset 5 CDEF now adds
  between a twentieth and a third to a 1080p frame's processor time on one thread, where it
  could double it, for 3 to 8 % fewer bytes at the same luma SSIM than without it.
- `pieria-av1enc`: faster with the same streams. A frame's planes and grid are kept for the
  next frame instead of allocated for each, a sequence predicts from the planes the frame
  before was reconstructed in instead of a copy, CDEF writes into kept planes, and a
  block's working vectors are kept from block to block.
- `pieria-av1enc`: faster with the same streams. CDEF's filter has NEON and SSE4.1 code,
  the fast motion search sums a block's differences in one call with SSE2 code on x86-64,
  reads whole rows where a block reaches above or below the reference, and stops a sum
  that can no longer beat the best, and the quantizer works out its steps once a block.
- H.264 CAVLC residual blocks on the processor are read with fewer instructions, with the same
  pictures: short `coeff_token` and `run_before` codes are found by the next bits with no
  count of their leading zeros, a level's suffix is read with its prefix, the reader moves one
  count a code where it moved two, and a level is scaled by one multiplication and a fixed
  shift in place of two shifts by counts held in registers.
- H.264 decoding on the processor finds the blocks beside a block with less work, with the same
  pictures: for CAVLC's block counts, CABAC's contexts and the intra modes they are read from
  where the macroblock is, not searched for from a location.
- H.264 inter prediction on the processor runs fewer instructions, with the same pictures: a
  block at a whole-sample vector predicted from one picture with no weights is copied straight
  from the reference's rows to the picture's, with no prediction between; a predicted block is
  written through a window of the plane whose rows are checked once; and weighted prediction is
  worked in vector registers (SSE2 and NEON) with one multiply-and-add for a pair of samples.
- `pieria-av1enc`: at preset 5 a target bit rate no longer overshoots on noisy pictures.
  A key frame coded again finer is taken to grow as the square of the step, and the
  quantizer moves by less where frames show their bits falling faster than the step
  grows. Streams coded to a target bit rate at preset 5 change; the others don't.
- DTS Express frames are complete where every sample is taken as within one step of 16-bit PCM
  of ffmpeg's decode, in place of a tolerance of single precision's rounding that most frames
  with LPC missed: a real track's 151 frames are all complete where 61 were, so its job no longer
  ends at frame 13 (`docs/decisions/dts-lbr.md`).
- `pieria-dts`: DTS Express (LBR) decodes about four times as fast, with the same samples and
  the same complete frames: the tonal part's transform sums its 128 output lines side by side,
  each LPC code set's coefficients and drift are worked out once a frame with the drifts'
  recursions side by side, prefix codes are read through a table, residual levels through a
  table of amplitudes, and tones go straight into the spectra without a vector each frame.
- `pieria-av1enc`: a faster deblocking filter with the same streams. Two edges side by
  side that are filtered alike go through the filter as eight lines at once, with NEON and
  SSE4.1 code that takes the samples straight from the plane's rows.
- `pieria-dts`: DTS Express (LBR) decoding runs the tonal part's DCT-IV through a 64-point FFT,
  four spectra at a time, instead of the sums of its definition, and draws noise eight values
  at a time. Samples change by rounding (at most 5.7e-6, and nearer ffmpeg's on 14 of the 16
  streams measured); the frames taken as complete are the same. A test now pins the decoder's
  output on the committed streams to its bits.
- `pieria-av1enc`: `Encoded::reconstruction` is filled only by an encoder asked for it with
  `Encoder::with_reconstruction` or `Gop::with_reconstruction`; its planes are empty
  otherwise. An encoder that isn't asked skips a copy of every frame: 1.4 to 4.2 % less wall
  time and 6 to 12 MiB less memory on 1080p encodes at preset 5, the same streams.
- `pieria-av1enc`: the arithmetic coder is faster with the same streams. It gives its bytes
  out four at a time, codes a bit at even odds a short way, and updates a CDF without a
  branch: 0.7 to 1.4 % less wall time on 1080p encodes at preset 5 on four threads on
  x86-64, and 1.7 to 3.0 % on one thread on aarch64.
- `pieria-av1enc`: on several threads a frame's tiles are written in two steps, with the
  same streams: every thread finds the symbols of superblock rows, and each tile's
  arithmetic coder takes its rows as they are ready, instead of one thread doing both for
  each tile. With the faster coder, 1080p encodes at preset 5 take 1.8 to 5.6 % less wall
  time on four threads on x86-64 and 9 to 16 % less at 20 Mbit/s on 16 threads on aarch64.
- `pieria-av1enc`: the wavefront's threads take a frame's superblock rows a tile at a time
  in turn, so rows of one tile wait for each other less often; the streams are the same.
  A high bit rate encode with many blocks tried again as intra blocks took 6.5 % less wall
  time on four threads.
- `pieria-av1enc`: the motion search's sums of absolute differences have NEON and SSE4.1
  code for each block size, and on x86-64 sum the blocks of 8-bit pictures from bytes. The
  streams are the same.
- `pieria-av1enc`: faster with the same streams. The search of each block works on samples of
  16 bits, as the planes hold them, instead of 32: 9 to 14 % less time for preset 5 on
  x86-64 with 4 threads.
- `pieria-av1enc`: faster with the same streams. Coefficients become levels, and go through
  the inverse transform, several at a time: 2 to 8 % less time for preset 5 on x86-64 with 4
  threads.
- `pieria-av1enc`: faster with the same streams. The contexts of a block's coefficients are
  worked out for the whole block at once: 1 to 3 % less time for preset 5 on x86-64 with 4
  threads.
- The AV1 encoder's preset 5 searches, filters and writes an inter frame at the same time on
  several threads, where each step waited for the one before. The streams are the same.
- Host AAC segments before a track's sound starts, or after it ends, are silent instead of
  refused. Sound missing in between is still refused.
- `pieria-hevc` decodes 2.2 to 3.6 times faster on one thread, in 39 to 74 % of the memory:
  8-bit pictures are kept in bytes, transforms skip what is zero, the loop filters run a row of
  coding tree blocks at a time, and pictures reuse each other's buffers. The pictures are the
  same, bit for bit.
- `pieria-hevc` uses SSE4.1 on x86-64 processors that have it, for interpolation and the larger
  inverse transforms: 4 to 17 % less time at 8 bits and 40 % less at 10 bits, on one thread.
- `pieria-hevc` takes 16 to 21 % less time on x86-64 at the default threads, with the same
  samples: SSE4.1 for intra prediction, weighted prediction, deblocking and sample adaptive
  offset, and finished pictures stored past the processor's caches.
- `pieria-av1dec`: pictures of 8 bits are held in bytes, which takes about a third off the
  decoder's peak memory on them.
- `pieria-av1dec`: the loop filter, CDEF, superres and loop restoration go over a frame
  together, 64 rows at a time and in place, without copies of the frame.
- `pieria-av1dec`: inter prediction works in 16-bit numbers and on whole rows, and leaves out
  the filters a whole-sample motion vector doesn't need.
- `pieria-av1dec`: symbols and coefficients are read faster, and the inverse transforms run on
  several rows or columns at once and leave out what is zero.
- `pieria-av1dec`: the CDEF filter uses NEON or SSE4.1, and the interpolation and Wiener filters
  SSE4.1, where the processor has them. CDEF's search for a direction, compound prediction and
  film grain are faster everywhere.
- `pieria-hevc` refuses streams of profiles past the range extensions', such as screen content
  coding's, whose tools it doesn't read, instead of decoding them to wrong pictures.
- `pieria-av1dec`: what is kept of a frame's blocks takes about a quarter of the memory, and
  decoding takes less time for it, most of all on several threads.
- `pieria-av1dec`: the CDEF filter takes less time, most of all in intra frames.
- `pieria-av1dec`: coefficients are read faster, with NEON or SSE4.1 where the processor has
  them, which matters most at high rates.
- `pieria-av1dec`: inter prediction is faster on x86-64 processors with SSE4.1, and warped
  blocks are on every processor.
- `pieria-av1dec`: the deblocking filter and CDEF are faster, most of all on x86-64 processors
  with SSE4.1.
- `pieria-av1dec`: decoding on several threads takes less memory, most of all at high rates and
  with film grain.
- `pieria-av1dec`: coefficients' signs and the motion a frame keeps for later ones take less time.
- `pieria-av1dec`: the inverse transforms are faster on x86-64 processors with SSE4.1.
- `pieria-av1dec`: blocks that move by whole samples are copied, and the interpolation filters
  are faster on x86-64 processors with SSE4.1.
- `pieria-av1dec`: the deblocking filter takes less time at 8 bits on x86-64 processors with
  SSE4.1, most of all in intra frames.
- `pieria-av1dec`: intra prediction takes less time, most of all in intra frames.
- `pieria-av1dec`: on worker threads a frame's rows of superblocks are painted by several
  workers at once, so the frames that predict from a costly one wait less for it.
- `pieria transcode --audio-codec flac|alac` decodes on one thread and encodes on two, and a run
  from a later segment starts reading the audio near it, where it used to decode everything
  before it.
- `pieria_audio::each_block_from` places Matroska's FLAC, ALAC, WavPack and PCM blocks on whole
  blocks, as it did other codecs' frames.
- `pieria transcode` keeps up to three pictures on the GPU at once where it scales, tone-maps or
  burns subtitles into pictures decoded on the processor or by NVDEC. MPEG-2 scaled from 1080 rows
  to 720 on a low-power machine takes a third of the time it did.
- It copies each picture once less on its way to a VA-API or NVENC encoder, and holds a segment
  in memory once while it writes it.
- `pieria pcm` decodes on a thread of its own while it converts and writes. On a low-power machine,
  20 minutes of MP3 take 45 % less time, AC-3 40 % and DTS 35 %. The bytes written are the same.
- `pieria convert --to flac` encodes on several threads (`--threads`), and takes about half the
  time by default. The files are the same.
- MP3 and DTS decode in about 15 % less time. Link-time optimization had slowed MP3 down by 12 %.
- `pieria transcode` no longer copies pictures off the GPU and back where VA-API both decodes and
  encodes them on the same GPU.
- MP3, AC-3 and DTS from AVI, MPEG transport and program streams decode with less copying: on a
  low-power machine `pieria pcm` takes up to 13 % less time on them. The samples are the same.
- `pieria transcode` encodes the next segment while it writes the last one, which takes less time
  where the output is large.
- H.264 decoding on the processor moves fewer bytes a picture: at low bit rates `pieria decode`
  takes 20 to 23 % less time for 10-bit streams on a 4-core x86-64 machine and 10 to 12 % less for
  8-bit ones, with 5 to 13 % less memory and the same pictures.
- DTS-HD Master Audio needs less work to decode short core frames,
  including on a seek. The samples and playback limits stay the same.
- Seeking through long M2TS movies uses fewer host requests. A large
  picture between the start and the requested interval no longer makes
  the search assume it has passed that interval.
- `pieria transcode` and `gpu-decode` refuse `--tonemap` beside `--matrix bt601` (status 4) and no
  longer ignore the matrix: tone-mapped pictures are BT.709's.
- `pieria-h264enc` gives each macroblock a quantiser of its own, finer where the picture is smooth
  and coarser where detail hides what is lost: 1 to 13 % fewer bits at the same SSIM or VMAF on
  the benchmark's clips of moving pictures, for 2 to 7 % more time.
- `pieria-h264enc` takes 7 to 10 % less processor time on films for the same bytes: its deblocking
  filter has vector code, and blocks too close to their prediction for any level to pay aren't
  transformed. `bench/h264_speed.py --films` measures it on two public films.
- `pieria-h264enc` takes about a fifth fewer bits on films at the same SSIM, and a sixth fewer at
  the same VMAF: pictures and macroblocks that later ones are predicted from are coded finer, 8x8
  intra blocks are tried in P and B pictures too, and scenes share bits.
- `pieria-hevc` takes 20 to 34 % less processor time on films on x86-64 at the default threads,
  with the same samples: fewer decisions taken twice, samples written once where they go, SSE4.1
  for plain predictions and residuals, and finished pictures aligned to the processor's caches.
- `pieria-h264enc` shares bits better among the scenes of a stream at a bit rate: films take 1 to 8 %
  fewer bits at the same SSIM. One synthetic clip that gets harder all along takes 1 to 2 % more.
- `pieria-h264enc` spends less time waiting, for the same bytes: a macroblock row that comes up with
  the one above is left for later and its thread takes other work, where it used to give its
  processor away again and again.
- `pieria transcode` on the processor takes up to 2 % less time for H.264 and H.265 sources:
  pictures are scaled from where the decoder holds them, and reach the encoder without a copy.
- `pieria transcode` on the processor takes 1 to 3 % less time for H.264 and H.265 sources: the
  encoder reads a picture of 8 bits that keeps its size where the decoder has it, and keeps the
  buffer of any other.
- `pieria-h264enc` takes pictures in a buffer handed over (`Encoder::push_owned`) or shared
  (`Encoder::push_shared`), with Cb and Cr in turns or apart, and `pieria-h264` and `pieria-hevc`
  let a frame's picture be kept for longer than the frame (`Frame::retain`).
- `pieria-scale` filters pictures down with one comparison a block instead of two for each row, so a
  picture takes 15 to 23 % less time to scale on x86-64 and 2 to 5 % less on aarch64, with the same
  bytes.
- `pieria-h264` takes 15 to 17 % less processor time on films on x86-64 at the default threads,
  with the same samples: what a macroblock needs is looked up once, rows are written and read
  with one check each, and SSE2 filters are compiled for each block size.
- `audio-check` can spot short repeated passages after lossy encoding and
  filters out more sustained tones that sound like a loop to the detector.
- Host AAC cuts can resample plain 192 kHz TrueHD stereo and 5.1 tracks, including
  a normal 5.1 stereo mix, to 48 kHz.
- `transcode-source` with copied audio keeps up to 12 MiB of requested
  pages in memory to avoid fetching interleaved video and audio twice.
- A transcode from a later HLS segment can skip the earlier audio payloads when copying audio from MP4. The host still supplies the sample tables and any fragment headers.
- Transcode can resize AVC and HEVC and change bit depth with both the VA-API decoder and encoder selected explicitly.
- H.264 decoding on the processor's worker threads writes each picture where the other threads
  read it, instead of copying its rows there: 2 to 5 % fewer processor cycles for two films on a
  4-core x86-64 machine and 8 % fewer for a 10-bit stream, with the same pictures.
- `pieria pcm` decodes ALAC in MP4 and Matroska on up to four threads, as the other sound commands do.
- `remux` and `transcode` write the segments that a Matroska or MP4 file cut short still holds, finish
  their list and say where the file ends. They stopped with status 5 before. `probe`, `keyframes` and
  `packets` describe what such a file holds.
- Dense M2TS seeks can use the remaining part of a search batch. When
  the soundtrack cannot reach the requested end, Pieria can decline
  the cut without fetching the whole window.
- `black-frames` leaves out the AV1 frames that nothing else is decoded from and that aren't measured,
  as it does for H.264, H.265 and MPEG-2. The answers are the same.
- `trickplay` and `black-frames` decode H.264 on the processor on fewer threads by default, which
  takes up to half the memory on machines with many processors.
- `pieria transcode` with `--api auto` decodes H.264, H.265 and AV1 on the processor where no GPU of
  the machine decodes them, and still encodes on the GPU, where it stopped with status 4 before. A
  VA-API encoder's driver scales the pictures and takes 10 bits to 8.
- `pieria-vaapi` processes pictures from host memory (`Vaapi::host_processor`).
- `pieria transcode --from N` with `--audio-codec aac`: a run from a later segment decodes AAC, AC-3,
  E-AC-3, MPEG audio, Opus and lossless sound from near its segment in Matroska, WebM and MP4, no
  longer from the file's start, and encodes its first pictures while the sound before them is made.
- MPEG-2 video on worker threads: a finished frame is given out while the next picture decodes, so a
  resize or an encoder no longer keeps the workers waiting.
- AV1 decoding on the processor takes less time (#677). On aarch64 a 10-bit 1080p-class
  stream went from 1.22 to 0.93 of ffmpeg's wall time and an 8-bit one whose blocks mostly go
  through CDEF from 1.94 to 1.24; on a low-power x86-64 machine they went from 1.09 to 0.99
  and from 1.42 to 1.38 (`docs/benchmarks/2026-12-27-av1-cpu-motion-and-neon.md`). The motion
  field keeps one vector for a block in place of seven, a compound at whole samples is the
  mean of its references' samples, and aarch64 has NEON kernels for the interpolation
  filters, CDEF and the loop filter.
- Encoding through NVENC no longer keeps a processor busy while it waits for the GPU, and `transcode
  --encoder nvenc` opens the encoder while the decoder starts (#678).
- AV1 decoding on the processor takes less time where most blocks go through CDEF. An 8-bit
  1080p-class stream of that kind went from 1.39 to 1.22 of ffmpeg's wall time on a low-power
  x86-64 machine and from 1.26 to 1.08 on aarch64, and a 10-bit stream from 1.00 to 0.94 on
  the first (`docs/benchmarks/2026-12-27-av1-cpu-cdef-windows.md`). CDEF copies the blocks
  that lie 64 samples across at once and filters luma across and down sixteen samples at a
  time, aarch64 runs the inverse transforms on NEON lanes, and x86-64 writes a frame handed
  on past the caches.
- MPEG video in AVI and transport streams is named MPEG-1 or MPEG-2 by its own sequence header,
  as ffprobe names it, rather than by the container's code.
- `black-frames` on VP9 decoded on the processor leaves out the frames after the last one it
  measures before each key frame, with the same values printed.
- AV1 decoding on the processor takes less time (#677). On a low-power x86-64 machine a
  10-bit 1080p-class stream went from 0.95 to 0.88 of ffmpeg's wall time to decode and from
  1.09 to 0.93 for the credits search, and an 8-bit one whose blocks mostly go through CDEF
  from 1.22 to 1.09 and from 1.17 to 1.01; on aarch64 the 8-bit one takes 8 % fewer cycles
  (`docs/benchmarks/2026-12-28-av1-cpu-loops.md`). The credits search has only the frames
  it measures written out, the Wiener filter's loop on x86-64 and the NEON interpolation of
  8-bit samples do what their arithmetic asks and no more, and the steps of the inverse
  transforms are written out with their constants.
- `pieria trickplay` and `black-frames` hold less memory for H.264 decoded on the processor of a machine with
  many cores: 61 MB in place of 122 for previews of a 10-bit film, 145 in place of 190 for the credits.
- MPEG-2 and MPEG-4 Part 2 decode on up to 8 threads, in place of 4, on systems that don't report how many
  processors are free.
- `pieria transcode --api nvdec --encoder nvenc`: AV1 and VP9 pictures stay on the GPU where they are
  only made up to 2.25 times smaller or taken from 10 bits to 8. On the clips measured that takes
  ffmpeg's time or a little less, in two thirds of its memory or less.
- `pieria-nvenc`: NVDEC's decoders can lend their pictures in CUDA memory (`set_lending`), and
  `Encoder::push_decoded` encodes them.
- `pieria transcode --encoder nvenc` without `--api`: AV1, H.264, H.265 and VP9 are decoded through NVDEC
  where their pictures can stay on the GPU, and as before where they can't or NVDEC doesn't take them.
- `pieria transcode --api nvdec --encoder nvenc`: VC-1 pictures stay on the GPU as AV1's and VP9's do, and
  so do H.264's and H.265's. On the clips measured that takes ffmpeg's time or less in 70 % of its
  memory or less, but for the first run on an idle GPU, which costs ffmpeg more.
- `pieria-h264`: macroblocks lost to damage follow the motion around them instead of standing still, so
  damage shows less until the next keyframe.
- VP9 is decoded on the processor on up to 12 threads, from 8, which makes decoding and transcoding
  faster on machines with more than 7 processors. `trickplay` and `black-frames` still take at most 8.
- `pieria-hevc` predicts from the nearest decoded reference where one is lost, as the GPU decoders
  do, instead of from a grey picture, which showed as grey blocks.
- `pieria-h264` reads up to 32 macroblocks of a slice before it reconstructs them, which keeps
  the code of each in a small processor's instruction cache for longer. Frames are the same.
- `pieria gpu-decode`: raw frames of H.264 and H.265 decoded on the processor are written from
  where the decoder holds them. The bytes written are the same.
- VP9 decoding on the processor takes less time on low-power x86-64 machines. On one with four
  cores the decode of a 1080p-class film went from 1.03 to 0.96 of ffmpeg's wall time at 8 bits
  and from 1.11 to 0.95 at 10 (`docs/benchmarks/2026-12-29-vp9-cpu-low-power.md`). Frames are
  written out past the processor's caches, and the loop filter's edges and the reading of
  coefficients keep their numbers in registers.
- AV1 decoding on the processor takes less time on low-power x86-64 machines. On one with four
  cores an 8-bit 1080p-class stream whose blocks mostly go through CDEF went from 1.09 to 0.99 of
  ffmpeg's wall time to decode and from 1.02 to 0.92 for the credits search
  (`docs/benchmarks/2026-12-29-av1-cpu-low-power.md`). CDEF, the transforms, the interpolation
  of narrow blocks and smooth prediction do less for each sample, and rows of other frames are asked
  for before they are read.
- `pieria-h264` decodes 8-bit streams faster on x86-64: its prediction filters use SSSE3 and
  write to the picture directly, and the arithmetic decoder looks its shifts up. Processors
  without SSSE3 run the plain Rust filters, which are slower than the SSE2 ones they had. Frames
  are the same.
- MPEG-4 Part 2 decoding takes 8 to 19 % less time on low-power x86-64 machines. On one with four
  cores the decode of an HD film went from 1.07 to 0.87 of ffmpeg's wall time, and `pieria transcode`
  of it through VA-API from 1.04 to 0.97 (`docs/benchmarks/2026-12-29-mpeg4-part2-low-power.md`).
- `pieria keyframes` gives the time every ASF keyframe is shown at. It gave the time it's decoded at for
  codecs other than H.264.
- Encoding H.265 on aarch64 processors takes 7 to 8 % fewer cycles at a constant quality and 12
  to 19 % fewer to a bit rate, with the same bytes: scaling and the inverse transform have NEON
  code.
- Encoding H.265 on aarch64 processors takes another 19 to 22 % fewer cycles at a constant quality
  and 23 to 25 % fewer to a bit rate, with the same bytes: interpolation and the sums that compare
  blocks have NEON code, and the bits of levels are counted a context at a time.
- H.265 encoded on the processor to a bit rate takes about a fifth fewer bits for the same VMAF, in
  no more time on the mean: levels are chosen by what they cost, signs are hidden among them and
  fades are predicted by weights, as at a constant quality.
- H.265 encoding on the processor looks ahead in a third of the time it took on x86-64.
- `pieria transcode --encoder nvenc` without `--api`: MPEG-2 is decoded through NVDEC where its pictures can
  stay on the GPU, and on the processor as before where they can't or NVDEC doesn't take them.
- `pieria transcode`, `trickplay` and `black-frames` scale large pictures decoded on the processor on a
  thread for every four processors, at most four, with the same result: conversions take less time
  on many cores, most of all short ones.
- `pieria-scale`: `Scaler::threaded` shares pictures whose colours are kept too, and
  `Scaler::deep_threaded` those of 10 bits.
- `pieria gpu-decode --api auto` decodes VC-1 on the processor instead of refusing it, and
  `pieria transcode`'s `auto` sends the Simple and Main profiles there, and the Advanced
  profile wherever NVDEC isn't used.
- `pieria transcode` through NVDEC ends up to 0.25 s sooner: it no longer closes NVIDIA's driver by
  hand before the process ends.
- VC-1 decodes on the processor two to three times as fast on one thread, no slower than ffmpeg,
  with the same samples and less memory: vector kernels (SSE4.1 and NEON) interpolate, transform
  and filter, prediction is written straight into the frame, and the loop filter follows decoding
  by macroblock rows.
- `pieria trickplay` and `black-frames` don't decode VC-1's B pictures at times they don't look
  at, and `black-frames` decodes only luma.
- `pieria transcode --encoder cpu --codec av1` codes with the AV1 encoder's new preset, which
  weighs each block's residual before leaving it out. Dark and slowly changing scenes no
  longer smear: at 1.5 Mbit/s and 720 lines two such clips gained 8 and 14 points of VMAF at
  the same bytes. It takes up to a quarter more processor time than before.
- `pieria transcode --encoder cpu --codec av1` takes under three quarters of the wall and
  processor time it took, for pictures of the same quality: a picture of 8 bits is searched
  on bytes, a block's levels come straight from its samples, and only the rows of a block
  that can hold a level are transformed.
- `pieria transcode --encoder cpu --codec av1` takes a quarter less wall time for pictures
  of 8 bits and a tenth less for those of 10: its
  inter frames are coded in planes that hold a byte a sample at 8 bits, with their own
  kernels, and a frame's filters are shared among the threads to its end. Jobs of 10 bits
  now take the time SVT-AV1 takes; jobs of 8 bits 1.4 to 1.7 times it, for 1.8 to 2.1.
- The same pictures score 0.2 to 0.3 higher by VMAF at the same bytes: CDEF's primary
  strength is half what it was for this preset.
- `pieria transcode --encoder cpu --codec av1` uses AVX2 on x86-64 processors that have it,
  for its eight-tap filters, CDEF, sums of differences and transforms. Its output is the
  same on every processor.
- `pieria remux` and `pieria transcode` write the last segment's list once instead of twice in a
  row, which ends a job about 10 ms sooner on ext4.
- `pieria-av1enc`'s `Preset::LIVE`, which `pieria transcode --encoder cpu --codec av1` uses,
  codes chroma with a finer quantizer than luma and spends its bits where they show. On four
  clips of film it takes fewer bytes for the same VMAF, SSIM and PSNR, most of all for the
  same chroma PSNR, and 11 % fewer instructions.
- `pieria transcode --encoder cpu --codec av1` takes over a third less wall time than it did for
  pictures of 8 bits and a quarter less for those of 10: as long as ffmpeg with SVT-AV1 at
  preset 10 or less, in a quarter to a third of the memory. It codes pictures in groups of
  two, so a segment's last pictures come out a few pictures later.

### Fixed

- Element ID 0x80 (a chapter's title) is read, as RFC 9559 made it legal; it was refused as
  reserved under RFC 8794's original rule.
- `pieria-mp4` reads the QuickTime files Apple's muxer writes, which end a sample entry's
  atoms with four zero bytes.
- `pieria-headers`: `eac3::program` takes an AC-3 frame as the program's independent substream,
  as ETSI TS 102 366 (E.1.3.1.2) says and Blu-ray discs carry E-AC-3.
- `pieria-headers`: the ADTS reader refuses headers whose two bits after the sync word aren't
  0, as no ADTS file had; MPEG audio frames, which share the sync word, were read as AAC.
- `pieria-probe`: AAC whose config signals nothing about SBR, as Fraunhofer's implicit HE-AAC
  does, was reported as plain AAC at the core's rate; the frames now decide. A mono core with SBR
  and no PS signal no longer claims a profile or channel count, as it may carry HE-AACv2's
  stereo.
- `pieria remux` copies MP4 video whose frames held back aren't known (H.264 without a bitstream
  restriction): MP4 stores decode times, so only Matroska needs that count.
- `pieria_flac::read` steps over ID3v2 tags before a FLAC file's `fLaC` marker, which some
  taggers write, instead of refusing the file.
- `pieria-audio` refuses a FLAC frame whose channels differ from its stream's STREAMINFO, as
  `pieria_flac`'s own file reader does, instead of handing on its block with the stream's
  speakers.
- The ALAC decoder keeps the predictor's coefficients to 16 bits, as ffmpeg's and Apple's
  decoders do, and refuses escaped elements the two decode differently.
- A WavPack block whose header's float flag and float details disagree is refused, instead of
  decoding float bit patterns as integer samples outside their bit depth.
- E-AC-3 and AC-3 in MP4 from `pieria convert --format mp4` carry an edit list that skips the
  encoder's 256 samples of priming, and their last frame lasts only as long as the audio, as
  ffmpeg writes them, so players start and stop where the source did.
- `pieria loudness` weighs each channel of an Opus track of mapping family 255 at 1, as
  ffmpeg's `ebur128` filter does, where it took three or more such channels as ffmpeg's default
  layout for their number. Other files whose channels name no speakers still count as that
  layout, as ffmpeg counts them.
- `pieria-dts`: a core frame followed by a DTS-HD extension substream whose header claims more
  bytes than the data holds is now `Truncated`. Before, `Decoder::decode` decoded the core and
  said the frame took more bytes than it was given. Found by the `dts` fuzz target.
- MP4 and QuickTime files whose movie header, track header, media header or edit list is
  version 1 (64-bit times) were refused as unsupported. ffmpeg writes them, for example when it
  copies a long ADTS stream into MP4. They're now read; versions above 1 are still refused.
- `pieria remux` rounds Matroska's codec delay to the nearest millisecond, as ffmpeg does,
  where it truncated it: AC-3 at 44.1 kHz now starts at -6 ms, not -5 ms. A copy from a later
  keyframe finds its cue by the same rounding.
- `pieria remux` with video times AAC, AC-3 and MP3 in MPEG-TS by counting samples, as ffmpeg
  does, where it wrote the stored times, up to 45 ticks of 90 kHz off ffmpeg's for Matroska. A
  copy from a later keyframe counts from the first audio frame after it, as ffmpeg's own copy
  from there does. Stored times still decide each frame's segment, so a restart's segments
  meet the earlier ones with no audio frame repeated or missing.
- `pieria remux` with video places laced Matroska audio through its block's duration, as
  ffmpeg does, where it placed the frames a DefaultDuration apart.
- `pieria remux` with video writes `und` as the language of an MP4 audio track whose language is
  `und`, as ffmpeg does.
- The probe names MP4's MPEG-1 and MPEG-2 audio objects (object types 0x6B and 0x69) MP3, as
  ffprobe does, where it named them `mp4a.6B` and `mp4a.69`. `pieria remux` now copies MP3 from
  MP4, with video or without, byte for byte as ffmpeg's HLS muxer writes it, and
  `pieria-audio` decodes MP3 below 32 kHz from MP4.
- `pieria remux` gives the first frames of Matroska video with B-frames the decode times ffmpeg
  gives them, stepping by a frame rounded down to whole milliseconds: at 30 fps, −67 and −34 ms
  where it gave −67 and −33 ms.
- `pieria remux` expects the first audio frame at 0 when counting samples, as ffmpeg does: AAC
  stored at 1 ms is written at 0.5 ms, where Pieria kept 1 ms.
- `pieria remux` with video puts audio decoded before the first keyframe in that keyframe's
  chunk, as ffmpeg does, where it wrote it in a chunk of its own before the keyframe.
- `pieria remux` without video lists a segment's length as ffmpeg does where the codec's frame
  isn't the stream's: a segment's first frame counts as the stream's first lasts, and MP2 that
  ffmpeg names MP3 counts its frames as 1,152 samples, where MP3's hold 576 below 32 kHz.
- `pieria remux` into fMP4 times audio from Matroska by counting samples, and starts each
  fragment where the last one ended, its last sample lasting as the file says, as ffmpeg's fMP4
  copies do. From MP4 it keeps the stored times, as ffmpeg does.
- A transport stream of audio alone is reported as lasting what ffprobe reports. Its end had
  been counted a whole packet past the last packet's time, up to a third of a second more.
- AAC in LATM is named `aac_latm` and decoded in transport streams that carry it as DVB's
  private data (stream type 0x06) or under ADTS's stream type, and ADTS under LATM's stream type
  is named AAC, as ffprobe names them by their frames.
- `pieria remux` lists the last segment of MP2 in MP4 below 32 kHz as ffmpeg does where the
  track's samples all last the same.
- A LATM stream whose first config is damaged decodes the frames after it with the stream's
  good config, as ffmpeg does, instead of losing them up to the next config.
- MP1, MP2 and MP3 in transport streams are reported with their sample rate and channels, read
  from the first frame header, as ffprobe reports them.
- A short transport stream whose first video packet is followed by frames shown before it no
  longer ends early in the probe report.
- HE-AAC: SBR now decodes as ffmpeg does across header changes, frames without SBR data and
  refused frames that it used to miss: smoothing turned off and on, headers moving the range
  while frames reach past 32, sinusoids and steps across time carried over such headers, a
  transient in a stream's first slots, frames refused while SBR is off or for a noise floor.
- AAC: streams whose config or ADTS headers name AAC SSR (object type 3) over AAC LC frames
  decode as ffmpeg decodes them, instead of being refused; frames using SSR's gain control are
  still refused. This keeps every frame of two damaged LATM streams that lost frames before.
- HE-AAC: an SBR envelope level too large for ffmpeg (an "envelope scalefactor overflow") now
  takes the energy floor, as ffmpeg's output shows, instead of leaving its band empty; a
  coupled pair shares the floor out by its balance.
- HE-AACv2: parametric stereo after refused frames now matches ffmpeg where it didn't: a refused
  frame's header counts for the frames after it, a frame refused after its extension keeps its
  IPD and OPD flag, a header with IID and ICC off keeps the grid, and a grid change ffmpeg
  doesn't count carries the decorrelator over as ffmpeg does.
- HE-AAC: after an SBR frame refused for a level or noise floor out of range, the next frames
  now step across time from what ffmpeg keeps of it: the values read up to the one refused, and
  the resolution of its last envelope.
- Loudness on ALAC in MP4 and Matroska is as fast on several threads as it was before those
  tracks decoded on the job's threads, and silence, loudness and conversion of them hold less
  memory: the frames' buffers no longer move between threads to be freed, and the decoded
  blocks reach the calling thread without a thread between that copied them again.
- HE-AACv2 streams that go quiet no longer decode several times slower from there on, on
  processors slow with subnormal floats: parametric stereo's decorrelator stores 0 in their
  place. The decoded samples are unchanged.
- Probing an MPEG-2 stream whose sequence header is followed by more than one sequence extension
  no longer multiplies the frame rate again for each one, which could overflow.
- The GPU H.264 encoder keeps the structures each picture's encode names until the GPU has
  finished that picture, as the decoder does, instead of freeing them as each command returns.
  The output is unchanged, byte for byte.
- AAC in MP4 at 88.2 and 96 kHz no longer decodes one sample past its edit list where the edit
  ends half way through a sample at half the rate: where a sample description gives the track's
  time scale halved until it fits its 16 bits, as ffmpeg writes it, the time scale counts.
- `pieria keyframes` times an AVI file's later H.264 and HEVC keyframes from the first
  keyframe's parameter sets when they carry none of their own and the file has no setup data,
  as a copy does: open-GOP H.264 keyframes were listed early, and a copy at the listed times
  failed.
- `pieria black-frames`: a leading picture of an open GOP left out before decoding, beside one
  the decoder left out, could leave a time waiting and move every later picture's time by a
  frame or two. It now takes a leading time as the decoder's does.
- H.264's decoded picture buffer (`pieria-headers`, which the GPU decoders use too) puts out the
  frames waiting at an IDR picture that changes the picture's size or the buffer's, instead of
  dropping them, so a stream joined from parts of different sizes loses no frames.
- A `pieria convert --to mp3` that fails no longer leaves an empty or partial output behind.
- Lossless channels over a core whose samples, scaled back up, pass 24 bits now come out as
  ffmpeg decodes them: the scaled core is kept to 24 bits before the residual is added.
- A CAVLC or CABAC slice that broke off inside a macroblock's residual left that macroblock's
  levels behind, and they were added to the next macroblock decoded, even in a later picture;
  they are now cleared, so damaged streams decode differently from before.
- `pieria-h264` decodes CABAC slices with `cabac_init_idc` 2, and 1 with the 8x8 transform,
  which it refused: two ranges of their context initialisation values were wrong, and now
  match ITU-T H.264's tables 9-21 and 9-24. Checked bit for bit against ffmpeg's decoder.
- `pieria-wavpack` decodes lossless 32-bit WavPack files made with `wavpack --optimize-int32`,
  whose extra bitstream (sub-block 0x2C) it refused as missing.
- Lossless 32-bit WavPack blocks that both send bits apart and shift others in, which
  `wavpack` writes for short files and some sources and ffmpeg's encoder for some, decode
  instead of being refused for an extra bitstream checksum that doesn't match.
- `pieria-wavpack` decodes hybrid WavPack with its correction file where the blocks use the
  cross-channel terms -1 and -2 (`wavpack -cc`, or `--cross-decorr` in hybrid mode), which it
  refused as not matching their checksums.
- Lossy 32-bit hybrid WavPack shifting in more than 8 ones or duplicates without sent bits
  decodes as `wvunpack -i` does: a block held at full scale gives 0x7FFFFF00, not 0.
- 32-bit hybrid WavPack made with `--optimize-int32` decodes to its source with its correction
  file, whose sent bits come in sub-block 0x2C; Pieria gave them as zeros without an error. A
  correction block missing the sent bits its main block has is refused.
- Hybrid WavPack integer blocks whose header shift is as large as their bits per sample or
  larger decode to 0, as `wvunpack` gives them, instead of samples outside their bit depth.
- `pieria transcode --from N` with `--audio`: a run from a later segment now puts its AAC frames
  where a run from the first segment puts them, at the same times and with no priming frame of
  its own, where it used to start the encoder at its own segment (frames up to 1,024 samples
  off, and a priming frame). It encodes a run-in of 512 to 528 frames before its segment and
  leaves those frames out, so a seek's audio work no longer grows with how far in it starts. Its
  audio bytes can differ from the full run's (`docs/decisions/transcode.md`). A run from a
  segment past the audio's end writes segments without audio instead of stopping with status 4.
- `pieria probe` names a Matroska file's tags in languages as ffprobe does: by the older language
  element (`summary-fre` where the file says `fre` and `fr`), and without the language too where
  the tag is marked as the default, so a title marked as English is found as `title`.
- `pieria remux --format mkv` keeps each tag's language elements and default flag as the source
  has them. It marked every tag as the default and added older language codes, so ffprobe could
  name another language's `SUMMARY` as the plain one in the copy.
- Converting full-range VP9 from MP4 tags the output as full range, and its stills are made as
  full range, as from WebM.
- Restarting an HLS copy from a keyframe stored in an MP4 fragment.
- Report TrueHD speaker beds, precision and sample rate in containers. Distinguish
  discrete DTS-ES surround from ES mastering and report DTS core speaker positions.
- Copies restarted at a keyframe of an MP4 file that stores the audio due with it before the
  keyframe lost that audio, up to a chunk or fragment of it.
- Audio read from the middle of a Matroska file's TrueHD track sits at its
  exact sample, not a few samples early. Host AAC segments of one track now
  join without a jump, and `pieria pcm` windows start where they say.
- Subtitle text full of braces or tags that never close took time growing with the square of its
  length to convert.
- `pieria-h264` on several threads ends a decode that fails as it does on one: the stats leave
  out damage found after the frame a sink failed at, a sink that fails before a stream is
  refused is the error given, and a decode whose workers have all stopped ends instead of
  hanging.
- `pieria-hevc` ends a slice segment whose arithmetic decoding starts on an offset H.265
  forbids, and conceals the rest of it, instead of showing the noise it decodes to.
- `pieria-hevc` predicts white instead of black where interpolation both across and down passes
  16 bits, which takes a sharp black and white pattern and a vector of half a sample both ways.
- `pieria-av1dec`: a tile concealed after damage no longer leaves samples of its own past the
  frame's edges, where a later frame of another size could be concealed from them.
- `pieria-av1dec`: a frame of thousands of small tiles no longer takes some 140 KB for each,
  whatever it holds.
- `pieria-av1dec` and `av1::Stream` drop a temporal unit whose sequence header changes after a
  frame in it, instead of decoding that frame under the header that follows it.
- `pieria trickplay` and `black-frames` go through MPEG-2 video of any length. The decoder kept
  every byte of a stream given to it a picture at a time, so past 64 MiB the job ended in an
  error, and shorter video took as much memory as it is long.
- `pieria transcode` keeps the sound in step after lost audio, or a damaged start: it follows the
  times the file gives, and fills gaps with silence. One wrong time moves nothing, and sound whose
  times jump back is refused with status 4.
- It refuses a transport stream whose clock jumps back, or forward past a whole segment, with
  status 4 rather than writing broken segments.
- It takes an MPEG-2 recording that starts part way through a group of pictures, and a later run
  starts only at a keyframe that has the sequence's headers.
- It keeps the pixels' shape, in the stream and the container, so anamorphic video isn't squeezed.
- Video whose size, pixel shape or bit depth changes part way is status 4 on every encoder, scaled
  or not.
- AVI files whose index is wrong part way through, or ends early, are read whole.
- `pieria transcode` takes AVI files whose H.264 or HEVC parameter sets come with the first keyframe
  alone, as ffmpeg's encoders leave them. It stopped at the first picture, with status 1.
- `pieria transcode --depth 10` of 8-bit H.264 or H.265 through VA-API's video processing, which ended
  with status 4 on Intel's iHD driver.
- `pieria gpu-decode` and `pieria transcode` process each picture with its own sequence's matrix,
  transfer, range, chroma siting and HDR light when a stream changes them part way. The last
  pictures before the change, put out after it was read, took the new sequence's. Pictures through
  VA-API's own processing weren't affected.
- HDR light data of one sequence no longer counts for a following one that differs and has none.
- Play 48 kHz DTS-HD Master Audio passages where several early lossless
  frames need more than 64 KiB of space together. A single lossless frame
  still has the same limit.
- `pieria transcode` removes a segment's temporary file (`segN.ts.part`) where writing its last bytes
  or renaming it fails, as it did where an earlier write failed.
- A seek can resume on the first intact M2TS group after a large
  bitrate spike even when the usual one-second lead is too large.
- ALAC probes read the sample rate, bit depth and channels from the codec setup in MP4, QuickTime and Matroska. A 96 or 192 kHz track could appear as 48 kHz. Recognized channel orders now include a speaker mask.
- WebVTT cues keep all their text where the source has stray carriage returns or
  blank lines inside it.
- More dense M2TS cuts can keep their full audio, including HDR10
  video with 5.1 AAC, when a seek probe starts inside a large picture.
- Pieria can now seek to more high bitrate M2TS groups, including
  HDR10 video with 5.1 AAC, when a shorter lead leaves room to verify
  the last audio packets.
- Seeking in a dense M2TS file can now recover more intact groups
  when the preceding data and the requested group would overflow
  the packet window together.
- Seeking in a high bitrate M2TS movie can now recover more intact
  video and audio when a burst just before the requested group
  would consume too much of the packet window.
- A Matroska file cut short, such as a download that stopped, is described by `pieria probe`. It was
  refused when its seek head named cues or tags past the end. Its frames still end in status 5 where
  the file does.
- Transport streams with bytes lost or added part way, as a damaged download has, are read to their
  end. `keyframes`, `packets`, `remux` and the decoding commands stopped finding anything after them.
- Encoding H.265 on the processor to a bit rate spends the rate on dark, still and HDR10 scenes, where
  it left a quarter or more of it unspent.
- `pieria-audio`: a damaged AAC or MPEG audio frame that reads past its own end in the last 64 KB
  of a raw file or transport stream loses that frame alone, not everything after it.
- `pieria-headers`, `pieria-probe`: H.264 without a bitstream restriction reports no frames held
  back where its profile is all-intra or its order count follows decoding, so its Matroska files
  can be copied; `pieria remux` refused them (status 4).
- `pieria-headers`: an H.264 stream that starts at a picture that isn't IDR, as after a seek into
  an open GOP, no longer loses pictures up to the next keyframe where its marking or reference
  lists name pictures from before the start.
- `pieria-audio`: Vorbis in Matroska or WebM with a codec delay, as ffmpeg's own encoder writes it,
  keeps its first 1,024 samples: the first packet, which decodes to nothing, counts as part of
  the delay. Vorbis read after a seek sits where its times say from the start as well.
- `pieria-audio`, `pieria-remux`: a fragmented MP4 whose edit list was written before its length
  was known (ffmpeg's `delay_moov`) plays whole; its sound was taken to end where it started, so
  nothing was decoded and one packet copied into Matroska.
- `pieria-probe`: a transport stream's duration counts sound that ends after its video, as
  ffprobe's does.
- `pieria transcode` into one file: what an MP4's edit list leaves out, before a cut made without
  encoding or after the end it gives, is no longer shown, and sound copied beside it ends there.
- `pieria transcode` with the processor's H.264 encoder: the stream says its pictures' colours, range
  and where chroma lies, as H.265's does. A transport stream said nothing of them, and MP4 nothing of
  the range where it was all that was known, so such video was shown with wrong colours.
- `pieria-probe`: H.264 whose headers allow fields but whose first picture is a whole frame, as film
  is often coded, is no longer reported interlaced.
- `pieria transcode`, `trickplay` and `black-frames` turn pictures upright where the file says they
  are to be shown turned or mirrored, such as a phone's upright video, as ffmpeg does. Before, they
  came out on their side. Angles between quarter turns end with status 4.
- Copies into HLS as fMP4 keep the display matrix, and copies of MP4 into Matroska keep mirror
  images, which were refused, and the movie header's matrix, which was ignored.
- `pieria level` keeps a trailer's display matrix, so a trailer filmed upright isn't put on its side.
- `pieria transcode`: H.264 and H.265 from a GPU's encoder says its colours, range and chroma's
  place itself, and H.265 the mastering display and content light level of HDR10, as the
  processor's encoders do. In MPEG-TS, which has nowhere else for them, HDR was shown as SDR.
- `pieria transcode`: MP4, fMP4 and Matroska files give the mastering display and content light
  level of HDR10, wherever the source had them.
- H.265 encoded on the processor to a bit rate no longer has single squares of a picture copied from
  the wrong place where the picture runs out of bits.
- A VC-1 stream that is refused part way gives out every picture before that on any number of
  threads; with more than one, a B picture still being decoded was lost.

### Security

- `serde_json` 1.0.154 → 1.0.157 in `pieria-cli` and the fuzz workspace, for RUSTSEC-2026-0649
  and RUSTSEC-2026-0650. Pieria writes JSON and reads it back only in tests and the `probe` fuzz
  target, from its own output, and never uses `RawValue`; the update clears `cargo deny`, which
  fails on any advisory.
- A copy from an MP4 or AVI file refuses an index whose frames hold more bytes than the file, or
  outnumber its bytes, and the MP4 fragment walk refuses a fragment listing more samples than
  the file has bytes, so a small crafted file can't make a huge copy or take gigabytes of memory.
- On Linux, the `pieria` command locks itself in before it reads a file: it can open no file but
  those its arguments name, no socket, and no program. A job that uses a GPU can also read the
  graphics driver's files and use its devices.
