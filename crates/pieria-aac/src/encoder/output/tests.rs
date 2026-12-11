use super::*;
use crate::Decoder;

/// A silent single channel element: no bands coded.
fn silent(w: &mut Writer) {
    w.put(0, 3 + 4);
    w.put(100, 8);
    // ics_info: long, sine, max_sfb 0, no prediction; then no pulses, TNS or gain control.
    w.put(0, 11);
    w.put(0, 3);
}

#[test]
fn fill_elements_make_the_bytes_asked_for_and_decode() {
    let mut decoder = Decoder::new(44_100, 1).unwrap();
    for extra in 0..40usize {
        for bytes in [1usize, 5, 20, 140, 300, 700] {
            let mut w = Writer::default();
            silent(&mut w);
            w.put(0, extra as u32 % 8);
            // Padding asks for at least a byte more than the elements take.
            let before = (w.len() + END_BITS).div_ceil(8);
            if bytes <= before {
                continue;
            }
            fill(&mut w, bytes);
            w.put(END, END_BITS as u32);
            let frame = w.finish();
            assert_eq!(frame.len(), bytes, "{extra}");
            if extra % 8 == 0 {
                decoder.decode(&frame).unwrap();
            }
        }
    }
}

#[test]
fn a_constant_bit_rate_pads_what_the_buffer_cant_keep() {
    let mut settings = Settings::new(48_000, 1);
    settings.rate = Rate::Constant(64_000);
    let mut out = Output::new(settings, false);
    let mut sizes = Vec::new();
    for _ in 0..20 {
        let mut w = Writer::default();
        silent(&mut w);
        out.write(w, &mut |f| {
            sizes.push(f.len());
            Ok(())
        })
        .unwrap();
    }
    // The buffer fills from silence's small frames, then every frame takes the bit rate's share.
    let own = settings.frame_bits(0) as usize / 8;
    assert!(sizes[0] < 10);
    assert!(sizes[19].abs_diff(own) <= 1, "{sizes:?}");
    assert_eq!(
        out.saved(),
        i64::from(settings.most_bits() - settings.frame_bits(19))
    );
}

#[test]
fn a_constant_bit_rate_carries_the_bits_short_of_a_byte_and_ends_on_its_bits() {
    // 64 kbit/s at 48 kHz gives frames 1365 or 1366 bits: a full buffer leaves bits short of a
    // byte that only a later frame's padding can take.
    let mut settings = Settings::new(48_000, 1);
    settings.rate = Rate::Constant(64_000);
    let mut out = Output::new(settings, false);
    out.last(29);
    let mut bits = 0i64;
    for _ in 0..30 {
        let mut w = Writer::default();
        silent(&mut w);
        out.write(w, &mut |f| {
            bits += 8 * f.len() as i64;
            Ok(())
        })
        .unwrap();
    }
    let own: i64 = (0..30).map(|i| i64::from(settings.frame_bits(i))).sum();
    // Every bit is written or still in the buffer, which the last frame never overdraws.
    assert_eq!(bits + out.saved(), own);
    assert!((0..=i64::from(settings.most_bits() - settings.frame_bits(29))).contains(&out.saved()));
}
