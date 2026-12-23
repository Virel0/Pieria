//! A picture's beginning where it goes wrong.

use pieria_core::{Error, Limits};
use pieria_headers::nal::annex_b;

use super::*;
use crate::Frame;
use crate::craft::{Config, stream};

#[test]
fn a_picture_refused_for_its_layout_leaves_the_decoder_usable() {
    // 1024 coding tree blocks take more than the limit; one takes far less.
    let limits = Limits {
        max_allocation: 4096,
        ..Limits::default()
    };
    let of_size = |size| {
        stream(&Config {
            size,
            ..Config::default()
        })
    };
    let mut d = Decoder::new(&limits);
    let mut frames = 0;
    let mut sink = |_: &Frame<'_>| {
        frames += 1;
        Ok(())
    };
    let refused = annex_b(&of_size([512, 512]))
        .into_iter()
        .find_map(|nal| d.push(nal, &mut sink).err());
    assert!(
        matches!(refused, Some(DecodeError::Stream(Error::TooLarge { .. }))),
        "{refused:?}"
    );
    for nal in annex_b(&of_size([16, 16])) {
        d.push(nal, &mut sink).unwrap();
    }
    d.finish(&mut sink).unwrap();
    assert_eq!((d.stats().dropped_pictures, frames), (0, 1));
}
