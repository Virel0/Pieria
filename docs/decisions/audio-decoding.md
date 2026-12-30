Decision: `pieria-audio` decodes one audio stream of a file with the decoder its codec needs and
hands it out a planar block at a time, with the speaker each channel feeds. It reads FLAC, WAV,
RF64, BW64, AIFF, AIFF-C, WavPack, Monkey's Audio (`monkeys-audio.md`) and Musepack (`musepack.md`) files, raw AC-3, E-AC-3, DTS, AAC (ADTS) and TrueHD streams and MP3, MP2
and MP1 files (after an ID3v2 tag; MP3 trimmed as its Xing or Info frame says,
`docs/observations/mp3-gapless.md`),
told by their first bytes, and every other file through `pieria_probe`, which names the container
and the stream's codec:
FLAC in Matroska and MP4; PCM in Matroska, QuickTime (`raw `, `twos`, `sowt`, `in24`, `in32`,
`fl32`, `fl64`) and Blu-ray transport streams; AC-3 and E-AC-3 in Matroska, MP4 and transport
streams; DTS in Matroska, MP4 and transport streams; MP3 in Matroska, MP4 (whose MPEG-1 and
MPEG-2 audio objects, 0x6B and 0x69, the probe names MP3, decoded by each frame's layer and cut
to the sample tables as AC-3 is) and transport streams (every frame, as ffmpeg decodes them
there); MP2 and MP1 in the same; AAC LC and HE-AAC in Matroska, MP4 and transport streams
(`aac-he-signalling.md`), and in LATM in transport streams and Matroska (`aac-latm.md`); ALAC in Matroska and MP4
(`alac-decoder.md`); WavPack in Matroska (`wavpack-decoder.md`); Vorbis in Matroska; Opus in
Matroska, WebM, MP4 and transport streams (`opus-decoder.md`); TrueHD in Matroska, MP4 and
transport streams, where a Blu-ray stream's packets carry an AC-3 stream's frames ahead of its
own, which are dropped (`truehd.md`); and Vorbis, Opus and FLAC in
Ogg, through their decoders' own Ogg readers, which take the file's first stream of the codec
(a second beside it is refused) and trim Vorbis and Opus by their granule positions; they decode on the
threads `each_block_threaded` is given, and on the calling thread for `each_block`; WavPack
and Monkey's Audio files likewise. A stream is
chosen by its place in the probe's
report, or is the first audio stream, as ffmpeg's `-map 0:a:0` chooses it. A transport stream's
AC-3, E-AC-3, DTS, AAC and MPEG audio are decoded as one run of bytes, whatever PES packets they were cut into
(`pieria_ts::each_payload`), its Opus likewise as a run of access units, each after its control
header, its AAC in LATM as a run of LOAS frames, each stepped over whole if it doesn't decode,
and its Blu-ray LPCM a packet at a time.

AVI's PCM (8-bit unsigned, 9 to 32-bit integers, 32 and 64-bit floats), MPEG audio of every layer,
AC-3, DTS and AAC are decoded too (Decided 2026-12-25), read with `pieria-avi`. AVI writers cut
compressed audio into chunks of any size, so all but AAC without ADTS headers is decoded as one
run of bytes. AAC is taken as ADTS where its first chunk starts with such a header, whatever its
setup says. PCM is decoded a chunk at a time, and bytes at a chunk's end that don't make a whole
sample are dropped, as ffmpeg drops them.

AVI gives no times, only a stream's start and how long one of its samples lasts. PCM is placed by
its count of samples. In every other stream the samples are counted, each frame starting where the
one before it ended: a chunk may hold several frames though the header says it's one, and a stream
counted in bytes has a rate its header rounds, averages or gets wrong. ffmpeg times frames by
that rate, so its sound drifts from the picture where it's off (`docs/observations/avi.md`).

Where frames don't decode, the later ones move on by as many as were lost, counted from the first of
these that can be:

