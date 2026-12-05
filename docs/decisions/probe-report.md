Decision: The probe's report states what the file and its codecs' headers say, and nothing it
can't tell. Each stream's details come from its codec's own headers first and the container's
fields second. Speakers use one mask for every codec, with the bit order of DTS-UHD's channel
mask (ETSI TS 103 491, table B-5); each codec's layout maps onto it only where its specification
names the positions, so AAC gives a channel count but no speakers. A frame duration stored in
whole nanoseconds is read as the standard video rate within 0.01% of it. Bit depth is given only
for codecs that have one (PCM, FLAC, ALAC, TrueHD, DTS). Atmos is true or false where it can be
told (E-AC-3's joint object coding, and TrueHD's two observed fields when they agree) and
unknown otherwise. DTS:X is told the same way: true or false for DTS-HD Master Audio where
its observed signal is clear, unknown otherwise.

In MP4 and QuickTime files, a sample description's channel count is used only for codecs whose
own headers don't give one (PCM, ALAC); AAC files were seen giving 2 there for 5.1 and 7.1, and
AC-3's carriage says to ignore it. A stream is default when its track is enabled, as ffprobe
reports it. Macintosh language codes are given as their ISO 639-2/T codes. `colr` gives only its
three colour codes, as Apple documents them; the range comes from the stream. MPEG-1 and MPEG-2
audio objects (`mp4a` with object type 0x6B or 0x69) are named by that type, as the type doesn't
say which layer they are. Chapters come from the chapter list Apple's QuickTime File Format
describes, a text track named by a `chap` reference, with times as the track stores them; that
track is reported as data, as ffprobe does, not as subtitles. Nero's `chpl` atom, which has no
free specification, isn't read. A fragmented file lasts until its longest track's samples end
in decode time, or as long as its movie header says if that's longer; ffprobe's duration can
differ from this by a frame or so (`docs/observations/mp4-fragments.md`).

In transport streams, a stream's ID is its packet ID. Codecs are named as `ts-codecs.md` records.
AAC in ADTS gives only a channel count, and only from two up: ADTS describes the core alone,
so HE-AAC's profile and output rate, and HE-AACv2's stereo from a mono core, can't be told.
Video's frame rate is the commonest gap between its first packets' presentation times, one
frame each; for interlaced video that's the frame rate, which ffprobe reports as
`avg_frame_rate` and sometimes doubles in `r_frame_rate`. A file lasts from its earliest
presentation time to where its last video packet ends, or its last audio packet in a file
without video; that was within 20 ms of ffprobe's in 26 of 27 files checked, and 42 ms in one
whose only stream, AV1, isn't named.

Why: Melete and Mneme act on these fields, choosing what plays directly and what's converted, so
a guess presented as a fact would do more harm than a gap. A gap is filled by asking ffprobe for
that stream, as the plan's fallback does.

Date: 2026-12-04
