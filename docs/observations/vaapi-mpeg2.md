# MPEG-2 through VA-API, as observed

How a driver took and decoded MPEG-2 on 2026-12-25: the low-power x86-64 machine of
`vaapi-encode.md`, whose integrated GPU decodes through the iHD driver 26.3.5 with libva 2.24.1.
ffmpeg n9.1 ran there as a black box. The kernel's log was read after each run, and none added a line
about the GPU failing or resetting.

## What `va.h` leaves open

`va/va.h` names the fields of MPEG-2's buffers and says little about some of them. Pieria filled them from
H.262 and the header's comments first. Then libva's own trace (`LIBVA_TRACE`, without the buffers'
bytes) of ffmpeg decoding `pieria-mpeg2`'s test files showed what this driver is given in practice,
and every reading held:

| Field | Meaning seen |
|---|---|
| `f_code` | the four codes, 4 bits each, the first sent highest: 4, 4, 15, 15 came as `0x44FF` |
| `vertical_size` | the frame's height, in field pictures too |
| `is_first_field` | 1, but in a frame's second field 0 |
| the matrices | in the order the stream sends them (zigzag), all four with their load flags set |
| `slice_data_offset` | at the slice's start code |
| `macroblock_offset` | in bits from the start code: 38 for a header of 6 bits after its 32 |
| `slice_vertical_position` | the macroblock row within the field, in a field picture |
| a reference the coding type hasn't | `VA_INVALID_ID` |

For a P-picture that is the second field of a stream's first frame, ffmpeg names a surface made for the
purpose as the earlier frame. Pieria names the frame's own surface, which holds the field it refers to.

## How far the samples differ

H.262's Annex A lets a decoder's inverse DCT round as it likes within a tolerance, so samples may
differ, and the difference is carried along until the next I-picture. Against `pieria-mpeg2`, whose
transform is Annex A's exact one, over every frame of its test files:

| File | Largest difference | Mean |
|---|---:|---:|
| `fields` (field pictures, whose coefficients give every transform one answer) | 0 | 0 |
| `progressive` | 1 | 0.003 |
| `interlaced` | 1 | 0.003 |
| `alternate` (alternate scan) | 1 | 0.001 |
| `odd`, `odd-49x37` | 1 | 0.003 |

And over longer clips, encoded by ffmpeg from public films in open groups with two B-pictures between
references, or written by the test writer of `pieria-mpeg2`:

| Clip | Frames | Largest difference | Mean | Samples off by more than 1 |
|---|---:|---:|---:|---:|
| 640x360, progressive | 240 | 2 | 0.0013 | 71 |
| 2048x872, progressive | 240 | 2 | 0.0004 | 92 |
| 1920x1080, interlaced frame pictures | 250 | 2 | 0.0009 | 382 |
| 720x576, interlaced frame pictures | 500 | 3 | 0.0017 | 412 |
| 192x128, field and frame pictures, 20 streams in one | 200 | 0 | 0 | 0 |
| 720x576, 1280x720, 352x288 and 720x576 again, in one stream | 192 | 3 | 0.0012 | 47 |

**ffmpeg through the same driver gives the same samples**, bit for bit, in every test file and clip
here. Where a stream changes size ffmpeg leaves out the last frame before each change, with its own decoder
too; every other frame is the same. No field pictures with whole blocks of coefficients were at hand, as
ffmpeg's encoder makes none: those here have DC coefficients only.

**ffmpeg's software decoder gives others again.** Its transform isn't Annex A's exact one either, so
nothing that decodes on this GPU can match it bit for bit, ffmpeg itself included: its own two paths differ
by exactly as much as Pieria's VA-API path does from its software. The driver is nearer the exact transform
(the table above) than ffmpeg's software is:

| Clip | Frames | VA-API against ffmpeg's software: largest, mean | `pieria-mpeg2` against it: largest, mean |
|---|---:|---:|---:|
| 640x360, progressive | 240 | 3, 0.0083 | 2, 0.0084 |
| 1920x1080, interlaced frame pictures | 250 | 3, 0.0068 | 3, 0.0067 |
| 720x576, interlaced frame pictures | 48 | 2, 0.0107 | 2, 0.0111 |
| 192x128, field and frame pictures | 200 | 0, 0 | 0, 0 |

## Not tried

Damaged streams weren't given to the GPU. What Pieria makes up for them, and that a driver is always
handed whole pictures and surfaces that hold frames, is checked by tests that decode from the same jobs
without a GPU, and by fuzzing. Only this driver was tried.
