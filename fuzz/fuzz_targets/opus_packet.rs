//! Splits any bytes into Opus packets, in the normal and the self-delimiting form, and decodes
//! them in turn with pieria-opus, mono and stereo, concealing a packet now and then. Nothing
//! panics; a packet that parses splits into frames inside it, and every decoded block holds as
//! many finite samples as the packet says.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_opus::Decoder;
use pieria_opus::packet::Packet;

fuzz_target!(|data: &[u8]| {
    for self_delimited in [false, true] {
        if let Ok(p) = Packet::parse(data, self_delimited) {
            assert!(p.len <= data.len());
            for i in 0..p.count {
                let (at, len) = p.frames[i];
                assert!(at + len <= p.len);
            }
        }
    }
    for channels in [1, 2] {
        let mut decoder = Decoder::new(channels).unwrap();
        for (i, packet) in data.split(|&b| b == 0xfe).take(32).enumerate() {
            let expected = Packet::parse(packet, false).map(|p| p.samples());
            if i % 7 == 6 {
                let block = decoder.conceal(960);
                assert_eq!(block.len, 960);
                continue;
            }
            if let Ok(block) = decoder.decode(packet) {
                assert_eq!(Ok(block.len), expected);
                assert_eq!(block.samples.len(), block.len * usize::from(channels));
                assert!(block.samples.iter().all(|s| s.is_finite()));
            }
        }
    }
});
