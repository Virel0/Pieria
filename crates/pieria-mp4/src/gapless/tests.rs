use super::*;

fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = u32::try_from(body.len() + 8)
        .unwrap()
        .to_be_bytes()
        .to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    out
}

/// A user data atom's body holding an `iTunSMPB` note of `text`, its `meta` with four zero
/// bytes before its atoms if `full`, and `mean` and `name` as given.
fn udta(text: &str, full: bool, mean: &[u8], name: &[u8]) -> Vec<u8> {
    let mut item = atom(b"mean", &[&[0; 4], mean].concat());
    item.extend(atom(b"name", &[&[0; 4], name].concat()));
    item.extend(atom(
        b"data",
        &[&[0, 0, 0, 1, 0, 0, 0, 0], text.as_bytes()].concat(),
    ));
    let ilst = atom(
        b"ilst",
        &[atom(b"\xa9too", b"x"), atom(b"----", &item)].concat(),
    );
    let meta = if full {
        [&[0; 4][..], &ilst].concat()
    } else {
        ilst
    };
    [atom(b"hdlr", &[0; 8]), atom(b"meta", &meta)].concat()
}

#[test]
fn reads_apples_note() {
    // As Apple's encoder wrote it for 1 s of HE-AAC with a 24000 Hz core.
    let text = " 00000000 00000840 00000200 0000000000005DC0 00000000 00000000";
    let note = Some(Gapless {
        priming: 2112,
        padding: 512,
        track: None,
    });
    let mean = b"com.apple.iTunes";
    assert_eq!(read(&udta(text, true, mean, b"iTunSMPB"), 0), note);
    assert_eq!(read(&udta(text, false, mean, b"iTunSMPB"), 0), note);
    // Another item, another owner, or text that doesn't read: no note.
    assert_eq!(read(&udta(text, true, mean, b"iTunNORM"), 0), None);
    assert_eq!(
        read(&udta(text, true, b"com.example", b"iTunSMPB"), 0),
        None
    );
    assert_eq!(
        read(&udta(" 00000000 840", true, mean, b"iTunSMPB"), 0),
        None
    );
    assert_eq!(read(&udta(" 0 X 1", true, mean, b"iTunSMPB"), 0), None);
    assert_eq!(read(&[0, 0, 0, 9], 0), None);
}
