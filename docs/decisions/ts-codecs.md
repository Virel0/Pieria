Decision: A transport stream's codecs are named from free sources only. Stream types that ITU-T
H.222.0 assigns (table 2-34) name their codec: MPEG-1 and MPEG-2 video, MPEG-4 Part 2, H.264,
HEVC, AAC in ADTS (0x0F) and AAC in LATM (0x11, named apart as ffprobe names it, `aac-latm.md`). A registration descriptor names Opus, HEVC or VC-1 by its format identifier.
DTS-UHD is named by its descriptor (ETSI TS 103 491, annex C). On private data (type 0x06),
DVB's descriptors name DVB subtitles, AC-3, E-AC-3, DTS and AAC (ETSI EN 300 468 v1.18.1, tables
12 and 109). Every other stream type, Blu-ray's private ones and DVB's private data among them,
is named by its first PES packets, each codec by the sync word and header its own specification
defines: AC-3 and E-AC-3 (ETSI TS 102 366, E-AC-3 when any of the first frames is), DTS and
DTS-HD (ETSI TS 102 114), DTS-UHD (ETSI TS 103 491), TrueHD by its observed major sync
(`docs/observations/truehd-atmos.md`), ADTS by its observed header
(`docs/observations/aac-setup-data.md`), LATM by LOAS's observed sync word, a frame that
the packet's end or another sync word follows (`docs/observations/aac-latm.md`), and VC-1 by a
sequence header opening the packet (SMPTE ST 421:2013, `vc1-headers.md`). Four types
are named by type alone, whatever their packets hold, as ffprobe names them
(`docs/observations/ts-stream-types.md`): 0x81 is AC-3 (E-AC-3 when its frames are) and 0x87
E-AC-3, as ATSC A/52's annex A assigns them, 0x8A is DTS, and 0x05, private sections, isn't
named. Where the type
(0x0F, 0x11) or DVB's AAC descriptor says AAC, the first packet's frames tell ADTS from LATM,
as ffprobe tells them. Stream type 0x80 is LPCM in a Blu-ray stream (192-byte
packets, or a stream registered as `HDMV`), as in every such file observed; its header is read
as observed (`docs/observations/bluray-lpcm.md`); stream type 0x90 in such a stream is PGS
subtitles, as ffprobe names it (`docs/observations/picture-subtitles.md`). MPEG-1 and MPEG-2 audio (types 0x03 and 0x04)
are named by the layer field of the frame header their first PES packet starts with, as observed
in encoders' files and crafted frames (`docs/observations/mp3-layout.md`): MP3 where it is Layer
III's, as `pieria-mp3` reads the header, MP2 where it is Layer II's and MP1 where it is Layer
I's (`docs/observations/mp2-layout.md`); a packet not starting with a frame isn't named. What
isn't named so is reported as `ts.` and its stream type in hex, for Melete's fallback to read
with ffprobe. A Blu-ray TrueHD stream's packets also carry AC-3 frames: that AC-3 stream is
listed right after the TrueHD one, with the same packet ID, as ffmpeg lists it, so stream
numbers match ffmpeg's.

Why: Blu-ray's stream types and DVB's descriptors are defined in specifications that aren't
free (the Blu-ray Disc Association's) or that the project doesn't hold, while each codec's own
sync word and header are defined in free ones the project already reads. A stream named from
its own frames can't be misnamed by a muxer's stream type. Melete builds ffmpeg's stream maps
from stream numbers, so they must match ffmpeg's.

Date: 2026-12-05
