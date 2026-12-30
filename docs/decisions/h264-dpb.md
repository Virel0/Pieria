Decision: Pieria keeps H.264's decoded picture buffer the way a decoder handing pictures to a
GPU needs it (ITU-T H.264, clauses 8.2.4, 8.2.5 and C.4), in `pieria-headers` beside the order
counts it builds on. `h264::Dpb` is driven a picture at a time: begin it with its first slice
header, ask for each slice's reference lists, end it once its slices are decoded, flush at the
end of the stream. Beginning gives the picture's slot, its order counts, every stored reference
with its slot and marking, and the pictures put out to make room; ending marks the references
and gives the pictures put out.
- **Slots:** a slot is a frame store, numbered below `h264::slot_count`: the buffer's frames
  plus one for the picture being decoded, at most 17. A picture keeps its slot until it has gone
  out and is no longer a reference; a second field gets its first field's. A slot put out may
  go to the very next picture, so the caller uses a picture's samples before decoding into its
  slot again.
- **Size:** the VUI's `max_dec_frame_buffering` if the stream gives it, else MaxDpbFrames from
  the level's MaxDpbMbs and the picture's size (table A-1, with level 1b), or 0 for the intra
  profiles E.2.1 names; never fewer frames than `max_num_ref_frames` or than 1, never more than
  16. Larger values than the level allows are kept: they only delay output.
- **Marking (8.2.5):** IDR pictures with `long_term_reference_flag`, the sliding window (a
  second field joining a short-term first field), and memory management operations 1 to 6, on
  frames or single fields. Operation 5 resets the picture's frame number to 0 and its order
  counts as 8.2.1 says.
- **Output (C.4.5):** a picture is put out when the buffer is full and it has the lowest order
  count waiting ("bumping"), or every picture at an IDR picture or operation 5. A non-reference
  picture coming before every picture waiting goes out without being stored. Pictures go out
  as frames: both fields of a pair go out together, at the lower order count of the two, and a
  non-reference first field that C.4.5.2 would put out at once waits for its second field, as
  both fields share one picture on a GPU. Output follows C.4 only, without going out early by
  `max_num_reorder_frames`: the order is the same.
- **Reference lists (8.2.4):** each slice's lists start from the stored references in 8.2.4.2's
  order, frames or alternating fields, with list 1's first two swapped when it equals list 0;
  they are cut or filled with "no reference picture" (None) to the slice's active references
  before its modifications apply, so a stream that starts at a recovery point gets None where
  pictures before it are missing. Frames inferred for gaps stand in P lists, and in B lists only
  when they have order counts. A modification naming a picture that isn't a reference as it
  says, or a frame inferred for a gap (which H.264 forbids), refuses the slice's lists.
- **IDR pictures** drop the pictures before them unseen when they set
  `no_output_of_prior_pics_flag`. When the picture's size, its bit depth or the buffer's size
  changes, C.4.4 has the HRD infer the flag, but its note asks decoders to handle such changes
  more gracefully: the pictures waiting are put out first, then the buffer is emptied (decided
  2026-12-13; depths since 2026-12-25), so a stream joined from parts of different sizes or
  depths loses no frames. Between IDR pictures, a sequence parameter set that would change any
  of these is refused.
- **Gaps in `frame_num` (8.2.5.2):** the frames left out are inferred, sliding window and all,
  whether or not the sequence allows gaps, as lost pictures leave them and later pictures refer
  to the references in the places those frames keep. With order counts of type 1 or 2 they get
  counts; with type 0 they get none. A gap longer than 65 frames infers its first 49 and its
  last 16: after at most 16 references pushed out, 16 added and 16 pictures bumped, each further
  frame only pushes out the one inferred before it, so the buffer ends the same and a gap costs
  at most 65 frames' work however long it is.
- **A stream may start at a picture that isn't IDR,** as broadcasts start at recovery points:
  its first picture infers no gap. Until the next IDR picture or operation 5, it may still name
  the pictures before its start: operations 1 and 2 unmarking one do nothing, and a list
  modification naming one puts "no reference picture" in its place. Refusing them dropped the
  picture, and then every later one that named the dropped one: a seek into an open GOP with a
  B-pyramid lost a B picture in four up to the next keyframe, where ffmpeg shows them all.
- **Errors:** a call that fails leaves the buffer as it was; a picture whose end fails is
  dropped, neither stored nor output. Refused: memory management operations naming pictures
  that aren't stored as they say (but for those before a stream's start, above), or long-term
  indices past the most allowed; more reference
  frames than `max_num_ref_frames`; a sliding window, or a gap, with only long-term references
  to push out; a picture begun before the last ended.
- Nothing the buffer holds grows with the stream, so it takes no `Limits`: 17 frame stores,
  and at most 65 frames inferred for one gap.

Why: Vulkan Video and VA-API decode a picture's samples, but take the reference pictures, their
slots and their marking from the application, and leave output order to it. Checked against
ffmpeg as a black box, on x264 streams with B-pyramids, an open GOP, five references, MBAFF and
pictures dropped: the order ffprobe puts the frames out in (each frame matched to its access
unit by its packet's position), and the references ffmpeg's decoder had stored as each picture
began, as its `-debug mmco` prints them. ffmpeg prints no lists, so they were checked by
rewriting each slice to spell out the lists Pieria built as explicit modifications: ffmpeg
decodes the rewritten streams to the same frames as the originals.

Date: 2026-12-09
