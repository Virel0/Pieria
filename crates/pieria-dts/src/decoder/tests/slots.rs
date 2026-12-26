//! Subband slots cleared between frames: only those the frame before may have written.

use super::*;

/// Every frame of `data` from `decoder`, `before` run ahead of each: its samples' bits, or none
/// for a frame that failed.
fn frames(data: &[u8], decoder: &mut Decoder, before: impl Fn(&mut Decoder)) -> Vec<Vec<u32>> {
    let (mut out, mut pos) = (Vec::new(), 0);
    while pos < data.len() {
        before(decoder);
        let rest = &data[pos..];
        match decoder.decode(rest) {
            Ok((frame, used)) => {
                out.push(frame.audio.samples.iter().map(|s| s.to_bits()).collect());
                pos += used;
            }
            Err(_) => {
                out.push(Vec::new());
                pos += describe(rest).map_or(1, |frame| frame.size().max(1));
            }
        }
        let after = decoder.subbands.iter().flat_map(|c| &c[decoder.written..]);
        assert!(after.flatten().all(|x| x.to_bits() == 0));
    }
    out
}

#[test]
fn frames_of_any_length_find_the_slots_before_them_cleared() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/files");
    let mut names: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "dts" || e == "dtshd"))
        .collect();
    names.sort();
    // One decoder for all of them, long frames before short ones and whole before damaged.
    let (mut one, mut cleared) = (Decoder::default(), Decoder::default());
    let mut lengths = std::collections::BTreeSet::new();
    let mut failed = 0;
    for path in names {
        let whole = std::fs::read(&path).unwrap();
        let whole = &whole[..whole.len().min(60_000)];
        let mut damaged = whole.to_vec();
        damaged
            .iter_mut()
            .skip(700)
            .step_by(1_801)
            .for_each(|b| *b ^= 0x5A);
        for data in [whole, &damaged] {
            let got = frames(data, &mut one, |_| {});
            let want = frames(data, &mut cleared, |d| {
                *d.subbands = [[[0.0; BANDS]; SLOTS]; CHANNELS];
            });
            assert!(got == want, "{}", path.display());
            failed += got.iter().filter(|f| f.is_empty()).count();
            lengths.insert(one.written);
        }
    }
    assert!(lengths.len() > 1 && failed > 0, "{lengths:?}, {failed}");
}
