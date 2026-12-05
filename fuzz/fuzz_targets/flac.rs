//! Reads any bytes as FLAC: as frames one after another, with and without a STREAMINFO, as a
//! container's track gives them; as a FLAC file, decoding all its frames with the MD5 check; and
//! as FLAC in Ogg. Nothing panics, a frame that decodes takes some of the data and no more, and
//! every sample of every block lies within the block's bit depth.

#![no_main]

use std::ops::ControlFlow;

use libfuzzer_sys::fuzz_target;
use pieria_core::{Limits, Threads};
use pieria_flac::{Block, BlockMd5, FrameDecoder, Md5, each_block, each_ogg_block, read};
use pieria_headers::flac::StreamInfo;

/// Checks what every block promises.
fn check(block: &Block) {
    assert!((1..=8).contains(&block.channels) && block.len > 0);
    assert!((4..=32).contains(&block.bits_per_sample));
    let top = 1i64 << (block.bits_per_sample - 1);
    for c in 0..usize::from(block.channels) {
        let samples = block.channel(c).unwrap();
        assert_eq!(samples.len(), block.len);
        assert!(samples.iter().all(|&s| (-top..top).contains(&i64::from(s))));
    }
    assert!(block.channel(usize::from(block.channels)).is_none());
}

/// Decodes frames from each byte of `data` on, up to 256 starts.
fn frames(data: &[u8], info: Option<StreamInfo>, limits: Limits) {
    let mut decoder = FrameDecoder::new(info, limits);
    let mut md5 = Md5::new();
    let mut at = 0;
    for _ in 0..256 {
        let Some(rest) = data.get(at..).filter(|r| !r.is_empty()) else {
            break;
        };
        match decoder.decode(rest) {
            Ok((block, len)) => {
                assert!(len > 0 && len <= rest.len());
                check(&block);
                block.update_md5(&mut md5);
                at += len;
            }
            Err(_) => at += 1,
        }
    }
    let _ = md5.finish();
}

fuzz_target!(|data: &[u8]| {
    // Smaller than the default, so a hostile block can't slow the run down much.
    let limits = Limits {
        max_allocation: 8 << 20,
        ..Limits::default()
    };
    frames(data, None, limits);
    let info = StreamInfo {
        min_block_size: 16,
        max_block_size: 65535,
        min_frame_size: None,
        max_frame_size: None,
        sample_rate: 44_100,
        channels: 2,
        bits_per_sample: 4 + data.first().map_or(0, |b| b % 29),
        total_samples: None,
        md5: [0; 16],
    };
    frames(data, Some(info), limits);
    let _ = each_ogg_block(data, &limits, true, Threads::new(2), |block| {
        check(block);
        Ok(ControlFlow::Continue(()))
    });
    if let Ok(file) = read(data, &limits) {
        let mut blocks = 0u32;
        let _ = each_block(data, &file, &limits, true, |block| {
            check(block);
            blocks += 1;
            Ok(if blocks < 1000 {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            })
        });
    }
});
