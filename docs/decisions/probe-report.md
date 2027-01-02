Decision: The probe's report states what the file and its codecs' headers say, and nothing it
can't tell. Each stream's details come from its codec's own headers first and the container's
fields second. Speakers use one mask for every codec, with the bit order of DTS-UHD's channel
mask (ETSI TS 103 491, table B-5); each codec's layout maps onto it only where its specification
names the positions. A frame duration stored in
whole nanoseconds is read as the standard video rate within 0.01% of it. Bit depth is given only
for codecs that have one (PCM, FLAC, ALAC, TrueHD, DTS). Atmos is true or false where it can be
told (E-AC-3's joint object coding, and TrueHD's two observed fields when they agree) and
unknown otherwise. DTS:X is told the same way: true or false for DTS-HD Master Audio where
its observed signal is clear, unknown otherwise.

In MP4 and QuickTime files, a sample description's channel count is used only for codecs whose
own headers don't give one (PCM, ALAC); AAC files were seen giving 2 there for 5.1 and 7.1, and
AC-3's carriage says to ignore it. A stream is default when its track is enabled, as ffprobe
reports it. Its title is its track's `name` user data, which ffprobe doesn't read, and its roles
the `kind` atoms of MPEG-DASH's role scheme ffmpeg writes, as ffprobe reads them
(`docs/observations/mp4-track-labels.md`): forced, commentary, for the hard of hearing
(`caption`) and for the visually impaired (`description`); a role a track doesn't name is
unknown. Macintosh language codes are given as their ISO 639-2/T codes. `colr` gives only its
three colour codes, as Apple documents them; the range comes from the stream. MPEG-1 and MPEG-2
audio objects (`mp4a` with object type 0x6B or 0x69) are named MP3, as ffprobe names them, though
the type doesn't say which layer they are: ffprobe named MP2 in such a track MP3 too, and a host
reading the report should see what it saw from ffprobe. Decoders read each frame's layer from
its header. Chapters come from the chapter list Apple's QuickTime File Format
describes, a text track named by a `chap` reference, with times as the track stores them; that
track is reported as data, as ffprobe does, not as subtitles. A file without one gives the
chapters of Nero's `chpl` atom in its user data, which has no free specification, as observed
(`docs/observations/mp4-nero-chapters.md`), each ending where the next starts and the last where
the movie does. A fragmented file lasts until its longest track's samples end
in decode time, or as long as its movie header says if that's longer; ffprobe's duration can
differ from this by a frame or so (`docs/observations/mp4-fragments.md`).

MP3 files give the chapters of their ID3v2 tag's `CHAP` frames (id3.org's ID3v2 Chapter Frame
Addendum), with the frames' start and end times and `TIT2` titles, in the tag's order, as
ffprobe gives them, leaving out a frame whose own frames run past it; FLAC and Ogg files those
of their `CHAPTERxxx` comments, a number's later comments taking the place of its earlier ones,
in the order of their starts, each ending where the next starts and the last where the file does
(`docs/observations/tag-chapters.md`). More chapters than `Limits::max_elements` allows fail the
probe, as Matroska's do. A chapter time's fraction is read as a decimal fraction
of a second, where ffmpeg reads `.5` as 5 ms, and a `CHAP` frame without a title has none, where
ffprobe titles it by its element ID. An Ogg file's last chapter ends where Pieria's duration
does, without Opus's pre-skip.

A file's start time is ffprobe's `start_time`, which Melete subtracts from packet times: a
transport stream's earliest presentation time, Matroska's earliest first audio or video frame,
or the earliest audio or video track's start after its MP4 edit list, as Apple's QuickTime File
Format describes edit lists. Where an MP4 edit list skips encoder delay, ffprobe applies its own
handling and can differ by that delay, 5 to 44 ms in the files checked.

Each stream's duration is the container's own: a Matroska track's `DURATION` tag (on a tag
targeting that track alone), an MP4 track's media header or the shorter span its edits show,
an AVI stream's header, an Ogg stream's last granule position less Opus's pre-skip, a transport
stream's span from its first to its last presentation time plus its last packet's length (none
for subtitles), and for a file without a container, the file's duration. These are the values
ffprobe gives (`docs/observations/stream-durations.md`), apart from its estimates for raw
streams, Opus's pre-skip and the cases recorded there.

