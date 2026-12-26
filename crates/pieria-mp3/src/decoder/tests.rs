use super::*;

fn file(name: &str) -> Vec<u8> {
    let files = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/files/");
    std::fs::read(format!("{files}{name}")).unwrap()
}

/// Every frame's samples from `decoder`, which `before` sees before each.
fn samples(data: &[u8], mut decoder: Decoder, before: impl Fn(&mut Decoder)) -> Vec<u32> {
    let (mut out, mut pos) = (Vec::new(), 0);
    while pos + 4 <= data.len() {
        before(&mut decoder);
        match decoder.decode(&data[pos..]) {
            Ok((block, used)) => {
                out.extend(block.samples.iter().map(|s| s.to_bits()));
                pos += used;
            }
            Err(_) => pos += 1,
        }
    }
    out
}

#[test]
fn nothing_left_in_the_work_space_reaches_the_samples() {
    let garbage = |d: &mut Decoder| {
        d.work = Some(Box::new(Work {
            values: [7777; 576],
            lines: [[f32::NAN; 576]; 2],
            tops: [576; 2],
            slots: [[f32::NAN; 32]; 18],
            ..Work::default()
        }));
        d.out.fill(f32::NAN);
    };
    for name in [
        "joint-44k-vbr.mp3",
        "mono-24k-vbr.mp3",
        "clicks-44k-cbr128.mp3",
        "crafted-mixed.mp3",
        "crafted-lsf-mixed.mp3",
        "crafted-lsf-switching.mp3",
        "crafted-short-intensity.mp3",
        "clicks-8k-cbr8.mp3",
    ] {
        let data = file(name);
        let clean = samples(&data, Decoder::new(), |_| {});
        assert!(clean.len() > 1152, "{name}");
        assert!(samples(&data, Decoder::new(), garbage) == clean, "{name}");
    }
}

#[test]
fn a_frame_whose_data_starts_before_the_cut_is_silent_after_another_layers_sound() {
    let (mp2, mp3) = (file("mp2-48k-stereo-384.mp2"), file("joint-44k-vbr.mp3"));
    // The first frame that starts in the bytes of those before it.
    let mut decoder = Decoder::new();
    let mut pos = 0;
    let at = loop {
        let Ok(header) = Header::parse(&mp3[pos..]) else {
            pos += 1;
            continue;
        };
        let side = SideInfo::parse(&header, &mp3[pos + header.side_start()..]).unwrap();
        if side.main_data_begin > 0 {
            break pos;
        }
        pos += header.frame_length();
    };
    let (mut from, mut heard) = (0, false);
    for _ in 0..4 {
        let (block, used) = decoder.decode(&mp2[from..]).unwrap();
        heard |= block.samples.iter().any(|&s| s != 0.0);
        from += used;
    }
    assert!(heard);
    let (block, _) = decoder.decode(&mp3[at..]).unwrap();
    assert!(block.samples.iter().all(|&s| s == 0.0));
}
