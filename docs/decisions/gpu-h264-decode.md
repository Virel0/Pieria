Decision: Pieria decodes H.264 on a GPU through Vulkan Video (`VK_KHR_video_decode_h264`), with
H.264's decoded picture buffer kept on the CPU by `pieria-headers`' `h264::Dpb`. A front end
with no Vulkan in it (`pieria_gpu::decode::Stream`) turns the stream into steps: decode a
picture into a slot, fill a slot, or read a slot's picture out as the next in output order. The
GPU side carries the steps out and hands on each picture as NV12, cropped, in output order.

- **What is decoded:** Baseline, Main and High profiles at 4:2:0 and 8 bits, as frames:
  progressive frames, and interlaced frames coded as macroblock pairs (MBAFF), through the
  interleaved-lines picture layout. Pictures are gathered from their slices as clause 7.4.1.2.4
  tells a new picture's first slice apart, and each slice goes to the driver whole, after a
  start code. Redundant slices are left out.
- **Refused, with the reason (exit status 4 from the command line, so a host falls back to
  ffmpeg):** field pictures (PAFF), until a stream with them can be checked against a reference
  decoder; Extended profile (data partitioning, SP and SI slices); slice groups; High 10, 4:2:2
  and 4:4:4 profiles; a picture outside the device's sizes or a level above its highest; a later
  sequence with another profile, picture layout, or more slots, references or samples than the
  session was opened for.
- **References:** every stored reference goes to the driver with each picture, in its slot,
  with its `FrameNum` (or `LongTermFrameIdx`) and order counts; the driver builds the lists from
  them and the slice headers. A frame inferred for a gap in `frame_num` (8.2.5.2) has no
  samples: its slot is filled with the last reference picture decoded, and it is described as
  an ordinary reference, where the driver lets DPB pictures be copied; elsewhere it is
  described as a frame inferred for a gap.
- **Sessions:** a session is opened on the first device that decodes the stream (or the one
  asked for) when the first picture comes, sized for its sequence: its coded size, its DPB's
  frames plus one slots, `max_num_ref_frames` references. Parameter sets are added to the
  session parameters as pictures need them; one that changes under the same ID gets new
  parameters, made once the GPU is idle.
- **Work on the GPU:** each picture's decode is submitted to a decode queue and each picture's
  copy out to a queue that copies (a copy-only family where there is one), every submission
  waiting for the one before through a timeline semaphore. Slices are written to one of four
  bitstream buffers and pictures copied out to one of six readback buffers while earlier ones
  are still on the GPU. Pictures decode straight into their DPB slot where the driver does
  (`DPB_AND_OUTPUT_COINCIDE`), else into a picture of their own beside it.
- **Driver behaviour worked around** (docs/observations/vulkan-h264-decode.md): the structures
  a decode names are kept until the GPU is done with its command buffer; references' `FrameNum`
  are given as FrameNumWrap plus MaxFrameNum; sessions are made at least 256x256.
- **Untrusted input:** each picture's slices are bounded by the limits and one slice per
  macroblock; slots and references are checked against the session's counts before any reach
  the driver; a slot whose picture had no slices is never read out. The front end is fuzzed.

Why: Vulkan Video decodes a picture's samples but leaves the decoded picture buffer, the
references and output order to the application, which `h264::Dpb` already keeps as H.264's
clauses 8.2.4, 8.2.5 and C.4 say. H.264 decoding is exact, so every picture can be checked
against ffmpeg's decoder, used as a black box, byte for byte.

Date: 2026-12-09
