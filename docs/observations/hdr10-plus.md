# HDR10+ metadata as ffprobe shows it, as observed

ffprobe 9.0.2 shows HDR10+ (SMPTE ST 2094-40 dynamic metadata) only in each frame's side data,
as `HDR Dynamic Metadata SMPTE2094-40 (HDR10+)` with the metadata's fields (`application
version`, `num_windows`, `targeted_system_display_maximum_luminance`…); never among a stream's
side data or tags, so a stream with it looks like plain HDR10 (PQ) to `-show_streams`. It was
read with `-show_frames` from: HEVC made by x265 from a JSON file of made-up HDR10+ metadata
(`dhdr10-info`), in Matroska, MP4 and transport streams; the same HEVC without it but with a
mastering display and content light level (plain HDR10); the committed VP9 WebM file whose
blocks carry it as block additions; AV1 and H.264 made by ffmpeg with the HEVC stream's
metadata put into them by hand, as the codecs' own specifications carry ITU-T T.35 messages;
and copies with one byte of the metadata's header changed.

## Where it travels

The metadata is an ITU-T T.35 message: a country code, then the bytes its terminal provider
defines. x265 wrote it as an HEVC prefix SEI message of payload type 4,
`user_data_registered_itu_t_t35` (H.265, D.2.6 and D.3.6), whose first seven bytes were
`B5 00 3C 00 01 04 01`: country code 0xB5 (United States, ITU-T T.35 annex A), terminal provider
code 0x003C, terminal provider oriented code 0x0001, application identifier 4 and application
version 1. ffmpeg's encode to VP9 carried the same bytes as a Matroska block addition of each
block, BlockAddID 4, with a BlockAdditionMapping (RFC 9559) of BlockAddIDType 4, the type
Matroska's block additional mapping registry gives ITU-T T.35 metadata.

## What ffprobe takes as HDR10+

- **HEVC:** a prefix SEI message of payload type 4 starting `B5 00 3C 00 01 04`, on every frame
  that has one (10 of 10 frames), in Matroska, MP4 and transport streams alike, and in AVI
  (`hdr10plus.avi`, the Matroska file's stream after start codes: 5 of 5 frames). Changing the
  country code (0xB4), the provider code (0x003B), the provider oriented code (0x0002) or the
  application identifier (3) left no HDR10+ on any frame; an application version of 0 or 2 was
  still taken, as was 1.
- **AV1:** a metadata OBU of type 4, `METADATA_TYPE_ITUT_T35` (AV1 specification, 5.8.2 and
  6.7.2), with the same bytes after its type, put after each temporal delimiter: HDR10+ on 10 of
  10 frames, in an OBU file, Matroska and MP4. SVT-AV1, given the HEVC stream with HDR10+,
  wrote none.
- **VP9 in WebM:** the block addition, on 24 of 24 frames. With the BlockAdditionMapping
  replaced by a Void element, BlockAddID 4 was still taken as ITU-T T.35; with the mapping's
  BlockAddIDType changed to 5, it wasn't.
- **H.264:** an SEI message of payload type 4 (H.264, D.1.6 and D.2.6) with the same bytes, on
  every frame, in a raw stream, Matroska, MP4 and transport streams, was not shown on any frame,
  though ffmpeg's `trace_headers` read the message, its country code 181.
- **Plain HDR10:** HEVC with a mastering display and content light level but no T.35 message
  showed only those two, with no HDR10+.

## Sources

ST 2094-40 itself is sold by SMPTE and wasn't used. The free texts used are ITU-T H.264 and
H.265 (the SEI message that carries a T.35 payload), ITU-T T.35 (its country code), the AV1
Bitstream and Decoding Process Specification (the metadata OBU), and RFC 9559 with Matroska's
block additional mapping registry (BlockAddIDType 4). The provider code, provider oriented code
and application identifier are the bytes x265 wrote and ffprobe was seen to need, as above.
