Decision: `av1::Stream` reads an AV1 stream a temporal unit at a time and says what a GPU decoder
must do with each frame (AV1 specification, sections 7.4, 7.5, 7.18 to 7.21 and 5.11.1): the
frame header, where it and each tile lie in the unit, the slot of the decoded picture buffer
to decode into and those of its references, the frames the reference slots hold, and the frame
shown, if any.
- **OBUs:** a frame's header comes in a frame header OBU or a frame OBU, its tiles in that frame
  OBU or tile group OBUs after it, numbered on without gaps to the frame's last tile; a
  redundant frame header must repeat the frame header bit for bit. A frame left without its
  last tile at a temporal delimiter or the end of its unit is refused. Metadata, padding, tile
  list and reserved OBUs are passed over.
- **Operating point:** OBUs with an extension header outside the operating point chosen (the
  first, unless the caller picks another) are dropped. An operating point of more than one
  spatial layer is refused: the base layer's output process is all a player needs, and spatial
  layers would need one frame chosen per temporal unit.
- **Random access:** frames before the first key frame, shown or not, are skipped, so a stream
  may start at any key frame, a delayed random access point included. A sequence header that
  changes more than its operating points' decoder models starts a new coded video sequence:
  the reference slots are emptied and frames are skipped up to the next key frame.
- **Tiles:** each tile's offset and size in the temporal unit, after its `tile_size_minus_1`,
  as Vulkan Video's `VkVideoDecodeAV1PictureInfoKHR` takes them, and the frame header OBU's
  offset as its `frameHeaderOffset`. A tile of no bytes or past its OBU is refused, and the
  number of tiles goes through `Limits`.
- **Picture buffer slots:** a frame is decoded into the lowest of nine slots (one per reference
  slot, and one for the frame) that no reference slot holds; the reference slots it refreshes
  then hold it. A frame shown and stored nowhere leaves its slot free at once, so its samples
  are used before the next frame is decoded.
- **Output:** each frame with `show_frame` puts itself out, and each `show_existing_frame` the
  frame in the slot it names, with the film grain parameters to apply: one frame per temporal
  unit, in the order they come.

Why: Vulkan Video decodes a frame's tiles but takes their offsets, the reference frames as
picture buffer slots and their state from the application, and leaves output to it. Checked
against ffmpeg as a black box on twelve SVT-AV1 streams: the 137 frames ffprobe puts out, in
order, each with its temporal unit, key frame flag, picture type and size; a cut stream
starting at a key frame; and the streams rewritten with every frame OBU split into a frame
header OBU, a redundant copy and a tile group OBU per tile (with `tile_start_and_end_present_flag`
where a frame has several), in annex B's format, and with every OBU in temporal layer 0 and a
copy of each in layer 1 under an operating point of layer 0 only: ffmpeg decodes each rewritten
stream to the same frames as its original, and Pieria reads the same frames and tiles from them.

Date: 2026-12-09
