Decision: `pieria probe` describes files that are one audio stream without a container: FLAC,
WAV (RF64 and BW64 too), AIFF and AIFF-C, WavPack, Monkey's Audio, Musepack and MPEG audio
files, and raw ADTS, AC-3, E-AC-3, DTS and TrueHD streams. `pieria_probe::RawFile` tells them by
their first bytes, past an
ID3v2 tag where one comes first, after every container's own test, Blu-ray's transport stream
test included; where that one-byte test matches but the transport stream reader refuses the
file, it may still be a raw stream. The probe takes AC-3, DTS, ADTS and MPEG audio only where a
second frame header starts where the first frame ends, or the file ends there, so bytes of
another kind that start like a frame aren't taken for one. `pieria-audio` tells raw files by the
first bytes alone, as it did. Each file's report names its kind as its container (`flac`,
`wave`, `aiff`, `wavpack`, `ape`, `musepack`, `mp3`, `adts`, `ac3`, `eac3`, `dts`, `truehd`), holds one stream with
ID 0 that isn't default, as ffprobe reports it, and starts at 0.

The stream's details come from the codec's headers as in the containers: FLAC's STREAMINFO, the
WAV or AIFF header as `pieria-pcm` reads it, the first WavPack block's header and its channel
info and sample rate sub-blocks (not decoded, so hybrid files are described too), Monkey's
Audio's header and the WAV header it keeps, Musepack's header, the first MPEG
audio frame, the first ADTS frames, the first AC-3 or E-AC-3 program (E-AC-3 when any of its
frames is), and the first DTS frame. A TrueHD stream's first access unit is decoded, as
`pieria-audio` decodes it, for its rate, channels and speakers, which nothing else in the stream
gives without decoding.

The length is exact where the file says or the frames add up cheaply: STREAMINFO's sample count,
the PCM header's, the first WavPack block's, Monkey's Audio's and Musepack's; an MPEG audio file's Xing or Info frame count,
trimmed by the encoder's delay and padding where it names them, as `pieria-audio` trims them;
otherwise MPEG audio, ADTS and E-AC-3 frames, whose sizes vary, are counted, stepping over bytes
where no frame starts: an ADTS frame's samples are 1024 for each raw data block its header
counts, and E-AC-3's those of independent substream 0, which every program has (ETSI TS 102 366,
E.1.3.1.2), as other independent substreams are other programs of the same time. AC-3 lasts as
long as its bytes take at the nominal bit rate of its first frame, which every frame of the
stream shares: exact where its frames are of one size, and within a frame at 44.1 kHz, where
they differ by a word. A DTS core without an extension substream lasts as many of its first
frame as the file holds, as its frames are of one size. Raw DTS with an extension substream, whose
frames vary in size, and TrueHD have no length. DTS-HD file wrappers are
covered by `probe-surround-audio.md`. Raw 14-bit and little-endian DTS and MLP remain
unsupported.

Why: Melete probes every file with ffprobe, music included, and its Atmos probe reads raw
`.ac3`, `.ec3` and `.thd` files; these formats gave "a container Pieria doesn't describe yet".
Counting frames costs a read of the file, but it and a size shared by every frame give the
length the frames have, where ffprobe estimates ADTS, E-AC-3 and DTS lengths from a bit rate:
2.9 s long on a 10-minute ADTS file and 0.77 s on a 10-minute DTS file. Of 95 generated files
with a length, 93 got the length ffmpeg decodes, to within a sample; the other two, AC-3 at 44.1
kHz, were 0.1 ms off, as ffprobe is, since AC-3's bit rate gives its length without the read. An
MP3 file starts at 0 rather than at ffprobe's start time, the encoder's delay, because ffmpeg's
`-ss` and Pieria's own windows count from the first sample kept, so a host adding the start to a
time would land that delay late.

Date: 2026-12-15
