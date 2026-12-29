use pieria_ogg::OggReader;

use super::PacketLengths;
use crate::Decoder;
use pieria_core::Limits;

/// The packets of the first stream of a test file.
fn packets(name: &str) -> Vec<Vec<u8>> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let data = std::fs::read(path.join(name)).unwrap();
    let mut reader = OggReader::new(&data[..], Limits::default());
    let mut packets = Vec::new();
    while let Some(p) = reader.next_packet().unwrap() {
        packets.push(p.data.to_vec());
        if p.last {
            break;
        }
    }
    packets
}

#[test]
fn packets_are_as_long_as_the_decoder_makes_them() {
    let limits = Limits::default();
    for (name, short) in [("stereo-clicks.ogg", 128), ("surround-q3.ogg", 128)] {
        let packets = packets(name);
        let [id, comment, setup, first, audio @ ..] = &packets[..] else {
            panic!("{name}")
        };
        let mut decoder = Decoder::new(id, comment, setup, &limits).unwrap();
        let mut lengths = PacketLengths::new(id, setup, &limits).unwrap();
        assert_eq!(lengths.sample_rate(), decoder.identification().sample_rate);
        // The decoder gives nothing for the first; here it's half its block.
        assert_eq!(decoder.decode(first).unwrap().len, 0);
        assert_eq!(lengths.count(first), Some(short), "{name}");
        let mut seen = std::collections::BTreeSet::new();
        for packet in audio {
            let len = decoder.decode(packet).unwrap().len;
            assert_eq!(lengths.count(packet), Some(len as u32), "{name}");
            seen.insert(len);
        }
        // Short beside short, short beside long, and long beside long.
        assert_eq!(Vec::from_iter(seen), [128, 576, 1024], "{name}");
        // A header and an empty packet add nothing, and don't change what comes next.
        let last = lengths.clone().count(first);
        assert_eq!((lengths.count(id), lengths.count(&[])), (None, None));
        assert_eq!(lengths.count(first), last);
    }
}

#[test]
fn headers_that_arent_vorbis_are_refused() {
    let packets = packets("stereo-clicks.ogg");
    let limits = Limits::default();
    assert!(PacketLengths::new(&packets[1], &packets[2], &limits).is_err());
    assert!(PacketLengths::new(&packets[0], &packets[1], &limits).is_err());
}