1. The chunks' numbers, where the header says a chunk is a frame (a sample size of 0, and a tick
   within 0.1% of the length of the first frame decoded) and the chunk before the hole was one.
2. The headers of the lost frames, where they still have them.
3. The bytes left, at the size of the frames before and after. Where frames vary in size that's
   only a guess, which would leave all later sound early or late. So it's checked against the
   pictures stored beside the sound: over up to 32 chunks either side of the hole, the sound
   should be as far ahead of them after it as before. That is followed where the two differ by more
   than the distance itself varies.

On a real encoder's variable-rate MP3 with 3 to 60 frames overwritten, sound stored beside its
pictures by time ended within a frame of its place, and exactly at it in most files. Where a
writer spread the bytes evenly instead, the pictures say no more than the bytes: holes of 60 frames
left it up to 0.7 s late. Nothing in such a file says when its sound plays.

A chunk's number is also what a window or a later run starts reading by. Up to 64 of the chunks
before it are first looked into, and unless each holds a frame the stream is decoded from its start.
A file with only a few chunks of several frames can pass, and a later run is then early by the
frames it wasn't told of.

An empty chunk takes no time here, as in a copy (`avi-reader.md`).

Everything else is refused as unsupported, so a host hands the file to ffmpeg: codecs without a
Pieria decoder; WavPack's hybrid mode; HE-AACv2, whose parametric stereo `pieria-aac`
doesn't decode yet, as signalled in its setup or found in a frame's SBR data (a stream the probe
only names HE-AACv2 as ffprobe does is left to the decoder); DTS whose core carries an extension (XCH, X96, XXCH) or comes with
a DTS-HD substream, as probed (DTS ES, 96/24, HD High Resolution, Express) or as found in a
frame, except DTS-HD Master Audio whose lossless audio `pieria-dts` decodes, as integers, by
`docs/decisions/dts-lossless.md` (which refuses, among others, audio coded over the lossy core,
as Blu-ray streams carry it); QuickTime's `lpcm` and MP4's `ipcm` and `fpcm` PCM; PCM in a fragmented movie;
Opus of a channel mapping family other than 0, 1 and 255, and Opus in a
transport stream with a channel configuration code other than 1 to 6 and 8; and a stream whose sample rate or channels change part way, which
`pieria-loudness` refuses.

Audio is cut as ffmpeg cuts what it decodes before its filters see it
(`docs/observations/audio-decoding.md`). Matroska: the track's codec delay is dropped from the
start, and a block's DiscardPadding (RFC 9559, read by `pieria-mkv` as `Frame::discard_padding`)
from that block's end; padding at a block's start, a negative value, was never seen and isn't
applied. MP4: the first edit that shows media gives the start, from which samples are dropped,
and the end, in the sample tables' times: samples that start after it are left out, and the
part of the last one past it is dropped from what it decodes to. AC-3, E-AC-3 and AAC samples
are cut to their length in the tables, as ffmpeg knows their frames last 1,536 and 1,024
samples. Apple's `iTunSMPB` note in the movie's user data counts, as ffmpeg counts it
(`docs/observations/m4a-gapless.md`), for the AAC track listed last before it, if that track has
no edit list that shows media: the track starts after the note's priming and ends before its
padding. Priming of 16,384 or more is ignored, and so is padding of the whole track or more; in
a fragmented movie, whose length the tables don't give, only the priming counts. Where priming
and padding would leave nothing, ffmpeg gives no samples, and Pieria ignores the note instead;
priming past a fragmented track's end is an error, never an empty success. With an edit list,
the note is left alone. HE-AAC's MP4 cuts, given in the track's ticks, are taken at the rate it
decodes to, twice the core's that Apple's files give; Matroska's codec delay and padding are
counted at the track's rate, doubled or not, as ffmpeg counts them; DTS, ALAC and Opus samples keep
what they decode to past it, as ffmpeg's do. PCM in QuickTime is cut to the edit exactly. Opus
is cut as `docs/observations/opus-in-containers.md` observed: the header's pre-skip is dropped
where the container doesn't say where the audio starts (a Matroska track with no CodecDelay or
a CodecDelay of 0, an MP4 track with no edit list), and in Ogg it is always dropped, the
stream's last page cut to end at its granule position as counted from the page before's, and
the first audio page's granule position ignored; a transport stream's trims aren't applied, as
ffmpeg doesn't apply them. A
frame that doesn't decode is stepped over, as ffmpeg steps over it: a container's packet whole,
a raw stream's one byte at a time until a frame decodes, also where a damaged frame reads past
its own end near the end of the stream; a stream in which no frame decodes is
an error, and what Pieria doesn't decode stops the stream as unsupported. In a raw stream a
frame that looks unsupported is stepped over too (but not TrueHD's, whose checks rule out a false
sync: `truehd.md`), as the scan for the next frame meets false
syncs and broken frames that look so; but a decoder's refusal of the whole stream, as SBR with
more than two channels found at the first frame, ends it there as everywhere, so it never comes
out shorter instead.