In transport streams, a stream's ID is its packet ID. Codecs are named as `ts-codecs.md` records.
AAC's profile, rate and channels come from its config and, where the config doesn't say
whether SBR is there, or in ADTS, from its first frame as the decoder reads it, as ffmpeg
decides (`aac-he-signalling.md`), or from the last elements of its first frames where the decoder
can't read it, as `docs/observations/aac-setup-data.md` records. A mono core with SBR is two
channels, HE-AAC or HE-AACv2 by what the config or the first frame's SBR data shows, and of
unknown profile when neither shows it; anything the config and frames don't settle is left
unknown. DVB's AAC descriptor tells HE-AACv2 by its AAC type, and the report
gives it; its other types name HE-AAC for plain AAC too (EN 300 468, table 26, note 7). Who a
stream is for comes from DVB's subtitling and AAC types and from H.222.0's audio type, and is
unknown where they don't say. MPEG-2 video's size, rate, pixel shape, profile, chroma, colour and
interlacing come from its sequence header, as observed (`docs/observations/mpeg2-video.md`);
MPEG-1
video's come from the same header, which has no extension after it (`docs/observations/mpeg1.md`). Video's reorder count, the frames its decoder holds back, comes
from H.264's VUI where its bitstream restriction gives it, from HEVC's sequence parameter set,
and from MPEG-2's low delay flag as observed. H.264 without the restriction has none where the
profile is all-intra (E.2.1) or the order count follows decoding (type 2, 8.2.1.3); else it's
unknown, where ffprobe gives a count ffmpeg works out by decoding. H.264 is interlaced where its
sequence may hold fields and its first picture is shown as fields: by the picture's timing message, or
without one by what clause D.2.3 infers from it. A sequence coded as frames or fields by the macroblock
pair that says nothing is taken as interlaced, as ffprobe takes it. `frames_only` says more: every set in
the configuration record and the first frame rules fields out (`frame_mbs_only_flag`), so no later picture under them
is interlaced either.
A video stream's parameter sets are in the stream only where its configuration record holds
none: an H.264 `avcC` without sequence parameter sets, an HEVC `hvcC` without them, or an AV1
`av1C` without a sequence header among its configuration OBUs; its details then come from the
first frame's (the flag stands where no frame gives them), and ffprobe's `extradata_size` is the bare record's (7 bytes for H.264, 4 for AV1).
A video stream's `rotation` and `mirrored` come from its display matrix, MP4's or Matroska's
projection, with ffprobe's angles and signs (decided 2026-12-29, `picture-turning.md`).
VP9's profile, bit depth, chroma format and colour come from its first frame, where that frame is
a key frame whose uncompressed header reads (VP9 Bitstream & Decoding Process Specification v0.7,
6.2): `Profile`, the bit depth, the subsampling, `color_range` as the range, and `color_space` as
H.273's matrix. VP9 carries no primaries or transfer, so those come from the container (Matroska's
`Colour`, MP4's `colr`, or its `vpcC` without one), as does the matrix where `color_space` is
unknown or reserved, and BT.2020's constant luminance where the container says so; the frame's
range stands even where every code is unspecified. Only the first frame is read, as for AV1's
sequence header in its first frame. Where it doesn't read, MP4's `vpcC` gives all of these. Its
level is never reported: ffmpeg writes one that leaves the frame rate out, and ffprobe gives none
(`docs/observations/vp9-in-mp4.md`).
VP8's profile (the version in its frame tag) and size come from its first frame, where that is a key
frame that reads (RFC 6386, 9.1); it is always 8-bit 4:2:0, and its colour is the container's
(`vp8-decoder.md`).
Video's frame rate is the commonest gap between its first packets' presentation times, one
frame each; for interlaced video that's the frame rate, which ffprobe reports as
`avg_frame_rate` and sometimes doubles in `r_frame_rate`. A file lasts from its earliest
presentation time to where its last video packet ends, or in a transport stream its last sound
where that ends later (`docs/observations/ts-durations.md`); that was within 20 ms of ffprobe's in 26
of 27 files checked, and 42 ms in one whose only stream, AV1, isn't named. Without video, it
ends where ffprobe ends it (`docs/observations/ts-durations.md`): each audio stream's last PES
packet's time plus one frame for AAC (in ADTS and LATM), AC-3 and MPEG audio, plus the packet
for Blu-ray LPCM, and plus nothing for E-AC-3, DTS and Opus. Other streams, TrueHD among them,
end a whole packet after their last packet's time.

