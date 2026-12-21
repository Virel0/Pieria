# Stream bit rates as ffprobe gives them, as observed

ffprobe 9.0.2's stream `bit_rate` was read for every stream of the committed test files Pieria
describes (881 streams in Matroska, WebM, MP4, QuickTime, M4A, transport stream, AVI, Ogg and raw
audio files) and for files made with ffmpeg for this: Matroska, transport stream and AVI copies of
AC-3, E-AC-3, DTS, MP3 (constant and variable rate), 24-bit PCM and AAC; Matroska tracks with a
`BPS` tag; and MP4 copies with one table changed by hand (the media header's duration, the sample
durations, the time scale). The rules below are what ffprobe was seen to do.

## Where the rate comes from

- **AC-3:** the nominal rate its first frame's header names, in every container: 64,000 for an
  MP4 track whose samples work out to 66,519 bits a second, 192,000 where they work out to
  191,865.
- **E-AC-3:** its first program's size over its samples: the first frame and the dependent
  substreams' frames after it, as bits times the sample rate over 256 samples a block. A 7.1
  stream whose independent frames alone work out to 480,500 gave 968,500, in Matroska and in a
  transport stream; a 5.1 stream in MP4 gave 384,000 where its samples work out to 466,632. One
  crafted stream using enhanced coupling gave none.
- **DTS:** the core's rate from its frame header (56,000 for an MP4 track whose samples work out
  to 49,152), and none where the stream has an extension substream (DTS-HD Master Audio with or
  without a core, in MP4 and Matroska).
- **PCM:** the sample rate times the channels times the depth, in Matroska, WAV, AIFF, AVI and
  MP4; Blu-ray's LPCM counts an odd number of channels as the next even one, as Blu-ray stores
  them: 1,536,000 for 48 kHz 16-bit mono, 4,608,000 for 96 kHz 24-bit mono.
- **MPEG audio** (MP2 and MP3) in Matroska and AVI: its first frame's rate. A variable-rate MP3
  whose first frame is LAME's information frame, at 224 kbit/s, gave 224,000 in both.
- **MP4, QuickTime and M4A,** for every other codec, video and subtitles included: the track's
  sample sizes' sum, as bits, over its media header's duration, or over its sample durations'
  sum where that ends sooner; rounded down. Cutting the media header to 20,000 of the samples'
  25,600 ticks raised the rate from 174,968 to 223,959; making it 30,000 left 174,968; making it
  0 gave none. An edit list doesn't count: an AAC track whose edit shows 0.5 s of its 0.628 s
  gave 17,910, its samples over 0.628 s. In fragmented files, the movie atom's samples and every
  fragment's over all their durations, rounded to the nearest: 30,333.78 gave 30,334, 7,709.81
  gave 7,710, 152,042.67 gave 152,043, and a file with 24 samples in its movie atom and 24 in
  fragments gave 14,756, all 3,689 bytes over 2 s. A track with no samples, as in an
  initialization segment, gave its `esds` descriptor's average rate (32,227 for AAC), and none
  for HEVC, whose `btrt` said 6,306.
- **AVI audio** in other codecs: the format's average bytes a second times 8 (64,000 for AAC).
- **Ogg Vorbis:** the identification header's nominal rate (66,666, 128,000, 160,000, 276,000),
  and none where it's 0.

## Where ffprobe gives none

Video, subtitles and every other codec in Matroska, WebM and transport streams (H.264, HEVC, AV1,
VP9, MPEG-2, VC-1, AAC in Matroska, Opus, FLAC, Vorbis, ALAC, WavPack, TrueHD); a Matroska
track's `BPS` tag, which it lists among the stream's tags (`BPS=123456`) and doesn't take as the
rate; Ogg Opus and FLAC; and raw FLAC, WavPack and TrueHD files.

## Where ffprobe estimates

These rates vary with the stream and don't come from one header or table:

- AAC in ADTS files (67 committed files) and in transport streams (42), such as 63,964 and
  34,573.
- MPEG audio in transport streams and raw MP2 and MP3 files: 36,847 for the variable-rate MP3 in
  a transport stream, whose first frame says 224,000 and which gave 224,000 in Matroska; 92,823
  and 18,667 for raw variable-rate files; for the constant-rate committed files (33 raw files
  and 23 transport streams), round rates such as 32,000, 64,000 and 128,000.
- One H.264 stream in AVI, 401,919, where the 17 other AVI video streams gave none.

## Where Pieria differs

Pieria gives the rate where the rules above give it from a header or table, and none where
ffprobe estimates. Of the 881 committed streams it matched 714 (353 rates and 361 nones). The 167
others are the estimates above (166), where Pieria gives none, and the crafted E-AC-3 stream with
enhanced coupling, where Pieria gives 353,000 and ffprobe none.
