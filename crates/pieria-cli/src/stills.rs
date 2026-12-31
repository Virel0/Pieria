//! Pictures of a file's video stream for stills: `pieria trickplay`'s previews and `pieria
//! black-frames`' counts. The stream is read from Matroska, MP4, AVI, ASF or a transport stream
//! ([`reading`]), its keyframes or a window of its frames decoded on a GPU, or MPEG-2 on the
//! processor ([`decoding`]), and each picture read out as 8-bit planes ([`picture`]) and
//! resized on the processor as ffmpeg's `scale` filter does ([`scale`]).

pub(crate) mod decoding;
pub(crate) mod grey;
pub(crate) mod picture;
pub(crate) mod reading;
pub(crate) mod scale;
