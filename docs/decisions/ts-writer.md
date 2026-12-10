Decision: Pieria writes the MPEG-TS chunks of Melete's copy job itself, with `pieria_ts::Writer`:
copied H.264 or HEVC video and its AAC (in ADTS, or in LATM as it came: `aac-latm.md`), AC-3, E-AC-3 or
MP3 audio, a chunk per video keyframe. Each
chunk is a transport stream of its own, and chunks join into one. The transport stream follows
ITU-T H.222.0. Every choice the standard leaves to the muxer is made as ffmpeg's HLS muxer makes
it with Melete's options, as observed (`docs/observations/ts-writing.md`):
- the tables and packet IDs;
- every time moved by 1.4 seconds;
- the clock reference 0.7 seconds behind each frame's decode time;
- audio grouped into PES packets of up to 2,930 bytes and 0.35 seconds;
- an access unit delimiter and the parameter sets before every keyframe, open-GOP ones too.

Melete copies HEVC into fMP4 only; for HEVC asked for in MPEG-TS, the choices are those ffmpeg
makes with Melete's command and HEVC's conversion (`hevc_mp4toannexb`) in place of H.264's:
stream type 0x24 with a registration descriptor `HEVC`, a delimiter unless the frame has one,
the configuration record's units before every keyframe and again in every IRAP picture, before
its own parameter sets or else its first slice, and 4-byte start codes throughout. One choice
departs from ffmpeg's: where a frame brings a parameter set of its own that differs from the
record's of the same kind and ID, as where two streams were joined, the record's is left out
of that frame. ffmpeg writes it, stale, first, and its own decoder then lost frames after each
such keyframe (`docs/observations/ts-writing.md`).

The result equals ffmpeg's chunks byte for byte, but for one table: the service description
table isn't written. It's DVB's (ETSI EN 300 468), not H.222.0's, and holds only names, ffmpeg's
among them as the provider. The writer takes frames as the source stores them, with times already on the
90 kHz clock; converting a container's times is the caller's job. AAC that an ADTS header
can't describe (a program configuration, more than 7.1 channels, object types above 4) is
refused, and Opus isn't written yet.

Why: Players have met only ffmpeg's chunks in Melete's streams, and Melete joins chunks into
segments by their bytes. Matching ffmpeg exactly lets the writer replace it without changing
what any player receives, and makes the check exact: a comparison of bytes, not a judgement of
equivalence. The parameter sets before every keyframe let a segment that starts on an open-GOP
keyframe be decoded after a seek, which is why Melete asks ffmpeg for them.

Date: 2026-12-05
