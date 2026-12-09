Decision: Pieria keeps HEVC's decoded picture buffer the way a decoder handing pictures to a GPU
needs it (ITU-T H.265, clauses 8.1.3, 8.3.1 to 8.3.4 and C.5.2), in `pieria-headers` beside the
headers it builds on. `hevc::Dpb` is driven a picture at a time: begin it with its first slice
segment header, ask for each slice's reference lists, end it once its slices are decoded, flush
at the end of the stream, and tell it of an end of sequence NAL unit. Beginning gives the
picture's slot, its order count, its reference picture set as slots, every stored reference
with its slot and marking, and the pictures put out to make room; ending stores it and gives
the pictures put out.
- **Slots:** a slot holds one picture, numbered below `hevc::slot_count`: the highest
  sub-layer's buffer (`sps_max_dec_pic_buffering_minus1` + 1, the current picture included)
  and one spare, at most 17. A picture keeps its slot until it has gone out and is no longer a
  reference. A slot put out may go to the very next picture, so the caller uses a picture's
  samples before decoding into its slot again.
- **Order counts (8.3.1)** follow `prevTid0Pic`: the last picture of sub-layer 0 that isn't
  RASL, RADL or a sub-layer non-reference picture. Counts outside 32 bits are refused.
- **Reference picture sets (8.3.2):** each picture's five lists are matched against the stored
  pictures, long-term ones first (by whole count, or by LSB when the MSB isn't sent), then
  short-term ones; the rest are marked unused. An entry with no picture is None ("no reference
  picture"), in the set and in the lists.
- **Random access:** pictures before the stream's first IRAP picture are skipped, and so are
  the RASL pictures of an IRAP picture with `NoRaslOutputFlag` (IDR, BLA, the stream's first
  picture, the first after an end of sequence). For a CRA or BLA picture with that flag, 8.3.3
  makes up the pictures its set keeps for later: references in slots of their own, marked
  generated, never put out. H.265 gives them mid-grey samples; no picture put out uses them.
- **Output (C.5.2):** before each picture, pictures neither waiting nor used for reference
  leave, and pictures are bumped out, lowest count first, while more wait than
  `sps_max_num_reorder_pics`, one has waited `SpsMaxLatencyPictures`, or the buffer is full;
  after each picture, the first two again. `pic_output_flag` 0 keeps a picture from going out.
  An IRAP picture with `NoRaslOutputFlag` that isn't the stream's first puts every waiting
  picture out, or drops them unseen when it is a CRA picture (C.5.2.2 sets
  `NoOutputOfPriorPicsFlag` for it) or sets `no_output_of_prior_pics_flag`. A change of picture
  size or buffer there doesn't drop them, as C.5.2.2 prefers.
- **Reference lists (8.3.4):** list 0 repeats `RefPicSetStCurrBefore`, `RefPicSetStCurrAfter`
  and `RefPicSetLtCurr` (list 1 the first two swapped) to the slice's active references or
  `NumPicTotalCurr`, whichever is more, then takes the active entries in order or as the
  slice's list modification names them.
- **Refused,** leaving the buffer as it was: a picture begun before the last one ended, or by a
  segment other than its first; a sequence parameter set whose buffer differs within a coded
  video sequence; an order count a stored picture already has; no free slot; lists for a slice
  of another picture, for an inter slice with nothing to refer to, or with entries past the set.
- Nothing the buffer holds grows with the stream, so it takes no `Limits`: 17 pictures, and
  sets and lists of at most 16 entries.

Why: Vulkan Video and VA-API decode a picture's samples, but take the reference pictures, their
slots and their marking from the application, and leave output order to it. Checked against
ffmpeg as a black box, on x265 streams with B-pyramids, open and closed GOPs, three slices a
picture, three sub-layers, sets in the sequence parameter set, a random access at a CRA picture
and before it, and an end of sequence before a CRA picture: the order ffprobe puts the frames
out in, each frame matched to its access unit by its packet's position. ffmpeg also drops the
pictures waiting at that CRA picture, as C.5.2.2 says. ffmpeg prints neither sets nor lists, so
they were checked by rewriting each slice to spell out the set and lists Pieria built (the set
from the stored pictures' order counts, the lists as explicit modifications): ffmpeg decodes
the rewritten streams to the same frames as the originals. The same way, predicted short-term
sets were checked by re-coding sets as predictions from each other, and long-term pictures by
moving every short-term reference of a one-reference stream into the long-term set.

Date: 2026-12-09