Speakers come from the stream where it gives them: AC-3's and DTS's channel locations, a WAV
file's channel mask, FLAC's default order, AIFF's for one to three channels, and Blu-ray LPCM's
stored orders by channel code as observed, Vorbis's order (Vorbis I, 4.3.9), AAC's
channel configurations as `docs/observations/aac-decoding.md` observed them (an HE-AAC mono
core, which decodes to two channels, gives the front pair), Opus's
mapping families 0 and 1 in Vorbis's order (none for family 255), TrueHD's presentation
channel assignment (its surround pair as the surrounds and its back pair as the rear surrounds,
as AC-3's names map), ALAC's order
for its channel count, from Apple's cookie description, where the cookie names no other layout,
and the channel mask WavPack and Monkey's Audio files keep. PCM in Matroska and
QuickTime, and files with no mask, give none (0 per channel).

`each_block_threaded` decodes on a thread of its own and hands copies of the blocks, in batches,
to the calling thread, which runs the caller's function on them while decoding goes on
(`threads.md`): the same blocks in the same order and the same result as `each_block`, which a
caller stopping or failing partway doesn't change. `pieria loudness` measures that way by default.

Why: Melete's loudness, ReplayGain and analysis jobs decode a file's first audio stream with
ffmpeg; moving them to Pieria needs the same audio, sample for sample, or the numbers move.
Matching ffmpeg's cuts, observed on files ffmpeg wrote and on edit lists changed by hand, keeps
sample counts equal on every file ffmpeg writes. Two of its cuts weren't followed, as they depend
on how its readers split packets rather than on the file: FLAC in MP4 with an edit starting a
few thousand samples in (it dropped 1,024 or 3,072 more than the edit says), and PCM in
QuickTime with an edit ending early (it kept up to 1,023 samples past the end); ffmpeg writes
neither. Refusing rather than guessing keeps a host's fallback to ffmpeg honest: a DTS core
decoded where ffmpeg decodes its lossless extension, or a channel order not observed, would
give other numbers without saying so. Decoding a transport stream's frames as one run of bytes
doesn't depend on how a muxer cut them into packets. Apple's
`iTunSMPB` note is how its own MP4 writer marks the encoder's delay, in iTunes-style files that
have no edit list; following it changes the length of such AAC LC files from what Pieria gave
before, to ffmpeg's. Where a file has both, ffmpeg drops the note's padding from the edit's end
too and starts by a rule three hand-made cases don't settle; no tool here writes both, so the
edit list alone counts there. Opus follows ffmpeg's cuts even where
ffmpeg reads less of the file than RFC 7845 and the transport stream mapping describe (the first
Ogg page's granule position, a transport stream's trims), since the counts would differ
otherwise; one place it doesn't follow ffmpeg is a chained Ogg file, whose links ffmpeg decodes
with one decoder's state running on, which changes samples but not their count.

Date: 2026-12-07
