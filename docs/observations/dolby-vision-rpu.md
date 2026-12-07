# Dolby Vision RPUs, as published and as observed

`pieria-headers` reads and writes Dolby Vision's reference processing unit (RPU), the metadata
an HEVC stream carries in a NAL unit of type 62 with each picture, so that `pieria-remux` can
copy profile 7 as profile 8.1 (`docs/decisions/dolby-vision-conversion.md`). Its syntax comes
from Dolby's published patents. Three things they leave open were observed, as written here: the
byte before the RPU's data, the layout of `nlq_pred_pivot_value`, and the matrices a profile 8.1
RPU carries. No leaked Dolby document, and no other program's RPU code, was read.

## Sources

- **US 10,701,399 B2** (Dolby, "Layered representation and delivery of high dynamic range
  video", annex A; WO 2017/079132 A1 has the same text): table 1 (an RPU is a NAL unit whose
  first two bytes are `7C 01`), tables A-1-1 to A-1-8 (the RPU's syntax: header, mapping,
  non-linear quantization (NLQ)), A-2 (their meaning, the CRC-32 and its polynomial), A-3-1 to
  A-3-3 (display management data and its extension blocks) and A-4 (their meaning).
- **US 10,587,897 B2** (Dolby, "Specifying visual dynamic range coding operations and
  parameters"): names `nlq_pred_pivot_value` among the frame-level fields after `nlq_method_idc`
  and `nlq_num_pivots_minus2`, and reads `rpu_data_nlq()` only while `disable_residual_flag` is
  0 (its FIG. 6).
- **ETSI GS CCM 001 V1.1.1**: what the composer's fields mean (5.3), the composing process with
  its NLQ arithmetic (5.4), the bounds on pivots (5.3.2) and extension blocks (6.2.2). It gives
  no RPU syntax.
- **ITU-T H.265** for the NAL header, emulation prevention, `rbsp_trailing_bits` and the
  `ue(v)`, `se(v)` and `u(n)` codes; **ITU-T H.222.0** annex A for the CRC-32 model the patent
  cites; Dolby's ISO media file specification for `dvcC` and `dvvC`.

## What Pieria reads and writes

| Part | Fields | Source |
|---|---|---|
| NAL unit | `7C 01` header; emulation prevention | US 10,701,399 table 1; H.265 7.3.1.2, 7.4.2 |
| framing | a `0x19` byte, `rpu_data()`, `rpu_data_crc32` u(32), `0x80` | prefix byte: observed (below); the rest: A-1-2, A-2.2, H.265 |
| header | `rpu_type` u(6) (must be 2), `rpu_format` u(11) (major version 0), `vdr_rpu_profile` u(4), `vdr_rpu_level` u(4), `vdr_seq_info_present_flag` | A-1-3, A-2.3 |
| sequence | `chroma_resampling_explicit_filter_flag`, `coefficient_data_type` u(2), `coefficient_log2_denom` ue(v), `vdr_rpu_normalized_idc` u(2), `BL_video_full_range_flag`, `BL_bit_depth_minus8`, `EL_bit_depth_minus8`, `vdr_bit_depth_minus8` ue(v), `spatial_resampling_filter_flag`, `reserved_zero_3bits` u(3), `el_spatial_resampling_filter_flag`, `disable_residual_flag` | A-1-3, A-2.3 |
| frame | `vdr_dm_metadata_present_flag`, `use_prev_vdr_rpu_flag`, `prev_vdr_rpu_id` or `vdr_rpu_id`, `mapping_color_space`, `mapping_chroma_format_idc`, `num_pivots_minus2`, `pred_pivot_value` u(BL_bit_depth), `nlq_method_idc` u(3), `num_x_partitions_minus1`, `num_y_partitions_minus1` | A-1-3, A-2.3 |
| frame | `nlq_pred_pivot_value` | US 10,587,897 names it; its width and count were observed (below) |
| mapping | `mapping_idc`; polynomials (`poly_order_minus1`, `linear_interp_flag`, `pred_linear_interp_value(_int)`, `poly_coef(_int)`); regression (`mmr_order_minus1`, `mmr_constant(_int)`, `mmr_coef(_int)`) | A-1-5, A-1-6, A-2.4.1, A-2.4.2 |
| NLQ | `nlq_offset` u(EL_bit_depth), `vdr_in_max(_int)`, `linear_deadzone_slope(_int)`, `linear_deadzone_threshold(_int)` | A-1-7, A-1-8, A-2.4.4 |
| display management | the three IDs, `YCCtoRGB_coef0`–`8`, `YCCtoRGB_offset0`–`2`, `RGBtoLMS_coef0`–`8`, the signal fields, `source_min_PQ`, `source_max_PQ`, `source_diagonal`, `num_ext_blocks`, alignment | A-3-1, A-4.1 |
| extension blocks | `ext_block_length` ue(v), `ext_block_level` u(8), then `ext_block_length` bytes copied unread | A-3-2 |
| after them | any bits up to the CRC, copied unread | none needed |

One partition only (`num_x_partitions_minus1` and `num_y_partitions_minus1` both 0, as A-2.3
requires), so no mapping or NLQ parameter is predicted from another partition and the flags that
would say so are absent (A-2.4.1, A-2.4.3). Every count and length read from the stream is
bounded before anything is sized by it: at most 17 pivots per component (ETSI 5.3.2), at most
254 extension blocks (ETSI 6.2.2), RPU IDs up to 15 (A-2.3), bit depths up to 16, and an
extension block no longer than the bits left. Reserved values (a third coefficient data type,
`reserved_zero_3bits` other than 0, an RPU format of another major version, mapping methods
other than polynomial and regression, NLQ methods other than the linear dead zone, partitions)
are refused rather than guessed at.

## Observed: the prefix byte, the CRC's span and profile 8.1's matrices

**File:** one public profile 8.1 test video (HEVC Main 10, PQ, 1920×1080, 1,797 frames; its
record says profile 8, level 5, an RPU and a base layer, compatibility ID 1). It isn't in the
repository and isn't named here.

**Method:** `crates/pieria-remux/examples/dolby_vision_rpus.rs`, which reads the file with
Pieria's own MP4, HEVC and RPU readers and counts what it finds; then ffprobe 9.0.2
(`-show_frames`) over the same file, compared field by field.

**Seen:**

| What | Count |
|---|---|
| frames with exactly one type 62 NAL unit | 1,797 of 1,797 |
| RPUs whose first byte, after the NAL header, is `0x19` | 1,797 |
| RPUs whose last byte, before any zero bytes, is `0x80` | 1,797 |
| RPUs whose CRC-32/MPEG-2 over the bytes between `0x19` and the CRC matches the stored CRC | 1,797 |
| the same with `0x19` included | 0 |
| RPUs that read and write back byte for byte | 1,797 |
| `YCCtoRGB_coef0`–`8` = 9574, 0, 13802, 9574, −1540, −5348, 9574, 17610, 0 | 1,797 |
| `YCCtoRGB_offset0`–`2` = 16777216, 134217728, 134217728 | 1,797 |
| `RGBtoLMS_coef0`–`8` = 7222, 8771, 390, 2654, 12430, 1300, 0, 422, 15962 | 1,797 |
| `signal_color_space` 0 | 1,797 |

ffprobe gave the same three matrices on all 1,797 frames, and the same header and mapping
fields where it prints them. The record sat in a `dvvC` box, as Dolby's file format
specification places profiles 8 to 10. After the display management data's extension blocks
(levels 1, 2, 2, 2, 4, 5 and 6) each RPU held 107 more bits, starting at bit 5 of a byte, before
the CRC; they are copied as they are.

So: every RPU starts with `0x19`, which the CRC doesn't cover, and profile 8.1 RPUs carry the
matrices above. The offsets are BT.2020's 10-bit black level and chroma midpoint (64 and 512 of
1024, at 2^28). The YCbCr to RGB integers sit within 2 of BT.2020's limited-range matrix at
2^13 (between full scales of 1023 and 1024), and the RGB to LMS integers within 1 of BT.2020's
RGB to XYZ followed by the Hunt-Pointer-Estevez XYZ to LMS matrix at 2^14, but neither was
reproduced exactly, so the observed integers are what the conversion writes.

