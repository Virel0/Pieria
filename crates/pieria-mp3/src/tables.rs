//! The tables MP3 fixes, each measured from two black-box decoders by the scripts in `tables/`,
//! which wrote these files: `docs/observations/mp3-*.md` say how.

pub(crate) mod huffman;
pub(crate) mod layers;
pub(crate) mod lsf;
pub(crate) mod lsf_intensity;
pub(crate) mod scale;
pub(crate) mod stereo;
pub(crate) mod synthesis;