Attachments and pictures are numbered after the streams in the file's order, as ffprobe numbers
them, and kept apart from the streams so a cover never counts as video: Matroska's attachments,
those of type JPEG, PNG, GIF or TIFF marked as pictures (`attached_pic`), as ffmpeg lists them;
a FLAC file's picture blocks (RFC 9639, 8.8), an MP3 file's ID3v2 picture frames and an MP4
file's `covr` items, all pictures, each given by its media type, description and size
(`docs/observations/attachments.md`). An MP4 file's covers are numbered after its tracks even
where its user data (`udta`) comes before a track, which ffmpeg's writer doesn't do: ffprobe
numbers them where the user data lies, which would move the tracks' own numbers, and a stream's
`index` is its place in the report's streams.

In AVI files, a stream's ID is its number in the data chunks' codes, from 0, and its title its
`strn` name. Codecs are named by their compression code or format tag as
`docs/observations/avi.md` records ffprobe naming them; Motion JPEG and other codes Pieria
doesn't name are given by their code, as MP4's are, and other audio tags as `0x` and four hex
digits. H.264's and HEVC's details come from the parameter sets in the stream's setup data or
first chunk, MPEG-2 video's from its sequence header, the audio codecs' from their setup data
(AAC's AudioSpecificConfig) and first chunks. The rest comes from the stream's header and
format: the frame rate is `dwRate / dwScale` exactly, as ffprobe gives it; the size is
`BITMAPINFOHEADER`'s; the pixel shape is the video properties' frame aspect ratio over the
frame's size; interlacing is their fields per frame. MPEG-4 Part 2's size, pixel shape, colour and
interlacing come from its own headers (`docs/observations/mpeg4-part2.md`), in every container; its
profile and reorder count are left unknown.
No stream is default, as AVI has no such flag and ffprobe reports none. A stream lasts its
header's `dwLength` ticks, as ffprobe takes it, or as long as its chunks reach where the header
gives none or the file is cut short of what its RIFF list says; ffprobe estimates the length
of a cut file from its bit rate, and of an audio-only PCM file too, 0.5 to 1.5% off in the files
checked. The file lasts as long as its longest stream and starts at its earliest stream's
`dwStart`.

A file's tags are its format tags as ffprobe gives them, each name in lower case, so a host can
look one up without minding how the file spells it, as ffmpeg itself matches them: the tags
`pieria_probe::tags::read` reads (`tag-copying.md`), an Ogg file's being its first stream's
comments, which ffprobe lists under that stream; and for Matroska and WebM the segment's title
and every tag that targets no track, edition, chapter or attachment, named as ffmpeg names them
(`docs/observations/matroska-tags.md`). Where two names differ only in letter case, the later
one's value is kept, as ffmpeg keeps it. The encoder's name isn't given, as it isn't a tag of
the work.

Why: Melete and Mneme act on these fields, choosing what plays directly and what's converted, so
a guess presented as a fact would do more harm than a gap. A gap is filled by asking ffprobe for
that stream, as the plan's fallback does.

Date: 2026-12-19

Decided 2026-12-19: AAC and MPEG audio give speakers too. AAC's channel configurations 1 to 7
and 11 take the layouts ffprobe names for them in committed files, with 12 given the 7.1 layout
as well though no committed file holds it; configuration 0, whose program configuration element
places the channels, gave none until the decision of 2026-12-21 on configuration 0. MPEG audio
gives the centre for one channel and a pair for two.
The positions of AAC's table come from what ffprobe names, a black box, since ISO/IEC 14496-3 is
paid for (`docs/observations/channel-layouts.md`). Why: an app replacing ffprobe needs a layout
for its most common codecs, and every mask given matches ffprobe's layout on the committed
files but one whose programme changes mid-stream, where the first frame's layout is kept.

Decided 2026-12-21: each video stream gives an average frame rate beside its base rate
(`frame_rate`), as ffprobe gives `avg_frame_rate` beside `r_frame_rate`, where the container's
timing gives it exactly, by the rules observed in `docs/observations/frame-rates.md`: an MP4
track's sample count over its samples' total duration; Matroska's `DefaultDuration`; an AVI
stream's `dwRate / dwScale`; and in a transport stream the codec's own timing (H.264's and
HEVC's VUI, MPEG-2's and VC-1's sequence headers, and AV1's timing information, though no AV1
transport stream was observed), or its presentation times' rate where the codec gives none; H.264
timing not said to be fixed counts only where the packets keep to its frames or fields, as
x264 writes a variable-rate stream's clock there, and otherwise none is given. Each is the closest fraction to the exact
rate whose terms stay within ffprobe's bound: 2,147,483,647, or 30,000 for Matroska, which was
seen between 29,893 and 31,221. A Matroska track without `DefaultDuration` gives none, where
ffprobe estimates one from the frames it reads. The base rate stays the commonest frame
duration's: ffprobe's `r_frame_rate` is an estimate of the rate every frame falls on, which
differs from it where durations alternate (24/1 for 672 and 656 ticks at 16,000 a second,
60000/1001 for pulldown), in 45 of the 167 committed video streams. Why: Melete reads
`avg_frame_rate` first, and every value given matched ffprobe's on the committed and made files;
matching `r_frame_rate` where durations alternate would mean copying an estimate whose rules
weren't pinned down, so the base rate keeps its documented meaning.

Decided 2026-12-21: each stream gives its bit rate where a header or table gives it as ffprobe
gives a stream's `bit_rate`, by the rules observed in `docs/observations/stream-bit-rates.md`:
the rate AC-3's frame header names, E-AC-3's first program's size over its samples, and DTS's
core rate where it has no extension substream, in every container; PCM's rate times its channels
times its depth, Blu-ray's with an odd channel count padded to even; MPEG audio's first frame's
rate in Matroska and AVI; an AVI audio format's average bytes a second; Vorbis's nominal rate in
Ogg; and for every other MP4 track, its sample sizes over its media header's duration or its
samples' durations' sum where that's shorter, rounded down (in a fragmented file, over all its
samples' durations, rounded to the nearest; without samples, its `esds` average). A Matroska
track's `BPS` tag isn't given as the rate, as ffprobe gives it only as a tag. Where ffprobe
estimates a rate from the packets it reads (AAC in ADTS files and transport streams, MPEG audio
in transport streams and raw files), Pieria gives none. Why: every rate given matched ffprobe's
on the committed files, and an estimate would differ from ffprobe's by however many packets each
read.

Decided 2026-12-21: a video stream says whether HDR10+ dynamic metadata (SMPTE ST 2094-40)
comes with its first frame (`hdr10_plus`), apart from its PQ transfer, so HDR10+ isn't reported
as plain HDR10. It is an ITU-T T.35 message whose first bytes are those ffprobe was seen to
need (`docs/observations/hdr10-plus.md`): country code 0xB5, terminal provider code 0x003C,
provider oriented code 0x0001 and application identifier 4, any application version after. It
is looked for in the SEI messages of payload type 4 of H.264 and HEVC (ITU-T H.264 D.1.6,
H.265 D.2.6), in AV1's metadata OBUs of type `METADATA_TYPE_ITUT_T35` (AV1 specification 5.8.2),
and in a Matroska block addition that the track maps to BlockAddIDType 4, ITU-T T.35 metadata
(RFC 9559 and Matroska's block additional mapping registry), or whose BlockAddID is 4 with no
mapping, as WebM writes it and ffprobe reads it. Only the first frame, or the first 64 KiB of an
MP4 track's first sample, is read; the metadata's own syntax, defined only in the paid ST
2094-40, isn't. H.264 with the message is reported as HDR10+ though ffprobe shows none for it.
Why: Melete and the apps label and choose streams by their HDR format, and HDR10+ shows only in
ffprobe's frame side data, where a stream otherwise looks like HDR10; the first bytes of a
registered T.35 message are defined by free specifications and named the same in every stream
observed, while the metadata after them would need the paid standard.

Decided 2026-12-21: the report's last gaps against ffprobe are closed where its rule could be
observed or a free specification gives it, and left as unknown elsewhere. A Matroska tag in a
language is named by its older language element alone, and by its bare name too where its default
flag is written as set (`docs/observations/matroska-tags.md`); the names a file makes this way
count against the limits, as they double at each level tags nest. The Matroska writer keeps both
elements as the source has them, so a copy's tags keep their names in ffprobe. AAC with
channel configuration 0 gives the speakers its program configuration places, as ffmpeg was
observed to name them (`docs/observations/aac-program-config.md`), and none where ffmpeg doesn't
lay the program out by position; Blu-ray LPCM gives those of its channel code
(`docs/observations/channel-layouts.md`). An Ogg file with a Vorbis stream still
has no start time: ffprobe's follows from its packets' lengths in some files and not in others
(`docs/observations/ogg-probe.md`). An AVI stream has no language,
though its header has a field for one, because ffprobe gives none
(`docs/observations/stream-languages.md`). A language written as `und` or left empty is none in
every container, checked on Matroska and transport stream files. Why: a host replacing ffprobe
looks tags, layouts and languages up as ffprobe gave them, and where no rule explained what
ffprobe gives, a value would be a guess.