## Observed: `nlq_pred_pivot_value`'s width and count

No profile 7 file was available to observe, so ffmpeg's decoder was used as a black box, as it
reads RPUs and can be made to check their CRC.

**Method:** ffmpeg 9.0.2's libx265 made 6 frames of 64×64 10-bit `testsrc2` as an Annex B
stream. A throwaway program put one profile 7 RPU after each picture's slice, written with
Pieria's RPU writer with the NLQ pivots laid out one way at a time, a correct CRC-32 each time.
`ffprobe -v verbose -err_detect crccheck -show_frames` read each stream; its log was searched for
RPU errors, and 19 printed fields per frame (each component's NLQ offset, `vdr_in_max`, dead zone
slope and threshold, the mapping coefficients after the NLQ fields, and `source_min_PQ` in the
display management data, which comes last) were compared with what was written. Each layout was
written twice, with pivots 0 and 1023 and with 100 and 923, and different values in the other
fields, so that a misaligned read would show. As a control, an RPU with one CRC byte changed gave
`RPU CRC mismatch`.

**Seen, with a 10-bit base layer:**

| Layout after `nlq_method_idc` | Frames read | Fields differing | ffprobe's log |
|---|---|---|---|
| nothing | 0 of 6 | all | error parsing the RPU |
| 2 × 10 bits | 6 of 6 | 0 | nothing |
| 2 × 8 bits | 0 of 6 | all | error (`mapping_idc` 32) |
| 1 × 10 bits | 0 of 6 | all | error (`mapping_idc` 6) |
| 3 × 10 bits | 0 of 6 | all | error |
| 2 × ue(v) | 0 of 6 | all | error |
| ue(v) count, then 2 × 10 bits | 0 of 6 | all | error |
| 2 × 12 bits, 2 × 16 bits | 0 of 6 | all | error |

With `BL_bit_depth_minus8` 0 (an 8-bit base layer, pivots in 8 bits) and the same values, only
2 × 8 bits read, every field matching, and 2 × 10 bits failed.

So: `nlq_pred_pivot_value` is two values of `BL_bit_depth` bits each, after `nlq_method_idc`,
with no count sent (US 10,701,399 sets `nlq_num_pivots_minus2` to 0 rather than sending it). No
two layouts both read.
