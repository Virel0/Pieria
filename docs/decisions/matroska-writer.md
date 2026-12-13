Decision: Pieria writes Matroska with its own writer in `pieria-mkv` (`Writer`, and `copy` for
a whole file), written from RFC 9559 and RFC 8794 beside the reader, rather than with the
webm-iterable crate. It writes what Melete's one Matroska job, make-room compression
(`-f matroska` in `src/make_room/compressing.rs`), has ffmpeg carry: the video and every audio
and subtitle track as given, attached fonts, chapters, global and track tags, the title and the
date. Offline copies are MP4 and take nothing from it. The file is laid out so:
- The EBML header names `matroska`, version 4 (for BCP 47 languages, RFC 9559's track flags and
  block addition mappings) and read version 2 (for SimpleBlocks).
- The segment starts with 131 bytes kept for the seek head. Then come the information (the
  tick, title, date, `pieria` as both muxing and writing application, room for the duration),
  the tracks, chapters, tags and attachments, the clusters, and last the cues.
- The seek head, the duration, and the sizes of the segment and each cluster are filled in once
  known; until then the sizes say unknown, which RFC 9559 allows for these two alone. The
  attachments' size grows as each file is whole, and the cues are measured before they're
  written. So the output must seek, and a file cut short anywhere after its header still reads,
  up to its last whole block.
- A cluster starts at each video keyframe, unless it holds no video yet (audio stored just
  before the keyframe stays with it), and otherwise when a block comes five seconds or more
  after the cluster's start, or too far from it for a block's 16-bit relative time.
- A frame goes in a SimpleBlock, or in a BlockGroup when it has a duration, discard padding or
  block additions (BlockMore: HDR10+ metadata, a VP9 alpha channel). A block's additions come
  with its first frame, and additions on any other frame of a lace are refused, as is a
  BlockAddID of 0, which RFC 9559 rules out. Each one's BlockAddID is written even where it's
  RFC 9559's default of 1, as ffmpeg, observed as a black box, writes it.
- Each track keeps 11 bytes for its MaxBlockAdditionID: the element with an 8-byte value where
  the track gives one, else a void element. When the file is finished, a track whose frames'
  additions have a higher BlockAddID than it gives has that ID patched in, so the element never
  says less than the blocks carry, even for a source that left it out.
- Values RFC 9559 rules out are refused: a UUID of all zeros, a mastering display chromaticity
  outside 0 to 1 or a luminance below 0 or not finite, and a projection's pitch outside -90 to
  90 degrees or its yaw or roll outside -180 to 180. The reader drops them, so `copy` never
  meets them.
  A BlockGroup that isn't a keyframe references the track's block before it, or, where there
  is none or it has the same time, gives 0, which RFC 9559 reserves for a block that can't be
  decoded alone but whose reference isn't known. Frames laced together stay laced, with
  fixed-size lacing when their sizes are equal and EBML lacing otherwise.
- Cues go after the clusters, sorted by time. Each points at its cluster and its block within
  it. Every video keyframe is cued, and every subtitle block with its duration. In a cluster
  with no video keyframe, as in a song with a cover picture or a long group of pictures, each
  audio track's first keyframe is cued.
- An optional element whose value is RFC 9559's default is left out, the colour's code points,
  chroma siting, stereo mode and projection included. Written always, default or not: a track's language and default flag, an audio
  track's sampling frequency and channels, a chapter title's language, and a tag's default flag,
  so no reader's default has to agree. ffmpeg, observed as a black box, takes a tag without the
  flag as not the default.
- A language of three lower-case letters goes in the older ISO 639-2 element alone. Any other
  goes in the BCP 47 element. The older element, which RFC 9559 defines as ISO 639-2 and which
  ffmpeg 9.0 reads alone, gets the tag's first part where that's three letters (`yue` of
  `yue-HK`), its ISO 639-2/B code where it's a two-letter ISO 639-1 code (`eng` for `en-US`,
  `chi` for `zh-Hant`), and otherwise `und`. The pairs are the code list of ISO 639-2's
  registration authority, the Library of Congress (183 two-letter codes), plus the withdrawn
  `bh` → `bih` for older files; the bibliographic codes (`fre`, `ger`) are
  the ones Matroska's older element uses.
