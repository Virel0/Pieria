//! Work on a picture's rows that goes strictly from the top down, done by whichever thread
//! brings the row it waits for: `pieria-videnc`'s, which the encoders share.

pub(crate) use pieria_videnc::chain::{Chain, lock};
