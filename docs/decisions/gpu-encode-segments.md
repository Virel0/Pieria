Decision: Pieria's GPU encoders encode video a segment at a time. A segment is a closed group of
pictures: it starts with the sequence and picture parameter sets and an IDR picture, and none of
its pictures refers to a picture outside it, so any segment can be encoded, decoded or encoded
again on its own. The caller asks for one segment per call, giving pictures until the segment
is full or the input ends; the encoder (its logical device, video session, memory and rate
control state) stays open between segments.

The first encoder is H.264 through Vulkan Video, High profile, 4:2:0, 8-bit:

- **Pictures:** an IDR picture, then P pictures each referring to the one before, kept in two
  DPB slots used in turn; no B pictures yet. Picture order count type 0; `frame_num` and the
  order count's low bits get enough bits not to wrap within the segment; `idr_pic_id` counts
  segments. The level is the lowest of H.264's table A-1 that the coded size, frame rate and
  peak bitrate fit, and no higher than the driver's maximum. The VUI gives the frame rate and a
  bitstream restriction saying pictures come out in decoding order.
- **Rate control:** constant QP, CBR or VBR, where the driver offers them. VBR peaks at twice
  its average or the driver's maximum, whichever is lower; CBR and VBR use a one-second video
  buffer that starts half full. The quality level is the caller's (0, the driver's default,
  unless asked). The profile asks for the high-quality tuning mode, and for the default where
  the driver refuses a profile with it.
- **Parameter sets:** given to the driver as the Vulkan video headers' structures, then read
  back as the driver encodes them (`vkGetEncodedVideoSessionParametersKHR`). The SPS read back
  must describe the size, profile, chroma format and bit depth asked for, as frames; a driver
  may change other fields, and the summary says when it did.
- **Work on the GPU:** up to four pictures in flight. Each is copied from a mapped staging
  buffer into its own source image on a transfer queue (a copy-only queue family where the
  device has one), then encoded on the encode queue, which waits for the copy through a
  semaphore; a fence per picture says when its bitstream can be read, and a feedback query
  gives its offset, size and status. The structures each encode names are kept until its
  fence has been waited for, as the decoder keeps a decode's
  (docs/observations/vulkan-h264-encode.md).
- **Driver answers are untrusted:** picture sizes are those H.264 allows (at most 16,880
  samples a side); granularities must be powers of two up to 64 and bitstream alignments up to
  1 MiB; each memory allocation a driver asks for is at most 2 GiB; parameter sets at most
  64 KiB; a picture's bitstream must lie inside its buffer, start with a start code and hold
  slices of the kind asked for, and its status must be complete, or the encode stops with an
  error and the encoder refuses further segments. Everything the encoder created is freed when
  it's dropped, whatever stopped it.

Why: Segments made on their own let a seek produce only the segment it lands in, and let each
segment be encoded at whichever quality the player asks for at that moment, so an adaptive
ladder needs no stored copies (decided 2026-12-08, at a cost of a few percent of bits where
segments meet). Keeping the encoder open between segments saves opening a device and a video
session for each one. P pictures alone keep the first encoder simple to check against the NVENC path it's compared
with; B pictures can come later behind the same interface. Reading the parameter sets back
from the driver means the stream carries exactly what the encoder used, including any field
the driver changed.

Date: 2026-12-09
