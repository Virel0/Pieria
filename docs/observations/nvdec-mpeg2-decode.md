# Decoding MPEG-2 through NVDEC, as observed

Run on 2026-12-30 on the NVIDIA GPU of `nvdec-av1-decode.md`, the binary built for x86-64 against glibc.
Every picture was compared with `pieria-mpeg2`'s, whose transform is H.262's Annex A's exact one
(`crates/pieria-nvenc/tests/mpeg2.rs`). ffmpeg decoded the same files on the same GPU (`-hwaccel cuda`) as a
black box, and its pictures were compared likewise.

| File | Pictures | Largest difference | Mean | ffmpeg's largest, mean |
|---|---:|---:|---:|---:|
| `fields` (field pictures, whose coefficients give every transform one answer) | all | 0 | 0 | not run |
| `progressive` | 9 | 2 | 0.032 | 2, 0.032 |
| `interlaced` | 9 | 2 | 0.039 | 2, 0.039 |
| `alternate` (alternate scan) | 9 | 1 | 0.022 | 1, 0.022 |
| `odd` | all | 1 | 0.037 | not run |
| `odd-49x37` | all | 1 | 0.038 | not run |
| `mpeg2-open-gop-176x144` | 24 | 3 | 0.024 | 3, 0.024 |
| `mpeg2-interlaced-176x144` | 24 | 3 | 0.024 | 33, 0.025 |

- **The GPU's transform rounds in its own way**, as Annex A lets it. ffmpeg's pictures through NVDEC
  differ from the exact ones as much as Pieria's in four files of the five it was run on. In the fifth three
  of its pictures are further off (6, 33 and 16 at most), which Pieria's aren't.
- **Every picture comes, in order**, and a stream started at an open group leaves out the B-pictures that
  need the group before, as `pieria-mpeg2` does.
- **What the slices' offsets point at** is their start codes, and a reference a picture hasn't is -1.
- **30 s of 1920x818** in a transport stream at 720 lines through NVENC: 1.16 s and 159 MiB, ffmpeg
  1.18 s and 256 MiB. Decoded on the processor it took 1.06 s and 317 MiB.

The health check before and after each batch found nothing.
