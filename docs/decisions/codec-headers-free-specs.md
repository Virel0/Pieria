Decision: Codec headers are read from free specifications only. H.264's parameter sets, slice
headers and picture order counts, and HEVC's sequence parameter sets, come from ITU-T H.264 and
H.265 (their 2024 editions, freely downloadable; the current ones sit behind an ITU account), as
do the Annex B byte stream and emulation prevention.
H.264's and HEVC's configuration records in MP4 and Matroska (avcC, hvcC) and AAC's setup data
are defined only in paid ISO standards; their layouts are to be learned by observation instead,
clean-room: from files that independent encoders (ffmpeg's x264, x265 and AAC, and Apple's own)
make as black boxes, each field cross-checked against values the free specifications give, and
never from ISO's text or anyone's transcription of it. AV1's sequence headers and its
configuration record (av1C) come from the Alliance for Open Media's free specifications, and
Dolby Vision's configuration record and transport stream descriptor from Dolby's, which Dolby
publishes on its professional support site. Matroska's registry doesn't list the block addition
mapping that carries Dolby Vision's record; its type was observed in ffmpeg's files. AC-3 and
E-AC-3 come from ETSI TS 102 366, and Dolby Atmos's signalling in them (joint object coding)
from ETSI TS 103 420, both free from ETSI. DTS, DTS-HD's extension substream and MP4's ddts
box come from ETSI TS 102 114. DTS:X's streaming format, DTS-UHD, comes from ETSI TS 103 491;
DTS:X carried inside DTS-HD, as on Blu-ray, is in neither, so it isn't detected.
Opus's identification header comes from RFC 7845 and its dOps box from the Opus in ISO Base
Media File Format encapsulation; FLAC's metadata from RFC 9639 and its dfLa box from the FLAC in
ISO Base Media File Format encapsulation. AAC's AudioSpecificConfig, its ADTS header and MP4's
esds box were learned by observation, as planned above: docs/observations/aac-setup-data.md.
MPEG-2 video's sequence header and extensions were learned by observation too
(docs/observations/mpeg2-video.md), as ITU-T H.262 is available only behind an ITU account.
Decided 2026-12-05: there, ffmpeg's encoder, the only MPEG-2 encoder at hand, is enough, as every
field was checked against the values each encode was asked for as well as against ffprobe.
TrueHD has no free specification at all; its access units and Atmos signal were learned by
observation too: docs/observations/truehd-atmos.md.
DTS:X inside DTS-HD isn't in ETSI TS 102 114 or any free specification; how to tell it was
learned by observation: docs/observations/dts-x.md.
VC-1's sequence, entry-point and sequence metadata headers come from SMPTE ST 421:2013, free
from SMPTE since it opened its standards library (`vc1-headers.md`).

Why: The project uses free specifications only. A file format's layout isn't protected by
copyright, only the standard's text, so observing files is a fair way to learn the paid ones, as
the plan already does for formats with no public specification. The configuration records mostly
repeat fields of the parameter sets inside them, which makes each observed field checkable.

Date: 2026-12-04
