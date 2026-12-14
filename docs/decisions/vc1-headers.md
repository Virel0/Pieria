Decision: VC-1's stream headers are read from SMPTE ST 421:2013, which SMPTE publishes free, and
from nothing else about VC-1's syntax. `pieria_headers::vc1` reads the Advanced profile's sequence
header (clause 6.1) and the entry-point header after it (6.2), found by their start codes
(annex E), and the Simple and Main profiles' `STRUCT_C` (annex J.2, most significant byte first
as annex L stores it) and annex L's sequence layer. Annex E's start codes and emulation
prevention are H.264's, so `nal::annex_b` and `nal::rbsp` split and unescape the units.
- Refused: a sequence header whose `PROFILE` isn't 3, whose reserved bit isn't 1 or whose sampling
  isn't 4:2:0 (6.1.1, 6.1.12, 6.1.3: a sequence header can't be otherwise); an entry point coded
  larger than its sequence's largest size (6.2.13); a `STRUCT_C` profile code annex J.1.1
  reserves; an annex L sequence layer without its fixed words or with a side outside 2 to 8192;
  anything cut short. A stream whose sequence header reads but whose entry point doesn't is still
  described, without the entry point. Reserved and forbidden codes of level, aspect ratio, frame
  rate and colour aren't refused: they're kept as written or give no value. `STRUCT_C`'s reserved
  bits aren't checked, as nothing read depends on them.
- Probe reports the Advanced profile's size as the size pictures are decoded at, as for every
  codec and as ffprobe reports it: the coded size of the entry point in effect for the first
  frames (6.2.13), or the sequence's largest coded size where that gives none. The display
  size (6.1.14.1), which annex I.4.3 scales decoded pictures to for showing, isn't reported:
  the sample aspect ratio, as coded, gives the shape. The entry point in effect is the last one
  before the first frame: streams were seen repeating the entry point with another size, though
  annex G.8 doesn't allow it, and a decoder applies the later one. A Simple or Main stream's
  size is the coded size its container gives (`HORIZ_SIZE`, annex J.1.3), with no aspect ratio
  (annex I.4.2 leaves it undefined). Samples are 8-bit 4:2:0 (5.2.1, and 6.1.14.5.3's range).
  The Advanced profile is interlaced when `INTERLACE` is set and `PSF` isn't (6.1.13); the
  Simple and Main profiles are progressive (6.1.14.4) and hold one frame back when `MAXBFRAMES`
  allows B-frames (5.4). Profiles are numbered 0, 1 and 3, the sequence header's 2-bit codes,
  which are annex J's 4-bit codes shifted down two bits.
- Colour is reported only where the sequence codes it; the defaults 6.1.14.5 gives when it
  doesn't aren't. Codes pass to ITU-T H.273's where both mean the same (primaries 1, 5 and 6,
  transfer 1, 4, 5 and 6, matrix 1 and 6); others are unspecified (2). Transfer 8 is among
  them: table 11 names BT.1361's conventional colour space but gives the extended gamut's
  formula. The range is broadcast, by 6.1.14.5.3's formulas.
- Keyframes: an Advanced profile frame is a keyframe when it holds an entry-point start code,
  as 6.2 makes each entry point a point decoding can start from and annex G.3 puts one right
  before an I-picture. Simple and Main streams have no start codes; their containers mark the
  intra frames (annex L's `KEY` flag, Matroska's keyframe flag).
- Matroska carries VC-1 as `V_MS/VFW/FOURCC`: a `BITMAPINFOHEADER` (read as `pieria-avi`
  reads it, from Microsoft's documentation) whose compression code is `WVC1`, the Advanced
  profile with its sequence header after the structure, or `WMV3`, the Simple or Main profile
  with `STRUCT_C` after it, codes compared without case. ffmpeg's Matroska muxer was seen to
  write those codes and data for streams of those profiles.
- A transport stream's stream is VC-1 when a registration descriptor names `VC-1`, as ffmpeg's
  muxer was seen to write it (with stream type 0xEA), or when its first PES packet opens with a
  sequence header that reads (its start code first, after any zero bytes annex E.3 allows before
  it), as a Blu-ray stream, registered `HDMV` as a whole, starts. Stream type 0xEA alone doesn't
  name it: ITU-T H.222.0 leaves 0x80 to 0xFF to users, and the type is assigned in SMPTE RP 227,
  which the project doesn't hold. The details come from the first of the stream's first packets
  that holds a sequence header.
- ffprobe names the Simple and Main profiles `wmv3` and the Advanced `vc1`; Pieria names all
  three VC-1, as SMPTE ST 421 defines them as its profiles.

Why: Probe and keyframes named VC-1 from the container alone, and GPU decoding, the next stage,
needs these headers. SMPTE opened its standards library, so the specification is free. Refusals
are kept to headers that can't be VC-1 or would mislead a decoder, so probe still describes a
stream with odd but harmless values. No VC-1 encoder is at hand (ffmpeg has none), so the test
files are headers written by hand with filler frames, copied by ffmpeg into each container.
Pieria's report on each was checked against ffprobe's reading of the same file: they agree on
codec, profile, level, size, aspect ratio, frame rate, interlacing and keyframes, and on colour
but for transfer code 4 (a gamma of 2.2), which ffprobe gives as unknown. One file's display
size differs from its coded size, so the size rule is checked. ffprobe gives the Simple and
Main profiles' field order as unknown; Pieria says progressive.

Date: 2026-12-14
