# MPEG-2 through VA-API, as observed

How a driver took and decoded MPEG-2 on 2026-12-25: the low-power x86-64 machine of
`vaapi-encode.md`, whose integrated GPU decodes through the iHD driver 26.3.5 with libva 2.24.1.
ffmpeg n9.1 ran there as a black box. The kernel's log had no line about the GPU failing or
resetting before or after any run.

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

Ten seconds of interlaced 1920x1080 were decoded by ffmpeg through the driver and with its
floating-point transform, whose frames are `pieria-mpeg2`'s in every test file: no sample of 251 frames
differed by more than 2, and the mean difference of luma was 0.0008.

## Not tried

Damaged streams weren't given to the GPU. What Pieria makes up for them, and that a driver is always
handed whole pictures and surfaces that hold frames, is checked by tests that decode from the same jobs
without a GPU, and by fuzzing. Only this driver was tried.
