Decision: VC-1 is decoded on GPUs through VA-API and NVDEC, from a front end of Pieria's own
(`pieria_gpu::decode::vc1::Stream`) and a picture layer reader written from SMPTE ST 421:2013
alone (`pieria_headers::vc1::parse_picture`), and only when `--api vaapi` or `--api nvdec` names
the interface: `auto` refuses VC-1 (exit status 4), as does Vulkan Video, which has no VC-1.
Decided 2026-12-18: `pieria transcode` alone takes the Advanced profile through NVDEC under
`auto`, where NVIDIA's libraries load (`transcode.md`); the Simple and Main profiles stay
refused there, and `gpu-decode --api auto` refuses every profile as before.
Decided 2026-12-30: VC-1 is decoded on the processor too (`vc1-cpu-decoder.md`), which `auto`
now chooses wherever it refused: for every profile in `gpu-decode`, and in `transcode` for the
Simple and Main profiles and where NVDEC isn't used.

- **What is read:** the progressive picture layer of the Simple, Main and Advanced profiles
  (clause 7.1.1, tables 16 to 24), the Advanced profile's interlaced frame pictures (9.1.1,
  tables 82 to 84), its slice header (7.1.2) and every bitplane mode (8.7). Refused, as the first
  picture needing them comes (status 4): interlaced field pictures, pictures coded at a smaller
  size (`RESPIC` other than 0) and range reduced pictures (`RANGEREDFRM`), none of which a stream
  at hand had. A header that doesn't read drops its picture.
- **Where bitplane coding leaves room** (8.7.3.8): Diff-1 compares the bits to the left and above
  only where both exist; the first row is predicted from the left, the first column from above.
- **The VA-API fields** take what the header codes: `PTYPE` as I 0, P 1, B 2, BI 3, skipped 4;
  `CONDOVER` as its code's value (0, 2, 3); `BFRACTION` as its row of table 40 (0 to 22, the
  reserved 1111110b refused, and 1111111b too in the Advanced profile, which reserves it); a
  `DQUANT` of 2 as the quantizer varying on the four edges (`DQUANTFRM` 1, `DQPROFILE` 0), which
  is what clause 7.1.1.31 makes it. The Simple and Main profiles' rounding control, which their
  headers don't code, is derived by clause 8.3.7.
- **Pictures and references** (5.4): I and P pictures, and skipped ones, are anchors; a P picture
  refers to the anchor before it, a B picture to the two around it. A B or BI picture is put out
  as soon as it is decoded, an anchor when the next anchor comes or the stream ends. Three slots
  hold the two anchors and a B picture. A skipped picture isn't decoded: its anchor's slot is put
  out again. Pictures before the first I picture are skipped, as are B pictures without their
  earlier anchor (at the start, or after an entry point with `BROKEN_LINK`).
- **Range mapping** (6.2.15, 6.2.16) applies to the pictures put out, not to those kept as
  references (5.6): Pieria scales each picture as it copies it out, and tells neither driver of
  it.
- **Start codes:** an Advanced profile picture is its frame BDU and the slice BDUs after it, as
  stored. A field start code after a frame that isn't two fields, or a slice whose header doesn't
  read or that doesn't start below the slice before (a slice holds whole rows up to the next,
  7.1.2), is start code emulation in the data before (a stream stored unescaped was seen to have
  them) and is kept in the BDU before it; suffixes annex E.5 has decoders discard are discarded,
  user data passed over.
- **Inputs:** an elementary stream named `*.vc1`, or one whose first unit is a VC-1 sequence
  header that reads; and VC-1 in Matroska (`pieria_remux::Elementary`): for `WVC1`, the setup
  data's sequence header and entry point, then each frame's BDUs; for `WMV3`, annex L's sequence
  layer built from `STRUCT_C` and the bitmap's size, then each frame whole, even of no bytes,
  which is a skipped picture. `pieria transcode` decodes VC-1 from Matroska through `--api
  vaapi` or `--api nvdec`, and under `auto` as above.
- **VA-API:** the picture's BDU after its start code, as stored, with `macroblock_offset`
  counted with the emulation prevention bytes taken out; a bitplane buffer of a nibble a
  macroblock as `va/va.h` lays it out, the bits of I and BI pictures complemented. Both are how
  Intel's driver decoded pictures as ffmpeg does (docs/observations/vaapi-vc1-decode.md).
- **NVDEC:** `CUVIDVC1PICPARAMS` with the anchors' surfaces and the sequence's and entry point's
  flags, the picture's BDUs with their start codes, each slice's offset at its start code; a
  picture of another size than the first is refused, as for AV1 (nvdec.md).

Why: Melete asks Pieria to stand in for ffmpeg on VC-1 too, and the GPUs at hand decode it. SMPTE
publishes ST 421 free, so the picture layer, which VA-API takes as values, is written from it.
Neither interface is chosen for VC-1 yet because neither has been seen to decode every profile
exactly: on the one VA-API driver at hand, Intel's, an interlaced Advanced profile stream matched
ffmpeg's decoder for its first 46 pictures and then failed, and the Simple and Main profile streams
failed at their first P picture, as ffmpeg's own VA-API decoding did there
(docs/observations/vaapi-vc1-decode.md); NVDEC decoded the interlaced stream exactly but every
Simple and Main P picture differently (docs/observations/nvdec-vc1-decode.md), and neither's speed
has been compared with ffmpeg's. `auto` therefore leaves VC-1 to ffmpeg rather than put out
pictures that may be wrong, and a host can still ask for an interface by name. The one
exception, `transcode`'s `auto` for the Advanced profile through NVDEC, is the combination
seen exact: a machine whose only video GPU is NVIDIA's has no other way to a VC-1
picture, as Vulkan Video has no VC-1, and the Advanced profile is what Blu-ray discs carry.
Simple and Main stay out of it because their P pictures came out wrong through NVDEC, from
ffmpeg's own NVDEC path as from Pieria's, each worse than the one before.

Date: 2026-12-14
