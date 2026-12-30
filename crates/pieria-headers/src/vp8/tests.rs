use super::*;

#[test]
fn a_key_frame_says_its_size() {
    // Shown, version 1, a first partition of 300 bytes; 176 by 144, twice as high when shown.
    let tag = 1 << 1 | 1 << 4 | 300 << 5;
    let [a, b, c, _] = u32::to_le_bytes(tag);
    let frame = [a, b, c, 0x9D, 0x01, 0x2A, 176, 0, 144, 0xC0, 7];
    let read = FrameTag::read(&frame).unwrap();
    assert_eq!(
        read,
        FrameTag {
            key: true,
            version: 1,
            shown: true,
            first_partition: 300,
            size: Some(KeySize {
                width: 176,
                height: 144,
                scale: [0, 3],
            }),
        }
    );
    assert_eq!(read.bytes(), 10);
}

#[test]
fn another_frame_has_no_size() {
    let read = FrameTag::read(&[0x01, 0x02, 0x00]).unwrap();
    assert!(!read.key && !read.shown && read.size.is_none());
    assert_eq!((read.first_partition, read.bytes()), (16, 3));
}

#[test]
fn what_is_cut_short_or_wrong_is_refused() {
    let key = [0x10, 0, 0, 0x9D, 0x01, 0x2A, 16, 0, 16, 0];
    assert!(FrameTag::read(&key).is_ok());
    for n in 0..key.len() {
        assert!(FrameTag::read(&key[..n]).is_err(), "{n} bytes");
    }
    let mut other = key;
    other[4] = 2;
    assert!(FrameTag::read(&other).is_err());
    let mut empty = key;
    empty[6] = 0;
    assert!(FrameTag::read(&empty).is_err());
}
