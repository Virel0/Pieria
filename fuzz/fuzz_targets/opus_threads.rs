//! Decodes any bytes as a track of up to four Opus streams, split into packets at each 0xfe
//! byte, on one thread and on two to four, through `decode_threaded`, and checks every thread
//! count gives the same blocks, bit for bit, and the same errors in the same places, and stops
//! after the same packet when the caller stops it.

#![no_main]

use std::ops::ControlFlow;

use libfuzzer_sys::fuzz_target;
use pieria_core::{Error, Threads};
use pieria_headers::opus::{ChannelMapping, OpusConfig};
use pieria_opus::StreamDecoder;

/// Each packet's samples as bits, or its error, and how decoding ended.
type Seen = (Vec<Result<Vec<u32>, Error>>, Result<(), Error>);

fn decode(config: &OpusConfig, packets: &[&[u8]], threads: usize, stop: usize) -> Seen {
    let mut decoder = StreamDecoder::new(config).unwrap();
    let mut seen = Vec::new();
    let ended = decoder.decode_threaded(
        Threads::new(threads),
        |put| {
            for packet in packets {
                if !put(packet.to_vec()) {
                    break;
                }
            }
            Ok(())
        },
        |block| {
            seen.push(block.map(|b| b.samples.iter().map(|s| s.to_bits()).collect()));
            if seen.len() == stop {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        },
    );
    (seen, ended)
}

fuzz_target!(|data: &[u8]| {
    let [streams, coupled, threads, stop, rest @ ..] = data else {
        return;
    };
    let streams = 1 + streams % 4;
    let coupled = coupled % (streams + 1);
    let channels = streams + coupled;
    let config = OpusConfig {
        channels,
        pre_skip: u16::from(*stop) * 4,
        input_sample_rate: 0,
        output_gain: 0,
        mapping_family: 255,
        mapping: Some(ChannelMapping {
            streams,
            coupled,
            map: (0..channels).collect(),
        }),
    };
    let packets: Vec<&[u8]> = rest.split(|&b| b == 0xfe).take(64).collect();
    let stop = 1 + usize::from(*stop) % 64;
    let one = decode(&config, &packets, 1, stop);
    let many = decode(&config, &packets, 2 + usize::from(*threads) % 3, stop);
    assert!(one == many, "{streams} streams, {coupled} coupled");
});