- The duration is the one given, as `copy` gives the source's. Otherwise it's where the last
  frame ends: each lasts its block's duration, else its track's default duration, else the gap
  since its track's block before.
- Nothing random or extra: no CRC-32 elements, and no segment UUID unless one is given, as
  `copy` gives the source's so that linked segments and chapters still find it. A track without a UID, or with
  one an earlier track has, gets the first number from its track number up that no track's
  UID is, so every UID differs and tags still name the track whose UID they give. The same
  frames and description give the same bytes.
- Frames are written as given. A track that says its frames are compressed or encrypted in the
  file is refused. `copy` writes the reader's restored frames and codec private data as
  uncompressed tracks, and refuses a file with a track the reader doesn't fully restore:
  encrypted, compressed twice, or compressed with bzip2 or LZO, or with header stripping on its
  codec private data.

What the reader keeps, the writer writes, so `copy` carries: every element of a track's colour
(HDR mastering metadata, light levels, chroma subsampling and siting included), its stereo mode
and projection, its block addition mappings and highest BlockAddID, every block's additions, tag
target type names, and the segment's UUID with the UUIDs of the segments before and after it and
of the segment a chapter plays from. Left out, as the reader doesn't keep them: a video track's
alpha mode, field order, cropping, aspect ratio type and uncompressed FourCC; an audio track's
emphasis; a track's codec name, translations and operations (joined or 3D planes); the segment's
file names, family and chapter translations; a SimpleBlock's invisible and discardable flags,
and a BlockGroup's reference priority and codec state; an edition's hidden flag and display
names, and a chapter's enabled flag, segment edition, process commands, string ID, skip type and
countries; and other content encodings. The compression job also needs the HEVC encoder's
pipeline.

Decided 2026-12-11, for copies of chosen streams: `copy_tracks` copies only the tracks named,
in the order named, keeping their numbers and UIDs, every chapter and attachment, and every tag
but those that named only tracks left out; a tag naming a UID no track has stays, as in a whole
copy. `pieria remux FILE OUT --format mkv` runs it, and copies MP4 files too
(`docs/decisions/matroska-copy.md`).

Why: The plan recorded the owner's choice (2026-12-10) of an own writer, since `pieria-mkv`
already reads EBML and its types describe a file whole. A cluster per video keyframe makes the
video of every cluster start where decoding can, and the five-second bound and the audio cues
keep files with little or no video seekable. Cues and sizes come at the end because they're
known only then: keeping room at the front would mean guessing their size, and players find the
cues through the seek head. The sizes being patched rather than buffered keeps memory flat
whatever a cluster holds. Every packet of 94 Matroska test files and 13 local samples came out
the same in ffmpeg's `framemd5` as in the source, with the same messages from ffmpeg, and the
copy took less time and memory than `ffmpeg -c copy -f matroska` on every file timed.

Decided 2026-12-11, after review: attachments and cues have their sizes from the start, as RFC
9559 allows an unknown size only for a segment or a cluster; a ReferenceBlock with no known
block is 0, as RFC 9559 defines it; the older language element holds only ISO 639-2 codes, a
two-letter code mapped through the Library of Congress's ISO 639-1 to 639-2/B list, so ffmpeg
and the players that read through it keep a track's language.

Decided 2026-12-11, for HDR copies: Melete's compression job re-encodes the video and copies the
rest, and with ffmpeg the copy keeps an HDR source's mastering display, light levels, chroma
siting, Dolby Vision configuration and HDR10+ metadata, so `copy` keeps them too, with the other
elements above that ffmpeg reads (stereo mode, projection, target type names) and linked
segments. On every Matroska, WebM and MKA test file in the repository and on local HDR files,
ffprobe shows the same colour, mastering, stereo and side data fields on the copy as on the
source.

Date: 2026-12-10
