Decision: Pieria decodes H.265 on a GPU through Vulkan Video (`VK_KHR_video_decode_h265`), with
H.265's decoded picture buffer kept on the CPU by `pieria-headers`' `hevc::Dpb`, the way it
decodes H.264 (gpu-h264-decode.md). A front end with no Vulkan in it
(`pieria_gpu::decode::hevc::Stream`) turns the stream into steps: decode a picture into a slot,
or read a slot's picture out as the next in output order.

- **What is decoded:** streams that conform to the Main or Main 10 profile (Main Still Picture
  ones too, and those of another profile that say they conform to one of them), 4:2:0, 8 or 10
  bits with luma and chroma alike, using none of the range extensions' tools. 8-bit streams are
  decoded with Vulkan's Main profile into NV12 pictures, 10-bit ones with Main 10 into P010.
  Only the base layer is decoded. A picture's slice segments, dependent ones included, are
  gathered from the one whose `first_slice_segment_in_pic_flag` is set to the next such, an end
  of sequence or of bitstream, or the end of the stream, and each goes to the driver whole,
  after a start code.
- **Refused, with the reason (exit status 4 from the command line):** other profiles, chroma
  formats and bit depths; range extension tools in a sequence or picture parameter set; more
  tile columns or rows than Vulkan's picture parameter set holds (20 and 22, as many as H.265's
  levels allow); a picture outside the device's sizes or a level above its highest; a later
  sequence with another profile, bit depth, or more slots, references or samples than the
  session was opened for.
- **Left out, as H.265 says (clause 8.1.3):** pictures before the stream's first IRAP picture,
  and the RASL pictures of an IRAP picture that starts a coded video sequence. ffmpeg decodes
  the first kind anyway, against pictures that aren't there.
- **References:** every stored picture used for reference and decoded into its slot goes to the
  driver with each picture, in its slot, with its order count and marking; the picture's
  `RefPicSetStCurrBefore`, `RefPicSetStCurrAfter` and `RefPicSetLtCurr` go as slots, and the
  driver builds the lists from them and the slice headers. A slice segment whose lists name
  entries past its reference picture set is left out, as a driver would read past its arrays
  for them; so is a picture whose current sets hold more than the 8 pictures Vulkan takes.
- **Pictures clause 8.3.3 makes up** where a stream starts at a CRA or BLA picture have no
  samples, and their slots were never decoded into, so a driver has nothing defined to read in
  them: they keep their slots in the buffer but are never handed to the driver. A conforming
  stream never refers to one from a picture that is decoded. Where a stream refers to one
  anyway, or to a picture that isn't stored (lost, or cut away), the entry names the decoded
  reference nearest the current picture in output order instead, and the slice is counted as
  missing references; a picture with no decoded reference to stand in is dropped. Filling the
  slots with mid-grey, as 8.3.3.2 does, would not make them usable: a slot becomes one a driver
  may read only by decoding into it.
- **Sessions:** as for H.264, opened when the first picture comes, sized for its sequence: its
  coded size, its buffer's pictures plus one slots, `sps_max_dec_pic_buffering_minus1`
  references. The session parameters hold video, sequence and picture parameter sets by ID
  (16, 16 and 64); one that changes under the same ID gets new parameters once the GPU is idle.
  Every scaling list a set enables is given in full, as sent or as tables 7-5 and 7-6 default
  it. What only describes the video (VUI, HRD parameters, timing) is left out. Each picture is
  marked a reference, as every H.265 picture is stored.
- **Entry points:** the driver reads each slice segment's header itself, entry points included,
  so pictures of tiles or wavefronts need nothing more than their segments' offsets.
- **Untrusted input:** each picture's segments are bounded by the limits and one segment per
  coding tree block; slots, references and the current sets are checked against the session's
  counts, and slice offsets against the bitstream, before any reach the driver; parameter set
  IDs are checked against the counts the session parameters were made for. The front end is
  fuzzed (`hevc_decode`).

Why: Vulkan Video decodes a picture's samples but leaves the decoded picture buffer, the
references and output order to the application, which `hevc::Dpb` already keeps as clauses
8.3.1 to 8.3.4 and C.5.2 say. H.265 decoding is exact, so every picture can be checked against
ffmpeg's decoder, used as a black box, byte for byte: on NVIDIA's and AMD's drivers every
picture of every stream tried matched (docs/observations/vulkan-h265-decode.md). Pointing
entries that name missing pictures at a decoded one keeps every slot a driver reads defined, so
a damaged or cut stream decodes to something rather than to whatever a slot held.

Date: 2026-12-09
