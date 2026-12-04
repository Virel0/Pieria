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
- **Apple's `avconvert`** (macOS), whose own encoders and muxer wrote H.264 High and HEVC Main 10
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
| 13–14 | `1111` and a 12-bit value, always 0 | not interpreted |
| 15 | `111111` and 2 bits, always 0 | not interpreted |
| 16 | `111111` and 2 bits | the chroma format, equal to the SPS's |
| 17, 18 | `11111` and 3 bits each | luma and chroma bit depth less 8, equal to the SPS's |
| 19–20 | a 16-bit value, always 0 | not interpreted |
| 21 | 2 bits, 3 bits, 1 bit, 2 bits | the 3 bits are the SPS's `sps_max_sub_layers_minus1` plus 1 (1 and 3 observed); the last 2 bits plus 1 are the NAL size prefix length (4 bytes, confirmed in the samples); the first 2 bits were always 0 and the single bit followed the SPS's nesting flag in ffmpeg's files but was 0 in Apple's with the flag set, so neither is interpreted |
| 22 | a count | the number of arrays that follow |
| per array | a byte: 1 bit, 1 bit, a 6-bit NAL unit type; a 16-bit count; per unit a 16-bit length and the NAL unit | the type equals each unit's own NAL header type (32 VPS, 33 SPS, 34 PPS, 39 SEI); the first bit was 1 for parameter set arrays in MP4 files from both muxers, 0 in ffmpeg's Matroska files and for SEI, and is kept as read; the second was always 0 |

Every record observed was consumed exactly to its last byte by this layout.

## Around the record

Apple's muxer ends a QuickTime sample entry's atoms (here `avcC` or `hvcC`, then `colr`) with
four zero bytes, too few to be an atom; ffmpeg's doesn't. `pieria-mp4` takes fewer than eight
trailing zero bytes as that end.
