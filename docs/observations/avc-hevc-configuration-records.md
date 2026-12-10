# H.264 and HEVC configuration records, as observed

MP4 (`avcC`, `hvcC` atoms) and Matroska (`CodecPrivate`) carry H.264 and HEVC parameter sets in
a configuration record. The standard that defines it, ISO/IEC 14496-15, is paid, and this
project uses free specifications only (`docs/decisions/codec-headers-free-specs.md`). So the
layout `pieria-headers` reads was learned by observing files, as written here. No ISO text, and
no transcription of it, was consulted. The model that wrote this code had met descriptions of
the layout in its training; every field it reads is one confirmed below against observed bytes
and the free ITU specifications, and anything that couldn't be confirmed is read past without
being interpreted.

## Files observed

Made with `tests/files/make.sh`, each one second or less of generated picture:

- **ffmpeg 9.0.2's MP4 and Matroska muxers**, with x264 (Baseline, Main, High, High 10,
  High 4:2:2, High 4:4:4) and x265 (Main, Main 10, 4:2:2 10-bit, 4:4:4, three temporal
  sub-layers).
- **Apple's `avconvert`**, whose own encoders and muxer wrote H.264 High and HEVC Main 10
  QuickTime files. It is a second, independent implementation of the record.

Each record was set beside the parameter sets inside it, read with Pieria's own ITU-based
readers, and the files' samples were walked by their length prefixes.

## H.264 (`avcC`)

| Bytes | Observed | Confirmed by |
|---|---|---|
| 0 | `01` in every file | constant; other values refused |
| 1–3 | profile, constraint flags, level | equal to the three bytes after the SPS's NAL header, in every file |
| 4 | `111111` and 2 bits, always `11` | the low 2 bits plus 1 is the length of each NAL unit's size prefix in the samples: 4 bytes, confirmed by walking samples to their exact end (SEI then IDR picture) in ffmpeg's and Apple's files. Other values are read as 1 to 3 bytes, by the same reading; not observed |
| 5 | `111` and a 5-bit count | the number of SPS NAL units that follow; always 1 |
| … | per SPS: a 16-bit length, then the NAL unit | its NAL header is an SPS (type 7) |
| next | an 8-bit count | the number of PPS NAL units; always 1 |
| … | per PPS: a 16-bit length, then the NAL unit | its NAL header is a PPS (type 8) |
| 4 more, for profiles 100, 110, 122 and 244 only (both muxers) | `111111`+2 bits, `11111`+3 bits, `11111`+3 bits, then an 8-bit count | the chroma format, luma and chroma bit depths less 8, equal to the SPS's in every file; the count was always 0, and is read as a count of further length-prefixed units, like the lists before it |

## HEVC (`hvcC`)

| Bytes | Observed | Confirmed by |
|---|---|---|
| 0 | `01` in every file | constant; other values refused |
| 1–12 | the general profile, tier and level | equal, byte for byte, to the 12 bytes of the SPS's `profile_tier_level` general part (its first 88 bits and the level), once the SPS's emulation prevention bytes are removed |
| 13–14 | `1111` and a 12-bit value | the SPS's `min_spatial_segmentation_idc` (VUI, E.2.1), 0 without a bitstream restriction: 0 in every encoder's file, and 1, 37 and 4095 in ffmpeg's records for sets rewritten to carry them (below) |
| 15 | `111111` and 2 bits | 0 whenever bytes 13–14 give 0, as in every encoder's file. Otherwise, in the rewritten sets, the parallelism the PPS allows: 1 with neither tiles nor wavefronts, 2 with tiles, 3 with wavefronts (`entropy_coding_sync_enabled_flag`), 0 with both |
| 16 | `111111` and 2 bits | the chroma format, equal to the SPS's |
| 17, 18 | `11111` and 3 bits each | luma and chroma bit depth less 8, equal to the SPS's |
| 19–20 | a 16-bit value, always 0, even where the SPS's VUI gives a frame rate (x265's give 1/25 s) | not interpreted |
| 21 | 2 bits, 3 bits, 1 bit, 2 bits | the 3 bits are the SPS's `sps_max_sub_layers_minus1` plus 1 (1 and 3 observed); the last 2 bits plus 1 are the NAL size prefix length (4 bytes, confirmed in the samples); the first 2 bits were always 0; the single bit is the SPS's `sps_temporal_id_nesting_flag` in ffmpeg's records (1 with one sub-layer, 0 with x265's three), but was 0 in Apple's with the flag set, so it isn't interpreted when read |
| 22 | a count | the number of arrays that follow |
| per array | a byte: 1 bit, 1 bit, a 6-bit NAL unit type; a 16-bit count; per unit a 16-bit length and the NAL unit | the type equals each unit's own NAL header type (32 VPS, 33 SPS, 34 PPS, 39 SEI); the first bit was 1 for parameter set arrays in MP4 files with an `hvc1` sample entry from both muxers, 0 in ffmpeg's `hev1` entries (its MP4 copy of AVI's HEVC when no tag is asked for), in its Matroska files and for SEI, and is kept as read; the second was always 0 |

Every record observed was consumed exactly to its last byte by this layout.

## Writing HEVC's record

AVI stores HEVC in Annex B with no record, so `pieria-remux` writes one for its fMP4 copies
(`config::write_hevc_config`). ffmpeg's records for the same parameter sets are the reference,
from its MP4 copies with an `hvc1` sample entry, as Melete copies HEVC:

- **From AVI:** ffmpeg's AVI writer keeps no setup data for x265's HEVC; the video, sequence and
  picture parameter sets come before each keyframe's slice, with any SEI. ffmpeg's record of
  such a stream holds three arrays, one each for the first VPS, SPS and PPS, and no SEI.
- **Sets x265 doesn't write:** x265 writes no VUI bitstream restriction, so bytes 13 to 15 were
  learned from its sets rewritten by `crates/pieria-headers/tests/files/segmentation.py`: a
  restriction with a minimum spatial segmentation added to the SPS (0, 1, 37 and 4095 tried),
  and two tile columns added to the PPS, with x265's wavefronts on or off. The rewritten sets
  read with Pieria's ITU-based readers as intended, and ffmpeg's records of them gave the
  values in the table above. Restriction present with a segmentation of 0 gave the same bytes
  as no restriction.

The writer takes, from the first VPS, SPS and PPS: the SPS's general profile, tier and level as
their 12 bytes; its segmentation and the PPS's parallelism as above; its chroma format, bit
depths, sub-layers and nesting flag; 0 for bytes 19 and 20 and the first 2 bits of byte 21;
4-byte lengths; and the three sets in arrays marked complete. For x265's single-layer and
three-sub-layer streams and the four rewritten ones, that is ffmpeg's record byte for byte
(`crates/pieria-headers/tests/records.rs`). Apple's record for its own sets differs only in
the nesting bit. Streams whose VPS and SPS give different profiles, and records with more than
one set of a kind, weren't observed: the writer takes the SPS's profile and the first set of
each kind.

## Around the record

Apple's muxer ends a QuickTime sample entry's atoms (here `avcC` or `hvcC`, then `colr`) with
four zero bytes, too few to be an atom; ffmpeg's doesn't. `pieria-mp4` takes fewer than eight
trailing zero bytes as that end.
